//! Smaller versions of films, made in advance by whatever runs this module (see docs/modules.md,
//! "convert"). This side decides which films need one, keeps account of the space, and knows which
//! are ready. It converts nothing itself.
use crate::{config::Config, library::*, util::*};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

const WIDE: u32 = 1280;
const HIGH: u32 = 720;
const SOUND_BITS: u64 = 128_000;
/// Films above this are too much for slow connections, even when every player knows them
const MODEST: f64 = 5e6;
/// Always left free on the device
const SPARE: u64 = 2 << 30;

fn base(dir: &Path) -> PathBuf {
    dir.join("prepared")
}
/// Changes with the film, so that a version made from an earlier file is never shown
fn place(dir: &Path, i: &Item) -> PathBuf {
    base(dir)
        .join(&i.id)
        .join(format!("{}-{}", i.created, i.size))
}
/// The first list of the finished version. It is written last, so where it is, everything is.
pub fn ready(dir: &Path, i: &Item) -> Option<PathBuf> {
    Some(place(dir, i).join("master.m3u8")).filter(|p| p.is_file())
}
/// Which of the film's tracks became the sounds of the version, in order
pub fn sounds(master: &Path) -> Vec<usize> {
    fs::read(master.with_file_name("tracks.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| {
            v["audio"].as_array().map(|a| {
                a.iter()
                    .filter_map(|n| n.as_u64().map(|n| n as usize))
                    .collect()
            })
        })
        .unwrap_or_default()
}

