//! The answer to "how shall this film be played?": as it is, converted, or in pieces.
use super::files::pack_address;
use super::signed::Signed;
use super::tickets::new_ticket;
use super::{Ctx, Out};
use crate::http::{done, missing, ok, reply};
use crate::library::Item;
use crate::probe::Track;
use crate::store::UserData;
use crate::util::dashed;
use crate::{dto, pack, playback, prepare};
use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};

// Handlers: each answers one line of the route table in api.rs

/// Data of the asked size, with which a player measures how fast the connection is
pub(super) fn bitrate_test(r: &Signed) -> Out {
    let n =
        r.c.q
            .num("size")
            .map_err(Some)?
            .unwrap_or(102_400)
            .clamp(1, 100_000_000);
    static ZERO: [u8; 65536] = [0; 65536];
    let pieces = (0..n.div_ceil(65536)).map(move |k| {
        let size = (n - k * 65536).min(65536);
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(&ZERO[..size]))
    });
    let body = Body::from_stream(futures_util::stream::iter(pieces));
    let mut answer = reply(StatusCode::OK, "application/octet-stream", body);
    answer
        .headers_mut()
        .insert(header::CONTENT_LENGTH, n.into());
    Ok(answer)
}

/// The player has stopped with the film it had converted
pub(super) fn stop_encoding(r: &Signed) -> Out {
    if let Some(t) = r.c.q.get("playsessionid") {
        crate::live::close(r.c.app, |l| l.ticket == t)
    }
    Ok(done())
}

pub(super) fn playback_info(
    c: &Ctx,
    i: &Item,
    data: &std::collections::HashMap<String, UserData>,
) -> Response {
    if i.kind.folder() {
        return missing();
    }
    let d = data.get(&i.id).cloned().unwrap_or_default();
    ok(plan(c, i, &d))
}

