//! Deciding whether a player can play a file as it is. What to convert, if anything, is for the
//! caller to say.
use crate::{library::Item, probe::Track};
use serde_json::Value;

pub fn holds(list: &Value, v: &str) -> bool {
    let l = list.as_str().unwrap_or("").trim().to_lowercase();
    if l.is_empty() {
        return true;
    }
    let (not, l) = l
        .strip_prefix('-')
        .map_or((false, l.as_str()), |r| (true, r));
    l.split(',').any(|x| {
        v.split(',')
            .any(|v| x.trim().eq_ignore_ascii_case(v.trim()))
    }) != not
}
fn condition(c: &Value, i: &Item, v: Option<&Track>, a: Option<&Track>) -> bool {
    let want = c["Value"]
        .as_str()
        .map(String::from)
        .unwrap_or_else(|| c["Value"].to_string());
    let num = |n: u32| (n > 0).then(|| n.to_string());
    let Some(have) = (match c["Property"].as_str().unwrap_or("") {
        "VideoProfile" => v.and_then(|v| v.profile.clone()),
        "VideoLevel" => v.and_then(|v| num(v.level)),
        "VideoBitDepth" => v.and_then(|v| num(v.bit_depth)),
        "Width" => v.and_then(|v| num(v.width)),
        "Height" => v.and_then(|v| num(v.height)),
        "VideoFramerate" => v.filter(|v| v.fps > 0.0).map(|v| v.fps.to_string()),
        "AudioChannels" => a.and_then(|a| num(a.channels)),
        "AudioSampleRate" => a.and_then(|a| num(a.rate)),
        "AudioProfile" => a.and_then(|a| a.profile.clone()),
        // Most browsers can only play the first audio track. Playing another language than the
        // chosen one would be worse than an error.
        "IsSecondaryAudio" => a.map(|a| {
            i.probe
                .tracks
                .iter()
                .find(|t| t.kind == "Audio")
                .is_some_and(|f| !std::ptr::eq(f, a))
                .to_string()
        }),
        "NumAudioStreams" => Some(
            i.probe
                .tracks
                .iter()
                .filter(|t| t.kind == "Audio")
                .count()
                .to_string(),
        ),
        _ => None,
    }) else {
        return true;
    }; // Not known: let the player try
    let eq = |w: &str| w.trim().eq_ignore_ascii_case(&have);
    let cmp = || {
        Some(
            have.parse::<f64>()
                .ok()?
                .total_cmp(&want.parse::<f64>().ok()?),
        )
    };
    match c["Condition"].as_str().unwrap_or("") {
        "Equals" => eq(&want),
        "NotEquals" => !eq(&want),
        "EqualsAny" => want.split('|').any(eq),
        "LessThanEqual" => cmp().is_none_or(|o| o.is_le()),
        "GreaterThanEqual" => cmp().is_none_or(|o| o.is_ge()),
        _ => true,
    }
}
pub fn can_play(i: &Item, profile: &Value, audio: Option<i64>) -> bool {
    let Some(direct) = profile["DirectPlayProfiles"].as_array() else {
        return true;
    };
    // Only the kind of file counts for these: a player is not refused for what is merely listed
    if i.probe.listed_only {
        return direct.iter().any(|p| {
            p["Type"].as_str() == Some("Video") && holds(&p["Container"], &i.probe.container)
        });
    }
    let of = |k: &str| {
        i.probe
            .tracks
            .iter()
            .filter(|t| t.kind == k)
            .collect::<Vec<_>>()
    };
    let v = of("Video").first().copied();
    let a = audio
        .and_then(|n| i.probe.tracks.get(usize::try_from(n).ok()?))
        .filter(|t| t.kind == "Audio")
        .or_else(|| {
            let a = of("Audio");
            a.iter().find(|t| t.default).or(a.first()).copied()
        });
    let ok = direct.iter().any(|p| {
        p["Type"].as_str() == Some("Video")
            && holds(&p["Container"], &i.probe.container)
            && v.is_none_or(|v| holds(&p["VideoCodec"], &v.codec))
            && a.is_none_or(|a| holds(&p["AudioCodec"], &a.codec))
    });
    ok && profile["CodecProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .all(|p| {
            let codec = match p["Type"].as_str() {
                Some("Video") => v,
                Some("VideoAudio") => a,
                _ => None,
            };
            let Some(t) = codec else { return true };
            let all = |k: &str| {
                p[k].as_array()
                    .into_iter()
                    .flatten()
                    .all(|c| condition(c, i, v, a))
            };
            !holds(&p["Codec"], &t.codec)
                || !holds(&p["Container"], &i.probe.container)
                || !all("ApplyConditions")
                || all("Conditions")
        })
}
/// Whether nothing but its place keeps this sound from being played: as the only sound of the film
/// it would be
pub fn only_its_place(i: &Item, profile: &Value, n: usize) -> bool {
    let Some(t) = i.probe.tracks.get(n).filter(|t| t.kind == "Audio") else {
        return false;
    };
    let mut alone = i.clone();
    alone.probe.tracks.retain(|x| x.kind != "Audio");
    alone.probe.tracks.push(t.clone());
    !can_play(i, profile, Some(n as i64))
        && can_play(&alone, profile, Some(alone.probe.tracks.len() as i64 - 1))
}
/// "HEVC 10-bit video", "DTS sound"
pub fn name_of(t: &Track) -> String {
    let c = t.codec.to_uppercase();
    if t.kind == "Audio" {
        format!("{c} sound")
    } else if t.bit_depth > 8 {
        format!("{c} {}-bit video", t.bit_depth)
    } else {
        format!("{c} video")
    }
}
/// Which part of the film the player cannot manage, in words: each track is tried alone, in every
/// kind of file the player knows. None when no single part is to blame, or when the player said it
/// could and then did not.
pub fn in_the_way(i: &Item, profile: &Value, sound: Option<usize>) -> Option<String> {
    let direct: Vec<_> = profile["DirectPlayProfiles"]
        .as_array()?
        .iter()
        .filter(|p| p["Type"] == "Video")
        .collect();
    let files: Vec<&str> = direct
        .iter()
        .flat_map(|p| p["Container"].as_str().unwrap_or("").split(','))
        .map(str::trim)
        .map(|c| {
            if c.is_empty() || c.starts_with('-') {
                &i.probe.container
            } else {
                c
            }
        })
        .collect();
    let of = |k: &'static str| i.probe.tracks.iter().filter(move |t| t.kind == k);
    let heard = sound
        .and_then(|n| i.probe.tracks.get(n))
        .filter(|t| t.kind == "Audio")
        .or_else(|| of("Audio").find(|t| t.default))
        .or_else(|| of("Audio").next());
    let mut alone = i.clone();
    let bad: Vec<_> = of("Video")
        .next()
        .into_iter()
        .chain(heard)
        .filter(|_| !i.probe.listed_only)
        .filter(|t| {
            alone.probe.tracks = vec![(*t).clone()];
            !files.iter().any(|c| {
                alone.probe.container = c.to_string();
                can_play(&alone, profile, Some(0))
            })
        })
        .map(name_of)
        .collect();
    if !bad.is_empty() {
        return Some(format!("the film's {}", bad.join(" or ")));
    }
    if direct
        .iter()
        .any(|p| holds(&p["Container"], &i.probe.container))
    {
        return None;
    }
    Some(format!(
        "{} files",
        i.path.extension()?.to_str()?.to_uppercase()
    ))
}
/// Whether the player knows the picture's codec when it comes in pieces
pub fn can_stream(codec: &str, profile: &Value) -> bool {
    let Some(p) = profile["TranscodingProfiles"].as_array() else {
        return true;
    };
    p.iter().any(|p| {
        p["Type"].as_str() == Some("Video")
            && p["Protocol"]
                .as_str()
                .is_some_and(|x| x.eq_ignore_ascii_case("hls"))
            && holds(&p["VideoCodec"], codec)
    })
}
/// Whether the player could take this film if only its sound were converted to AAC: the picture
/// goes as it is, in MP4 pieces. It does not say whether that is needed.
pub fn sound_only(i: &Item, profile: &Value, sound: Option<usize>) -> bool {
    if i.probe.listed_only {
        return false;
    }
    let of = |k: &'static str| i.probe.tracks.iter().filter(move |t| t.kind == k);
    let heard = sound
        .and_then(|n| i.probe.tracks.get(n))
        .filter(|t| t.kind == "Audio")
        .or_else(|| of("Audio").find(|t| t.default))
        .or_else(|| of("Audio").next());
    let (Some(picture), Some(heard)) = (of("Video").next(), heard) else {
        return false;
    };
    // The film as it would arrive: the same picture, and one stereo AAC sound
    let mut sent = i.clone();
    sent.probe.container = "mp4".into();
    sent.probe.tracks = vec![
        picture.clone(),
        Track {
            kind: "Audio".into(),
            codec: "aac".into(),
            profile: Some("LC".into()),
            channels: 2,
            rate: heard.rate,
            default: true,
            ..Default::default()
        },
    ];
    let takes_pieces = profile["TranscodingProfiles"].as_array().is_none_or(|all| {
        all.iter().any(|p| {
            p["Type"].as_str() == Some("Video")
                && p["Protocol"]
                    .as_str()
                    .is_some_and(|x| x.eq_ignore_ascii_case("hls"))
                && holds(&p["Container"], "mp4")
                && holds(&p["VideoCodec"], &picture.codec)
                && holds(&p["AudioCodec"], "aac")
        })
    });
    takes_pieces && can_play(&sent, profile, Some(1))
}
/// The sound to play, without asking anybody, in place of `wanted`, which the player cannot have:
/// the usual one of the film, or else its first. When `wanted` can be converted instead, only a
/// sound of the same language will do, wherever it is in the film.
pub fn other_sound(
    i: &Item,
    profile: &Value,
    wanted: Option<usize>,
    converted_otherwise: bool,
) -> Option<usize> {
    let sounds = || {
        i.probe
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == "Audio")
    };
    let usual = sounds().find(|(_, t)| t.default).into_iter();
    let usual = usual.chain(sounds().next());
    let plays = |(n, _): &(usize, &Track)| can_play(i, profile, Some(*n as i64));
    let found = if converted_otherwise {
        let language = &i.probe.tracks.get(wanted?)?.lang;
        usual
            .chain(sounds())
            .filter(|(_, t)| t.lang == *language)
            .find(plays)
    } else {
        usual.into_iter().find(plays)
    };
    found.map(|(n, _)| n)
}
/// What a position means: where to resume from, and whether the item counts as watched.
pub fn progress(position: i64, length: i64) -> (i64, bool) {
    if length <= 0 {
        return (position.max(0), false);
    }
    let pct = position as f64 * 100.0 / length as f64;
    if pct < 5.0 {
        (0, false)
    } else if pct > 90.0 || length < 300 * crate::util::TICKS {
        (0, true)
    } else {
        (position, false)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resume_points() {
        let m = 60 * crate::util::TICKS;
        assert_eq!(progress(m, 100 * m), (0, false));
        assert_eq!(progress(50 * m, 100 * m), (50 * m, false));
        assert_eq!(progress(95 * m, 100 * m), (0, true));
    }
    #[test]
    fn another_sound_of_the_same_language() {
        let sound = |codec: &str, language: &str, default| Track {
            kind: "Audio".into(),
            codec: codec.into(),
            lang: (!language.is_empty()).then(|| language.to_string()),
            default,
            ..Default::default()
        };
        let film = |sounds: &[Track]| {
            let mut i = Item::new(
                crate::library::Kind::Movie,
                std::path::Path::new("/a.mkv"),
                "a".into(),
                "",
                "",
            );
            i.probe.container = "mkv".into();
            i.probe.tracks = sounds.to_vec();
            i
        };
        let player = serde_json::json!({
            "DirectPlayProfiles": [{ "Type": "Video", "Container": "mkv", "AudioCodec": "aac" }]
        });
        let take = |sounds: &[Track], wanted, converts| {
            other_sound(&film(sounds), &player, Some(wanted), converts)
        };
        // Without a converter any language is better than silence: the usual sound or the first
        let two = [sound("aac", "fra", false), sound("eac3", "eng", true)];
        assert_eq!(take(&two, 1, false), Some(0));
        // With one, the film stays in its language
        assert_eq!(take(&two, 1, true), None);
        let same = [sound("aac", "eng", false), sound("eac3", "eng", true)];
        assert_eq!(take(&same, 1, true), Some(0));
        // Also one further on, past a sound of another language, which without a converter is
        // never looked for
        let third = [
            sound("dts", "eng", true),
            sound("aac", "fra", false),
            sound("aac", "eng", false),
        ];
        assert_eq!(take(&third, 0, true), Some(2));
        assert_eq!(take(&third, 0, false), None);
        // Where neither sound says its language, they count as the same
        let unnamed = [sound("aac", "", false), sound("ac3", "", true)];
        assert_eq!(take(&unnamed, 1, true), Some(0));
        assert_eq!(take(&[sound("dts", "eng", true)], 0, true), None);
    }

    #[test]
    fn what_is_in_the_way() {
        let track = |kind: &str, codec: &str| Track {
            kind: kind.into(),
            codec: codec.into(),
            ..Default::default()
        };
        let film = |file: &str, video: &str, sound: &str| {
            let mut i = Item::new(
                crate::library::Kind::Movie,
                std::path::Path::new(&format!("/a.{file}")),
                "a".into(),
                "",
                "",
            );
            i.probe.container = file.into();
            i.probe.tracks = vec![track("Video", video), track("Audio", sound)];
            i
        };
        let browser = serde_json::json!({
            "DirectPlayProfiles": [
                {
                    "Type": "Video",
                    "Container": "mp4,m4v",
                    "VideoCodec": "h264,av1",
                    "AudioCodec": "aac",
                },
                { "Type": "Audio", "Container": "flac" },
            ],
        });
        let why = |i: &Item| in_the_way(i, &browser, None);
        assert_eq!(
            why(&film("mp4", "av1", "eac3")).unwrap(),
            "the film's EAC3 sound"
        );
        assert_eq!(
            why(&film("mkv", "hevc", "aac")).unwrap(),
            "the film's HEVC video"
        );
        assert_eq!(
            why(&film("mkv", "hevc", "dts")).unwrap(),
            "the film's HEVC video or DTS sound"
        );
        assert_eq!(why(&film("mkv", "h264", "aac")).unwrap(), "MKV files");
        assert_eq!(why(&film("mp4", "h264", "aac")), None);
        // Of two sounds, the one that was chosen
        let mut two = film("mp4", "h264", "aac");
        two.probe.tracks.push(track("Audio", "dts"));
        assert_eq!(
            in_the_way(&two, &browser, Some(2)).unwrap(),
            "the film's DTS sound"
        );
    }
    #[test]
    fn sounds_that_are_not_first() {
        let track = |kind: &str, codec: &str, default| Track {
            kind: kind.into(),
            codec: codec.into(),
            default,
            ..Default::default()
        };
        let mut i = Item::new(
            crate::library::Kind::Movie,
            std::path::Path::new("/a.mp4"),
            "a".into(),
            "",
            "",
        );
        i.probe.container = "mp4".into();
        i.probe.tracks = vec![
            track("Video", "h264", true),
            track("Audio", "aac", false),
            track("Audio", "aac", true),
            track("Audio", "dts", false),
        ];
        let browser = serde_json::json!({
            "DirectPlayProfiles": [
                { "Type": "Video", "Container": "mp4", "VideoCodec": "h264", "AudioCodec": "aac" },
            ],
            "CodecProfiles": [
                {
                    "Type": "VideoAudio",
                    "Conditions": [
                        { "Condition": "Equals", "Property": "IsSecondaryAudio", "Value": "false" },
                    ],
                },
            ],
        });
        assert_eq!(
            [None, Some(1), Some(2), Some(3)].map(|n| can_play(&i, &browser, n)),
            [false, true, false, false]
        );
        // The third is also of a kind it does not know
        assert_eq!(
            [1, 2, 3].map(|n| only_its_place(&i, &browser, n)),
            [false, true, false]
        );
    }
    #[test]
    fn listed_tracks_refuse_nobody() {
        let track = |kind: &str, codec: &str| Track {
            kind: kind.into(),
            codec: codec.into(),
            ..Default::default()
        };
        let mut i = Item::new(
            crate::library::Kind::Movie,
            std::path::Path::new("/a.avi"),
            "a".into(),
            "",
            "",
        );
        i.probe.container = "avi".into();
        i.probe.listed_only = true;
        i.probe.tracks = vec![
            track("Video", "mpeg4"),
            track("Audio", "ac3"),
            track("Audio", "dts"),
        ];
        let player = |files: &str| {
            serde_json::json!({
                "DirectPlayProfiles": [
                    {
                        "Type": "Video",
                        "Container": files,
                        "VideoCodec": "h264",
                        "AudioCodec": "aac",
                    },
                ],
                "CodecProfiles": [
                    {
                        "Type": "VideoAudio",
                        "Conditions": [
                            {
                                "Condition": "Equals",
                                "Property": "IsSecondaryAudio",
                                "Value": "false",
                            },
                        ],
                    },
                ],
            })
        };
        assert!(can_play(&i, &player("avi"), None));
        assert!(can_play(&i, &player("avi"), Some(2)));
        assert!(!can_play(&i, &player("mp4"), None));
        // The kind of file is what is in the way, not what is inside it
        assert_eq!(in_the_way(&i, &player("mp4"), None).unwrap(), "AVI files");
        assert_eq!(
            in_the_way(&i, &serde_json::json!({ "DirectPlayProfiles": [] }), None).unwrap(),
            "AVI files"
        );
    }
    /// What a browser and the Android app tell the server, cut down to what matters here
    fn players() -> [Value; 2] {
        let pieces = |container: &str, video: &str| {
            serde_json::json!({
                "Type": "Video", "Protocol": "hls", "Container": container,
                "VideoCodec": video, "AudioCodec": "aac,mp3",
            })
        };
        let browser = serde_json::json!({
            "DirectPlayProfiles": [
                { "Type": "Video", "Container": "mp4,m4v", "VideoCodec": "h264,hevc,av1",
                  "AudioCodec": "aac,mp3,opus" },
            ],
            "TranscodingProfiles": [pieces("mp4", "h264,hevc,av1"), pieces("ts", "h264")],
            "CodecProfiles": [
                { "Type": "Video", "Codec": "hevc", "Conditions": [
                    { "Condition": "LessThanEqual", "Property": "VideoBitDepth", "Value": "8" },
                ] },
                { "Type": "VideoAudio", "Conditions": [
                    { "Condition": "Equals", "Property": "IsSecondaryAudio", "Value": "false" },
                ] },
            ],
        });
        let android = serde_json::json!({
            "DirectPlayProfiles": [
                { "Type": "Video", "Container": "mp4,m4v,mov,mkv,webm,ts,avi",
                  "VideoCodec": "h264,hevc", "AudioCodec": "aac,mp3,opus,pcm" },
            ],
            "TranscodingProfiles": [pieces("ts", "h264,hevc"), pieces("mp4", "h264,hevc")],
            "CodecProfiles": [],
        });
        [browser, android]
    }
    fn film(container: &str, video: &str, depth: u32, sounds: &[&str]) -> Item {
        let mut i = Item::new(
            crate::library::Kind::Movie,
            std::path::Path::new(&format!("/a.{container}")),
            "a".into(),
            "",
            "",
        );
        i.probe.container = container.into();
        i.probe.tracks = vec![Track {
            kind: "Video".into(),
            codec: video.into(),
            bit_depth: depth,
            ..Default::default()
        }];
        i.probe.tracks.extend(sounds.iter().map(|codec| Track {
            kind: "Audio".into(),
            codec: (*codec).into(),
            rate: 48000,
            channels: 6,
            ..Default::default()
        }));
        i
    }
    #[test]
    fn only_the_sound_to_convert() {
        let [browser, android] = players();
        for player in [&browser, &android] {
            for container in ["mp4", "mkv"] {
                let i = film(container, "h264", 8, &["eac3"]);
                assert!(!can_play(&i, player, None));
                assert!(sound_only(&i, player, None));
            }
        }
        // The picture's own conditions still count
        let deep = film("mkv", "hevc", 10, &["dts"]);
        assert!(!sound_only(&deep, &browser, None));
        assert!(sound_only(&deep, &android, None));
        assert!(sound_only(
            &film("mkv", "hevc", 8, &["dts"]),
            &browser,
            None
        ));
        // A picture the player does not know is not helped by converting the sound
        assert!(!sound_only(
            &film("mkv", "av1", 8, &["eac3"]),
            &android,
            None
        ));
        assert!(!sound_only(
            &film("mkv", "mpeg2video", 8, &["ac3"]),
            &browser,
            None
        ));
        // The sound that was chosen need not be first: it is the only one once converted
        let two = film("mkv", "h264", 8, &["aac", "truehd"]);
        assert!(sound_only(&two, &browser, Some(2)));
        // Nothing to convert, or a film that is never converted
        assert!(!sound_only(&film("mp4", "h264", 8, &[]), &browser, None));
        let mut avi = film("avi", "h264", 8, &["ac3"]);
        avi.probe.listed_only = true;
        assert!(!sound_only(&avi, &browser, None));
    }
    #[test]
    fn sound_only_needs_mp4_pieces() {
        let i = film("mkv", "h264", 8, &["ac3"]);
        let [mut player, _] = players();
        assert!(sound_only(&i, &player, None));
        // A player that only takes transport stream pieces
        player["TranscodingProfiles"]
            .as_array_mut()
            .unwrap()
            .retain(|p| p["Container"] == "ts");
        assert!(!sound_only(&i, &player, None));
        player["TranscodingProfiles"] = serde_json::json!([]);
        assert!(!sound_only(&i, &player, None));
    }
    #[test]
    fn codec_lists() {
        assert!(
            holds(&"mp4,m4v".into(), "MP4")
                && !holds(&"webm".into(), "mp4")
                && !holds(&"-av1,vp9".into(), "vp9")
                && holds(&Value::Null, "x")
        );
    }
}