#[derive(Debug, PartialEq)]
enum Need {
    No,
    Never(&'static str),
    Yes { width: u32, height: u32, bits: u64 },
}
fn need(i: &Item) -> Need {
    // Films whose tracks are only listed are not converted, so there is nothing to wait for
    let listed = i.probe.listed_only;
    if i.kind.folder() || crate::pack::is_list(&i.path) || listed || i.probe.seconds < 1.0 {
        return Need::No;
    }
    let Some(v) = i
        .probe
        .tracks
        .iter()
        .find(|t| t.kind == "Video")
        .filter(|v| v.width > 0 && v.height > 0)
    else {
        return Need::No;
    };
    let rate = i.size as f64 * 8.0 / i.probe.seconds;
    let sound = i
        .probe
        .tracks
        .iter()
        .find(|t| t.kind == "Audio")
        .is_none_or(|a| matches!(a.codec.as_str(), "aac" | "mp3"));
    if v.codec == "h264" && v.bit_depth <= 8 && sound && rate <= MODEST {
        return Need::No;
    }
    match fit(i, i64::MAX) {
        Ok((width, height, bits)) => Need::Yes {
            width,
            height,
            bits,
        },
        Err(why) => Need::Never(why),
    }
}
/// The size a film gets when it is converted, for a connection that manages `most` bits a second
pub fn fit(i: &Item, most: i64) -> Result<(u32, u32, u64), &'static str> {
    fit_with(i, most, false)
}
/// The same for a converter that takes more than 8 bit, as FFmpeg does; the phone's chip does not
pub fn fit_with(i: &Item, most: i64, deep: bool) -> Result<(u32, u32, u64), &'static str> {
    // The converter is told names as text; one that is not text would open another file or none
    if i.path.to_str().is_none() {
        return Err("its file name is not readable text; rename the file and scan again");
    }
    // Nothing at all was read: another kind of file than MP4 and MKV, or a damaged one
    if i.probe.tracks.is_empty() {
        return Err("the server cannot read this kind of file");
    }
    if i.probe.listed_only {
        return Err("the server does not convert this kind of file");
    }
    let v = i
        .probe
        .tracks
        .iter()
        .find(|t| t.kind == "Video")
        .ok_or("it has no picture")?;
    if v.width == 0 || v.height == 0 {
        return Err("the size of its picture is not known");
    }
    if i.probe.seconds < 1.0 {
        return Err("its length is not known");
    }
    if v.bit_depth > 8 && !deep {
        return Err("10-bit and HDR films cannot be converted yet");
    }
    if !matches!(
        v.codec.as_str(),
        "h264" | "hevc" | "vp9" | "vp8" | "av1" | "mpeg4" | "mpeg2video"
    ) {
        return Err("this kind of video is not known");
    }
    let (wide, high, full) = if most > 2_900_000 {
        (WIDE, HIGH, 2.5e6)
    } else if most > 1_500_000 {
        (854, 480, 1.2e6)
    } else {
        (640, 360, 0.6e6)
    };
    // Never larger than the film
    let k = (wide as f64 / v.width as f64)
        .min(high as f64 / v.height as f64)
        .min(1.0);
    let even = |n: u32| ((n as f64 * k / 2.0).round() as u32 * 2).max(64);
    let (width, height) = (even(v.width), even(v.height));
    let fast = if v.fps > 31.0 { 1.4 } else { 1.0 };
    let bits = (full * fast * (width * height) as f64 / (wide * high) as f64).max(500_000.0) as u64;
    Ok((width, height, bits))
}
pub fn mime(codec: &str) -> Option<&'static str> {
    Some(match codec {
        "aac" => "audio/mp4a-latm",
        "ac3" => "audio/ac3",
        "eac3" => "audio/eac3",
        "mp3" => "audio/mpeg",
        "opus" => "audio/opus",
        "vorbis" => "audio/vorbis",
        "flac" => "audio/flac",
        "dts" => "audio/vnd.dts",
        "truehd" => "audio/true-hd",
        "alac" => "audio/alac",
        "pcm" => "audio/raw",
        _ => return None,
    })
}
/// What the phone needs to find this sound in the file: by its kind, or by its place where the
/// phone calls the kind something else
pub fn sound(i: &Item, n: usize) -> Option<Value> {
    let t = i.probe.tracks.get(n).filter(|t| t.kind == "Audio")?;
    let m = mime(&t.codec)?;
    let before = || i.probe.tracks[..n].iter().filter(|o| o.kind == "Audio");
    Some(json!({
        "index": n,
        "mime": m,
        "codec": t.codec,
        "language": t.lang.clone().unwrap_or_default(),
        "sameBefore": before().filter(|o| mime(&o.codec) == Some(m)).count(),
        "place": before().count(),
        "sounds": i.probe.tracks.iter().filter(|o| o.kind == "Audio").count(),
    }))
}
/// What the phone saw when it refused, for the messages
pub fn seen(b: &Value) -> String {
    b["seen"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map_or(String::new(), |s| format!(" ({s})"))
}
fn bytes(p: &Path) -> u64 {
    fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}
fn read(p: &Path, name: &str) -> Value {
    fs::read(p.join(name))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}
pub fn free(p: &Path) -> u64 {
    crate::platform::space(p).map_or(0, |s| s.0)
}
fn title(l: &Library, i: &Item) -> String {
    match i.series.as_ref().and_then(|s| l.get(s)) {
        Some(s) => format!("{}: {}", s.name, i.name),
        None => i.name.clone(),
    }
}

/// What there is and what is left to do. With `job`, also the next film to convert.
pub fn look(dir: &Path, l: &Library, c: &Config) -> (Value, Option<Value>) {
    let (mut ready_n, mut used, mut waiting, mut refused, mut full) =
        (0, 0u64, vec![], vec![], false);
    for i in l.items() {
        let p = place(dir, i);
        // What exists counts, also when the film would no longer be chosen
        if ready(dir, i).is_some() {
            ready_n += 1;
            used += read(&p, "size.json").as_u64().unwrap_or_else(|| bytes(&p));
            continue;
        }
        let (width, height, bits) = match need(i) {
            Need::No => continue,
            Need::Never(why) => {
                refused.push(json!({ "name": title(l, i), "reason": why }));
                continue;
            }
            Need::Yes {
                width,
                height,
                bits,
            } => (width, height, bits),
        };
        let failed = read(&p, "failed.json");
        // Once a sound was refused too easily: such films get another chance
        if failed["final"] == true
            && failed["reason"] != "the phone does not know this kind of sound"
        {
            refused.push(json!({ "name": title(l, i), "reason": failed["reason"] }));
            continue;
        }
        let has = if p.is_dir() { bytes(&p) } else { 0 };
        used += has;
        let audio: Vec<_> = (0..i.probe.tracks.len())
            .filter_map(|n| sound(i, n))
            .take(4)
            .collect();
        let size =
            (i.probe.seconds * (bits + SOUND_BITS * audio.len() as u64) as f64 / 8.0 * 1.05) as u64;
        waiting.push((
            has > 0,
            i,
            width,
            height,
            bits,
            audio,
            size.saturating_sub(has),
        ));
    }
    let count = waiting.len();
    // Started ones first, then the newest
    waiting.sort_by_key(|w| (!w.0, std::cmp::Reverse(w.1.created)));
    let room = (c.prepare_gb.saturating_mul(1 << 30))
        .saturating_sub(used)
        .min(free(dir).saturating_sub(SPARE));
    let mut job = None;
    if c.prepare && dir.to_str().is_some() {
        job = waiting
            .iter()
            .find(|w| w.6 <= room)
            .map(|(_, i, width, height, bits, audio, _)| {
                let v = i.probe.tracks.iter().find(|t| t.kind == "Video");
                json!({
                    "id": i.id,
                    "name": title(l, i),
                    "input": i.path,
                    "output": place(dir, i),
                    "seconds": i.probe.seconds,
                    "fps": v.map_or(25.0, |v| if v.fps > 0.0 { v.fps } else { 25.0 }),
                    "width": width,
                    "height": height,
                    "videoBitsPerSecond": bits,
                    "audio": audio,
                    "pieceSeconds": 6,
                })
            });
        full = job.is_none() && count > 0;
    }
    (
        json!({
            "on": c.prepare,
            "ready": ready_n,
            "bytes": used,
            "waiting": count,
            "full": full,
            "refused": refused,
        }),
        job,
    )
}
/// The result of a job
pub fn result(dir: &Path, l: &Library, id: &str, b: &Value) -> Result<(), String> {
    let i = l.get(id).ok_or("this film is gone")?;
    let p = place(dir, i);
    let put = |n: &str, v: Value| fs::write(p.join(n), v.to_string()).map_err(|e| e.to_string());
    if b["done"] == true {
        if ready(dir, i).is_none() {
            return Err("the version is not complete".into());
        }
        log(format!(
            "prepared {}: {}",
            title(l, i),
            b["report"].as_str().unwrap_or("")
        ));
        let _ = fs::remove_file(p.join("failed.json"));
        return put("size.json", bytes(&p).into());
    }
    let reason = b["error"].as_str().unwrap_or("it did not work").to_string();
    // A stopped driver or a full disk may pass; three times is not chance
    let tries = read(&p, "failed.json")["tries"].as_u64().unwrap_or(0) + 1;
    let last = b["final"] == true || tries >= 3;
    log(format!(
        "cannot prepare {}: {reason}{}{}",
        title(l, i),
        seen(b),
        if last { "" } else { ", trying again later" }
    ));
    if last {
        let _ = fs::remove_dir_all(&p);
    }
    fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    put(
        "failed.json",
        json!({ "tries": tries, "reason": reason, "final": last }),
    )
}
/// Removes versions of films that are gone or have changed
pub fn tidy(dir: &Path, l: &Library) {
    for e in fs::read_dir(base(dir)).into_iter().flatten().flatten() {
        let keep = l
            .get(&e.file_name().to_string_lossy())
            .map(|i| place(dir, i));
        if keep.is_none() {
            let _ = fs::remove_dir_all(e.path());
            continue;
        }
        for v in fs::read_dir(e.path())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|v| Some(v.path()) != keep)
        {
            let _ = fs::remove_dir_all(v.path());
        }
    }
}
/// Gives the space back. The films themselves are not touched.
pub fn clear(dir: &Path) -> Result<(), String> {
    match fs::remove_dir_all(base(dir)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::Track;
    fn film(codec: &str, sound: &str, w: u32, h: u32, depth: u32, mbit: u64) -> Item {
        let mut i = Item::new(Kind::Movie, Path::new("/x.mkv"), "x".into(), "", "");
        i.probe.seconds = 100.0;
        i.size = mbit * 1_000_000 * 100 / 8;
        i.probe.tracks = vec![
            Track {
                kind: "Video".into(),
                codec: codec.into(),
                width: w,
                height: h,
                bit_depth: depth,
                ..Default::default()
            },
            Track {
                kind: "Audio".into(),
                codec: sound.into(),
                ..Default::default()
            },
        ];
        i
    }
    #[test]
    fn who_needs_it() {
        assert_eq!(need(&film("h264", "aac", 1920, 1080, 8, 4)), Need::No);
        assert_eq!(
            need(&film("h264", "aac", 1920, 1080, 8, 9)),
            Need::Yes {
                width: 1280,
                height: 720,
                bits: 2_500_000
            }
        );
        assert!(matches!(
            need(&film("h264", "ac3", 1920, 800, 8, 2)),
            Need::Yes {
                width: 1280,
                height: 534,
                ..
            }
        ));
        assert!(matches!(
            need(&film("hevc", "aac", 640, 360, 8, 1)),
            Need::Yes {
                width: 640,
                height: 360,
                ..
            }
        ));
        assert!(matches!(
            need(&film("hevc", "aac", 3840, 2160, 10, 20)),
            Need::Never(_)
        ));
    }
    #[test]
    fn why_not() {
        let mut i = film("h264", "aac", 640, 360, 8, 1);
        i.probe.tracks.remove(0);
        assert_eq!(fit(&i, 1), Err("it has no picture"));
        i.probe.tracks.clear();
        assert_eq!(fit(&i, 1), Err("the server cannot read this kind of file"));
    }
    #[cfg(unix)]
    #[test]
    fn a_name_that_is_not_text_is_not_converted() {
        let mut i = film("hevc", "aac", 640, 360, 8, 1);
        i.path = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"/\xe9.mkv").into();
        assert!(matches!(need(&i), Need::Never(why) if why.contains("rename")));
    }
}