pub(super) fn plan(c: &Ctx, i: &Item, d: &UserData) -> Value {
    let mut src = dto::media_source(i, Some(d));
    let profile = &c.body["DeviceProfile"];
    let number = |k: &str| {
        c.body[k]
            .as_i64()
            .or_else(|| c.q.get(&k.to_lowercase()).and_then(|v| v.parse().ok()))
    };
    // Asked for now, or remembered for this film: chosen either way, and nothing else is played in
    // its place. One carried over from the episode before is only a wish.
    let (kept, wish) = {
        let a = &src["TrackChoices"]["Audio"];
        (a["Index"].as_i64(), a["Carried"] == true)
    };
    let chosen = number("AudioStreamIndex")
        .filter(|n| *n >= 0)
        .or(kept.filter(|_| !wish));
    let carried = kept.filter(|_| chosen.is_none());
    let place = |f: &dyn Fn(&Track) -> bool| {
        i.probe
            .tracks
            .iter()
            .position(|t| t.kind == "Audio" && f(t))
            .map(|n| n as i64)
    };
    let first = place(&|_| true);
    let mut sound = chosen.or(carried);
    let mut direct = playback::can_play(i, profile, sound);
    // Nobody chose, and this player cannot have the sound it would get, but another: the usual one
    // or else the first. A prepared version goes before that, and so does converting for one
    // carried over. Where FFmpeg can convert the sound, another language is never taken instead.
    let ready = prepare::ready(&c.app.dir, i);
    let prepared = || {
        ready.as_ref().is_some_and(|m| {
            src["DefaultAudioStreamIndex"]
                .as_u64()
                .is_some_and(|n| prepare::sounds(m).contains(&(n as usize)))
        })
    };
    let convert =
        || carried.is_some() && crate::live::can(c.app, i) && playback::can_stream("h264", profile);
    if chosen.is_none() && !direct && !pack::is_list(&i.path) && !prepared() && !convert() {
        let wanted = sound
            .or(src["DefaultAudioStreamIndex"].as_i64())
            .and_then(|n| usize::try_from(n).ok());
        let converts = wanted.is_some_and(|n| crate::live::can_convert_sound(c.app, i, profile, n));
        if let Some(n) = playback::other_sound(i, profile, wanted, converts) {
            (sound, direct) = (Some(n as i64), true)
        }
    }
    // The prepared version is for players that do not manage the film itself: its kind, its size,
    // or what they have just tried
    let most = number("MaxStreamingBitrate")
        .or_else(|| profile["MaxStreamingBitrate"].as_i64())
        .unwrap_or(i64::MAX);
    let tried = c.body["EnableDirectPlay"] == false && c.body["EnableDirectStream"] == false;
    let small = ready.and_then(|m| {
        if direct && !tried && src["Bitrate"].as_i64().unwrap_or(0) <= most
            || !playback::can_stream("h264", profile)
        {
            return None;
        }
        let want = sound.or(src["DefaultAudioStreamIndex"].as_i64());
        // A sound that is not in it is no reason to play another language in its place
        match want {
            Some(n) => prepare::sounds(&m)
                .iter()
                .position(|x| *x as i64 == n)
                .map(Some),
            None => Some(None),
        }
    });
    let fine = direct && small.is_none();
    src["SupportsDirectPlay"] = fine.into();
    src["SupportsDirectStream"] = fine.into();
    if let Some(n) = sound.filter(|n| {
        i.probe
            .tracks
            .get(*n as usize)
            .is_some_and(|t| t.kind == "Audio")
    }) {
        src["DefaultAudioStreamIndex"] = n.into()
    }
    let ticket = new_ticket(&i.id, c);
    // Subtitle files are sent separately, in a format the player knows. The ticket opens them, so
    // the sign-in need not be in the address.
    let format = profile["SubtitleProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["Method"] == "External")
        .filter_map(|p| p["Format"].as_str())
        .find(|f| ["vtt", "srt", "subrip"].contains(f))
        .map_or("vtt", |f| if f == "vtt" { "vtt" } else { "srt" });
    let remembered = src["TrackChoices"]["Subtitle"]["Index"].as_i64();
    let list = src["MediaStreams"].as_array_mut().unwrap();
    // A player that reads the film itself finds the subtitles inside it, with their own look
    let inside = |t: &Track| {
        // The name the film file uses for what a player calls `f`
        let codec = |f| match f {
            "srt" => "subrip",
            "ssa" => "ass",
            "vtt" => "webvtt",
            "pgs" => "pgssub",
            f => f,
        };
        fine && profile["SubtitleProfiles"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|p| {
                p["Method"] == "Embed"
                    && p["Format"].as_str().is_some_and(|f| codec(f) == t.codec)
                    && playback::holds(&p["Container"], &i.probe.container)
            })
    };
    for (n, t) in i
        .probe
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == "Subtitle" && !crate::embedded::text(&t.codec) && inside(t))
    {
        let at = list
            .iter()
            .position(|s| s["Index"].as_u64() > Some(n as u64))
            .unwrap_or(list.len());
        list.insert(at, dto::subtitle(t, dto::track(t, n)));
    }
    // Asked for, or remembered and there for this player
    let there = |n: &i64| *n < 0 || list.iter().any(|s| s["Index"] == *n);
    let words = number("SubtitleStreamIndex").or_else(|| remembered.filter(there));
    for s in list.iter_mut().filter(|s| s["Type"] == "Subtitle") {
        let own = s["Index"]
            .as_u64()
            .and_then(|n| i.probe.tracks.get(n as usize));
        if own.is_some_and(inside) {
            s["DeliveryMethod"] = "Embed".into();
            continue;
        }
        // Players choose how to draw by this name, and what is sent is plain text
        if own.is_some() {
            s["Codec"] = "subrip".into()
        }
        s["DeliveryMethod"] = "External".into();
        s["DeliveryUrl"] = format!(
            "/Videos/{}/{}/Subtitles/{}/0/Stream.{format}?PlaySessionId={ticket}",
            dashed(&i.id),
            i.id,
            s["Index"]
        )
        .into();
        s["IsExternalUrl"] = false.into();
    }
    src["DefaultSubtitleStreamIndex"] = words.unwrap_or(-1).into();
    // Whether the viewer may choose a smaller version, even if the film can be played as it is. A
    // field of our own: other apps pass over it.
    src["CanConvert"] = (!pack::is_list(&i.path)
        && crate::live::can(c.app, i)
        && playback::can_stream("h264", profile))
    .into();
    let mut fine = fine;
    if pack::is_list(&i.path) || small.is_some() {
        let sound = small.unwrap_or_else(|| sound.filter(|n| *n > 0).map(|n| n as usize - 1));
        let url = pack_address(c.app, i, &ticket, sound);
        let codec = if small.is_some() {
            "h264"
        } else {
            i.probe
                .tracks
                .iter()
                .find(|t| t.kind == "Video")
                .map_or("h264", |t| &t.codec)
        };
        // Which versions the player can show, it finds out itself. Only a codec it does not know at
        // all is refused here.
        fine = url.is_some() && playback::can_stream(codec, profile);
        src["SupportsDirectPlay"] = false.into();
        src["SupportsDirectStream"] = false.into();
        src["SupportsTranscoding"] = fine.into();
        src["TranscodingUrl"] = url.into();
        src["TranscodingSubProtocol"] = "hls".into();
        src["TranscodingContainer"] = "ts".into();
    }
    let mut why = "NoCompatibleStream";
    let mut never = None;
    // The last way: convert it while it is watched
    if !pack::is_list(&i.path) && small.is_none() && (!direct || tried) {
        let sound = sound
            .or(src["DefaultAudioStreamIndex"].as_i64())
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| i.probe.tracks.get(*n).is_some_and(|t| t.kind == "Audio"));
        let device = c.me.as_ref().map_or("", |m| m.session.device_id.as_str());
        let at = number("StartTimeTicks").unwrap_or(0);
        // A smaller version is asked for the way a failed try is: a copy as large as the film is no
        // answer to that
        let smaller = tried && most < src["Bitrate"].as_i64().unwrap_or(0);
        // On a computer FFmpeg converts the sound, where that is all it takes
        let by_sound = sound.filter(|n| {
            !smaller && crate::live::sound_able(c.app) && playback::sound_only(i, profile, Some(*n))
        });
        let opened = match by_sound {
            Some(n) => Some(crate::live::open_for_sound(
                c.app, i, &c.token, device, &ticket, n, at,
            )),
            None => playback::can_stream("h264", profile)
                .then(|| crate::live::open(c.app, i, &c.token, device, &ticket, sound, most, at)),
        };
        match opened {
            Some(Ok(url)) => {
                fine = true;
                for k in ["SupportsDirectPlay", "SupportsDirectStream"] {
                    src[k] = false.into()
                }
                src["SupportsTranscoding"] = true.into();
                src["TranscodingUrl"] = url.into();
                src["TranscodingSubProtocol"] = "hls".into();
                src["TranscodingContainer"] = "mp4".into();
                // A field of our own: the picture is the film's, only the sound is converted
                if by_sound.is_some() {
                    src["SoundOnly"] = true.into()
                }
            }
            // A film that failed once in the player is still offered as it is when nothing better
            // can be had
            Some(Err(crate::live::No::Busy)) => {
                fine = false;
                why = "RateLimitExceeded"
            }
            Some(Err(crate::live::No::Never(x))) => {
                fine = fine && direct;
                never = Some(x)
            }
            None => {}
        }
    }
    // Said in place of "cannot play this film", where only the place of the chosen sound is in the
    // way
    let asked = !fine && why == "NoCompatibleStream" && !pack::is_list(&i.path);
    let misplaced = chosen.filter(|_| asked).and_then(|n| {
        let n = usize::try_from(n).ok()?;
        let at = first.filter(|_| playback::can_play(i, profile, first))?;
        let at = usize::try_from(at).ok()?;
        let name = |n: usize| {
            let track = dto::track(i.probe.tracks.get(n)?, n);
            Some(track["DisplayTitle"].as_str()?.to_string())
        };
        playback::only_its_place(i, profile, n).then_some(())?;
        Some(format!(
            "This device can only play the first sound of a film, and the chosen one ({}) is not \
            the first. Choose the first one ({}), or watch in an app that can switch sounds.",
            name(n)?,
            name(at)?
        ))
    });
    if !c.l.places {
        dto::hide_places(&mut src)
    }
    let mut o = json!({ "MediaSources": [src], "PlaySessionId": ticket });
    if !fine {
        o["ErrorCode"] = why.into()
    }
    // In words, for apps that show it: other apps pass over fields they do not know
    if let Some(x) = never.filter(|_| !fine) {
        o["ErrorText"] = {
            let heard = sound
                .or(o["MediaSources"][0]["DefaultAudioStreamIndex"].as_i64())
                .and_then(|n| usize::try_from(n).ok());
            format!(
                "This device cannot play {}, and the server cannot convert it: {x}.",
                playback::in_the_way(i, profile, heard).unwrap_or_else(|| kind_of(i, sound))
            )
        }
        .into()
    }
    if let Some(x) = misplaced {
        o["ErrorText"] = x.into()
    }
    o
}

/// "this film (HEVC 10-bit video, DTS sound)"
pub(super) fn kind_of(i: &Item, sound: Option<i64>) -> String {
    let v = i
        .probe
        .tracks
        .iter()
        .find(|t| t.kind == "Video")
        .map(playback::name_of);
    let a = sound
        .and_then(|n| i.probe.tracks.get(usize::try_from(n).ok()?))
        .filter(|t| t.kind == "Audio")
        .or_else(|| {
            i.probe
                .tracks
                .iter()
                .find(|t| t.kind == "Audio" && t.default)
        })
        .or_else(|| i.probe.tracks.iter().find(|t| t.kind == "Audio"))
        .map(playback::name_of);
    let all: Vec<_> = v.into_iter().chain(a).collect();
    if all.is_empty() {
        "this film".into()
    } else {
        format!("this film ({})", all.join(", "))
    }
}
