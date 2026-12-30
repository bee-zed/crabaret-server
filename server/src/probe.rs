//! Reads what a player needs to know from the header of an MP4 or MKV file. No FFmpeg.
//!
//! For AVI and transport streams (TS, M2TS, MTS) the length (`length.rs`) and the tracks (`avi.rs`,
//! `ts.rs`) are read elsewhere. Those tracks are only listed, see `Probe::listed_only`: the film is
//! sent as it is to any player that knows its kind of file, and is never converted.
use crate::tags::{self, Tags, Words};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// "Video", "Audio" or "Subtitle"
    pub kind: String,
    pub codec: String,
    pub lang: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub forced: bool,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub channels: u32,
    pub rate: u32,
    pub profile: Option<String>,
    pub level: u32,
    pub bit_depth: u32,
    /// The track's own number inside the file
    #[serde(default)]
    pub number: u64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    pub container: String,
    pub seconds: f64,
    pub tracks: Vec<Track>,
    /// All pieces together, for a film cut into pieces; otherwise 0
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub chapters: Vec<Chapter>,
    /// The tracks are listed for people and players to see, and that is all: the film is sent as it
    /// is, whatever they are, and is never converted. So for AVI and TS films.
    #[serde(default)]
    pub listed_only: bool,
    /// Dates and names from inside an MP4, MOV or MKV file; not from any other
    #[serde(default, skip_serializing_if = "Tags::is_empty")]
    pub tags: Tags,
}
/// `at` is in ticks (100 ns)
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub at: i64,
    pub name: String,
}

/// Never fails: a file that cannot be read still gets its container from the extension.
pub fn probe(path: &Path) -> Probe {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let read = || -> Option<Probe> {
        let mut f = File::open(path).ok()?;
        let mut head = [0u8; 12];
        f.read_exact(&mut head).ok()?;
        f.seek(SeekFrom::Start(0)).ok()?;
        if &head[4..8] == b"ftyp" {
            mp4(&mut f, matches!(ext.as_str(), "mp4" | "m4v" | "mov"))
        } else if head[..4] == [0x1A, 0x45, 0xDF, 0xA3] {
            // Not of WebM, which is the same kind of file
            mkv(&mut f, ext == "mkv")
        } else if &head[..4] == b"RIFF" && &head[8..] == b"AVI " {
            Some(listed(
                crate::length::avi(&mut f),
                crate::avi::tracks(&mut f),
            ))
        } else if matches!(ext.as_str(), "ts" | "m2ts" | "mts") {
            Some(listed(crate::length::ts(&mut f), crate::ts::tracks(&mut f)))
        } else {
            None
        }
    };
    let mut p = read().unwrap_or_default();
    order(&mut p);
    p.container = match ext.as_str() {
        "m4v" => "mp4".into(),
        // The names players know these by
        "mts" => "m2ts".into(),
        "divx" => "avi".into(),
        "" => "unknown".into(),
        e => e.into(),
    };
    p
}

/// A film whose tracks are only listed. Either part may be missing.
fn listed(seconds: Option<f64>, tracks: Vec<Track>) -> Probe {
    Probe {
        seconds: seconds.unwrap_or(0.0),
        tracks,
        listed_only: true,
        ..Default::default()
    }
}

/// Chapters in the order of the film, each with a name
fn order(p: &mut Probe) {
    let end = (p.seconds * crate::util::TICKS as f64) as i64;
    let c = &mut p.chapters;
    c.retain(|c| c.at >= 0 && (end <= 0 || c.at < end));
    c.sort_by_key(|c| c.at);
    c.dedup_by_key(|c| c.at);
    c.truncate(1000);
    for (n, c) in c.iter_mut().enumerate() {
        c.name = c
            .name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(200)
            .collect();
        if c.name.is_empty() {
            c.name = format!("Chapter {}", n + 1)
        }
    }
}
pub fn be(b: &[u8]) -> u64 {
    b.iter().fold(0, |a, x| a << 8 | *x as u64)
}
fn lang(s: &str) -> Option<String> {
    let s = s.trim_matches('\0');
    (!s.is_empty() && s != "und").then(|| s.to_string())
}

// ---- MP4 ----
// Files are written by strangers, so what one may ask for is limited: far above any real film, and
// little enough for a phone.
const MOOV: u64 = 64 << 20;
const HEADERS: u64 = 16 << 20;
const TRACKS: usize = 200;
const BOXES: usize = 10_000;
const ELEMENTS: usize = 500_000;
/// (type, body) of each box in a buffer
pub fn boxes(mut b: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut out = vec![];
    while b.len() >= 8 && out.len() < BOXES {
        let (mut size, mut h) = (be(&b[..4]) as usize, 8);
        if size == 1 && b.len() >= 16 {
            size = be(&b[8..16]) as usize;
            h = 16;
        } else if size == 0 {
            size = b.len();
        }
        if size < h || size > b.len() {
            break;
        }
        out.push((&b[4..8], &b[h..size]));
        b = &b[size..];
    }
    out
}
pub fn find<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(b, |b, t| {
        boxes(b).into_iter().find(|x| x.0 == *t).map(|x| x.1)
    })
}
/// The part of an MP4 file that describes the tracks
pub fn moov(f: &mut File) -> Option<Vec<u8>> {
    let len = f.metadata().ok()?.len();
    let mut pos = 0;
    for _ in 0..BOXES * 10 {
        if pos + 8 > len {
            return None;
        }
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 16];
        let n = f.read(&mut h).ok()?;
        let (mut size, mut hl) = (be(&h[..4]), 8);
        if size == 1 && n == 16 {
            size = be(&h[8..16]);
            hl = 16;
        } else if size == 0 {
            size = len - pos;
        }
        if size < hl {
            return None;
        }
        if &h[4..8] == b"moov" {
            if size > MOOV || pos.checked_add(size)? > len {
                return None;
            }
            let mut b = vec![0; (size - hl) as usize];
            f.seek(SeekFrom::Start(pos + hl)).ok()?;
            f.read_exact(&mut b).ok()?;
            return Some(b);
        }
        pos = pos.checked_add(size)?;
    }
    None
}
/// time scale, length, where the fields after them start. Version 0 has 32-bit times, version 1 has
/// 64-bit ones.
pub fn timing(b: &[u8]) -> Option<(u64, u64, usize)> {
    if *b.first()? == 1 {
        Some((be(b.get(20..24)?), be(b.get(24..32)?), 32))
    } else {
        Some((be(b.get(12..16)?), be(b.get(16..20)?), 20))
    }
}
pub fn mp4_number(trak: &[u8]) -> u64 {
    find(trak, &[b"tkhd"])
        .and_then(|h| {
            if h.first() == Some(&1) {
                h.get(20..24)
            } else {
                h.get(12..16)
            }
        })
        .map_or(0, be)
}
/// Dates and names, all from the `moov` part that was read for the tracks
fn mp4_tags(moov: &[u8]) -> Tags {
    let created = find(moov, &[b"mvhd"]).and_then(|h| {
        let at = if h.first() == Some(&1) { 4..12 } else { 4..8 };
        let t = be(h.get(at)?);
        if t == 0 {
            return None;
        }
        // Counted from 1904; a smaller number was counted from 1970 by mistake, as ffmpeg takes it
        let t = if t >= 2_082_844_800 {
            t - 2_082_844_800
        } else {
            t
        };
        i64::try_from(t).ok()
    });
    let mut words = Words::new();
    for (kind, body) in boxes(moov) {
        match kind {
            b"meta" => mp4_meta(body, &mut words),
            b"udta" => {
                for (kind, body) in boxes(body) {
                    if kind == b"meta" {
                        mp4_meta(body, &mut words)
                    } else if let Some(key) = mp4_key(kind) {
                        // QuickTime's way: the length of the text, its language, the text
                        let text = body.get(..2).and_then(|n| body.get(4..4 + be(n) as usize));
                        if let Some(text) = text {
                            words.insert(key.into(), tags::text(text));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Tags::read(&words, created)
}
fn mp4_key(kind: &[u8]) -> Option<&'static str> {
    match kind {
        b"\xa9day" => Some("date"),
        b"\xa9ART" => Some("artist"),
        b"aART" => Some("album_artist"),
        b"\xa9alb" => Some("album"),
        _ => None,
    }
}
/// The list that iTunes and most programs write, with names of their own under "----"
fn mp4_meta(meta: &[u8], words: &mut Words) {
    // In MP4 four bytes of version come first; QuickTime has none
    let skip = if meta.get(4..8) == Some(b"hdlr") {
        0
    } else {
        4
    };
    let Some(list) = meta.get(skip..).and_then(|m| find(m, &[b"ilst"])) else {
        return;
    };
    for (kind, body) in boxes(list) {
        let parts = boxes(body);
        let part = |name: &[u8]| parts.iter().find(|x| x.0 == name).map(|x| x.1);
        let key = match mp4_key(kind) {
            Some(key) => key.to_string(),
            None if kind == b"----" => match part(b"name").and_then(|n| n.get(4..)) {
                Some(name) => tags::text(name).to_lowercase(),
                None => continue,
            },
            None => continue,
        };
        // Its type and language, then the value
        let Some(data) = part(b"data") else {
            continue;
        };
        let (Some(of), Some(value)) = (data.get(..4), data.get(8..)) else {
            continue;
        };
        let value = match be(of) {
            0 | 1 => tags::text(value),
            2 => {
                let wide: Vec<u16> = value
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .take(4000)
                    .map(|c| u16::from_be_bytes(*c))
                    .collect();
                tags::text(String::from_utf16_lossy(&wide).as_bytes())
            }
            _ => continue,
        };
        words.insert(key, value);
    }
}
fn mp4(f: &mut File, tagged: bool) -> Option<Probe> {
    let moov = moov(f)?;
    let mut p = Probe {
        tags: if tagged {
            mp4_tags(&moov)
        } else {
            Tags::default()
        },
        ..Default::default()
    };
    if let Some((scale, dur, _)) = find(&moov, &[b"mvhd"]).and_then(timing) {
        p.seconds = dur as f64 / scale.max(1) as f64;
    }
    let traks: Vec<_> = boxes(&moov)
        .into_iter()
        .filter(|b| b.0 == b"trak")
        .map(|b| b.1)
        .take(TRACKS)
        .collect();
    // Chapter names are stored like subtitles; the other tracks point at them
    let chapters: Vec<u64> = traks
        .iter()
        .filter_map(|t| find(t, &[b"tref", b"chap"]))
        .flat_map(|b| b.as_chunks::<4>().0.iter().map(|c| be(c)))
        .collect();
    // Two ways to keep chapters: as a track of text, or as a list
    let words = |t: &[u8]| {
        find(t, &[b"mdia", b"hdlr"])
            .is_some_and(|h| matches!(h.get(8..12), Some(b"text" | b"sbtl")))
    };
    p.chapters = traks
        .iter()
        .find(|t| chapters.contains(&mp4_number(t)) && words(t))
        .and_then(|t| {
            crate::embedded::mp4_track(
                f,
                t,
                find(&moov, &[b"mvhd"]).and_then(timing)?.0.max(1),
                &mut (4 << 20),
            )
        })
        .map(|c| {
            c.into_iter()
                .map(|c| Chapter {
                    at: c.from,
                    name: c.text,
                })
                .collect::<Vec<_>>()
        })
        .filter(|c| !c.is_empty())
        .or_else(|| find(&moov, &[b"udta", b"chpl"]).map(chpl))
        .unwrap_or_default();
    for trak in traks {
        if let Some(t) =
            mp4_track(trak).filter(|t| t.kind != "Subtitle" || !chapters.contains(&t.number))
        {
            p.tracks.push(t);
        }
    }
    Some(p)
}
/// Nero's list: a time and a name each
fn chpl(b: &[u8]) -> Vec<Chapter> {
    let mut b = b
        .get(if b.first() == Some(&0) { 4 } else { 8 }..)
        .unwrap_or(&[]);
    let n = b.first().copied().unwrap_or(0);
    b = b.get(1..).unwrap_or(&[]);
    let mut out = vec![];
    for _ in 0..n {
        let Some(name) = b.get(8).and_then(|l| b.get(9..9 + *l as usize)) else {
            break;
        };
        out.push(Chapter {
            at: be(&b[..8]) as i64,
            name: String::from_utf8_lossy(name).into_owned(),
        });
        b = &b[9 + name.len()..];
    }
    out
}
fn mp4_track(trak: &[u8]) -> Option<Track> {
    let mdia = find(trak, &[b"mdia"])?;
    let kind = match find(mdia, &[b"hdlr"])?.get(8..12)? {
        b"vide" => "Video",
        b"soun" => "Audio",
        b"sbtl" | b"text" | b"subt" => "Subtitle",
        _ => return None,
    };
    let mut t = Track {
        kind: kind.into(),
        default: true,
        number: mp4_number(trak),
        ..Default::default()
    };
    if let Some(h) = find(trak, &[b"tkhd"]) {
        t.default = h.get(3).is_some_and(|x| x & 1 == 1);
    }
    let (scale, dur, at) = find(mdia, &[b"mdhd"]).and_then(timing)?;
    if let Some(l) = find(mdia, &[b"mdhd"])?.get(at..at + 2) {
        let l = be(l) as u16;
        let s: String = [10, 5, 0]
            .iter()
            .map(|s| ((l >> s & 31) as u8 + 0x60) as char)
            .collect();
        t.lang = lang(&s);
    }
    let stbl = find(mdia, &[b"minf", b"stbl"])?;
    let (kind4, e) = *boxes(find(stbl, &[b"stsd"])?.get(8..)?).first()?;
    t.codec = match kind4 {
        b"avc1" | b"avc3" => "h264",
        b"hvc1" | b"hev1" | b"dvh1" | b"dvhe" => "hevc",
        b"av01" => "av1",
        b"vp09" => "vp9",
        b"vp08" => "vp8",
        b"mp4v" => "mpeg4",
        b"mp4a" => "aac",
        b"ac-3" => "ac3",
        b"ec-3" => "eac3",
        b"Opus" => "opus",
        b"fLaC" => "flac",
        b"alac" => "alac",
        b".mp3" => "mp3",
        b"tx3g" => "mov_text",
        b"dtsc" | b"dtsh" | b"dtsl" => "dts",
        _ => "unknown",
    }
    .into();
    if t.kind == "Video" {
        t.width = be(e.get(24..26)?) as u32;
        t.height = be(e.get(26..28)?) as u32;
        let sub = boxes(e.get(78..).unwrap_or(&[]));
        if let Some((_, c)) = sub.iter().find(|x| x.0 == b"avcC") {
            avc(c, &mut t);
        }
        if let Some((_, c)) = sub.iter().find(|x| x.0 == b"hvcC") {
            hevc(c, &mut t);
        }
        if let Some(s) = find(stbl, &[b"stts"]) {
            let n: u64 = s
                .get(8..)
                .unwrap_or(&[])
                .as_chunks::<8>()
                .0
                .iter()
                .map(|c| be(&c[..4]))
                .sum();
            if dur > 0 {
                t.fps = (n as f64 * scale as f64 / dur as f64 * 1000.0).round() / 1000.0;
            }
        }
    } else if t.kind == "Audio" {
        t.channels = be(e.get(16..18)?) as u32;
        t.rate = be(e.get(24..26)?) as u32;
        if kind4 == b"mp4a" {
            // object type 0x6B and 0x69 inside esds mean MP3
            if let Some((_, d)) = boxes(e.get(28..).unwrap_or(&[]))
                .iter()
                .find(|x| x.0 == b"esds")
            {
                if let Some(i) = d.iter().position(|x| *x == 4) {
                    let mut j = i + 1;
                    while d.get(j).is_some_and(|x| *x == 0x80) {
                        j += 1;
                    }
                    if matches!(d.get(j + 1), Some(0x6B | 0x69)) {
                        t.codec = "mp3".into();
                    }
                }
            }
        }
    }
    Some(t)
}
/// `c`: the settings an H.264 decoder needs, from the second byte on: profile, limits, level
pub fn avc(c: &[u8], t: &mut Track) {
    if c.len() < 4 {
        return;
    }
    t.level = c[3] as u32;
    t.bit_depth = 8;
    let name = match (c[1], c[2] & 0x40 != 0) {
        (66, true) => "Constrained Baseline",
        (66, _) => "Baseline",
        (77, _) => "Main",
        (88, _) => "Extended",
        (100, _) => "High",
        (110, _) => "High 10",
        (122, _) => "High 4:2:2",
        (244, _) => "High 4:4:4",
        _ => return,
    };
    if c[1] == 110 {
        t.bit_depth = 10;
    }
    t.profile = Some(name.into());
}
fn hevc(c: &[u8], t: &mut Track) {
    if c.len() < 18 {
        return;
    }
    t.profile = match c[1] & 31 {
        1 => Some("Main".into()),
        2 => Some("Main 10".into()),
        _ => None,
    };
    t.level = c[12] as u32;
    t.bit_depth = (c[17] & 7) as u32 + 8;
}

// ---- MKV and WebM ----
/// id, body start, body length (None = not stated, as live recordings do)
fn ebml_head(f: &mut File) -> Option<(u32, Option<u64>)> {
    let mut b = [0u8; 8];
    f.read_exact(&mut b[..1]).ok()?;
    let n = b[0].leading_zeros() as usize + 1;
    if n > 4 {
        return None;
    }
    f.read_exact(&mut b[1..n]).ok()?;
    let id = be(&b[..n]) as u32;
    f.read_exact(&mut b[..1]).ok()?;
    let n = b[0].leading_zeros() as usize + 1;
    if n > 8 {
        return None;
    }
    f.read_exact(&mut b[1..n]).ok()?;
    let raw = be(&b[..n]);
    let mask = (1u64 << (7 * n)) - 1;
    Some((id, (raw & mask != mask).then_some(raw & mask)))
}
/// A number of one to eight bytes and how many bytes it took. None inside = not stated.
pub fn vint(b: &[u8]) -> Option<(Option<u64>, usize)> {
    let n = b.first()?.leading_zeros() as usize + 1;
    if n > 8 {
        return None;
    }
    let (raw, mask) = (be(b.get(..n)?), (1u64 << (7 * n)) - 1);
    Some(((raw & mask != mask).then_some(raw & mask), n))
}
pub fn is_mkv(p: &Path) -> bool {
    let mut b = [0u8; 4];
    File::open(p).and_then(|mut f| f.read_exact(&mut b)).is_ok() && b == [0x1A, 0x45, 0xDF, 0xA3]
}
pub fn ebml(mut b: &[u8]) -> Vec<(u32, &[u8])> {
    let mut out = vec![];
    while !b.is_empty() && out.len() < ELEMENTS {
        let n = b[0].leading_zeros() as usize + 1;
        if n > 4 || b.len() <= n {
            break;
        }
        let id = be(&b[..n]) as u32;
        let m = b[n].leading_zeros() as usize + 1;
        if m > 8 || b.len() < n + m {
            break;
        }
        let size = (be(&b[n..n + m]) & ((1u64 << (7 * m)) - 1)) as usize;
        let Some(body) = b.get(n + m..(n + m).saturating_add(size)) else {
            break;
        };
        out.push((id, body));
        b = &b[n + m + size..];
    }
    out
}
fn float(b: &[u8]) -> f64 {
    match b.len() {
        4 => f32::from_bits(be(b) as u32) as f64,
        8 => f64::from_bits(be(b)),
        _ => 0.0,
    }
}
const TAGS: u32 = 0x1254_C367;
/// A piece of the film itself
const CLUSTER: u32 = 0x1F43_B675;
/// The names that count for the whole film, as ffmpeg takes them (matroska_convert_tags): not
/// those of one track, chapter or attachment, not those under a named kind of target, which it
/// puts that name in front of, and of those in a language only the ones marked as the default.
fn mkv_words(b: &[u8], words: &mut Words) {
    for (_, tag) in ebml(b).into_iter().filter(|x| x.0 == 0x7373) {
        let parts = ebml(tag);
        let narrow = parts.iter().filter(|x| x.0 == 0x63C0).any(|x| {
            ebml(x.1).iter().any(|t| {
                t.0 == 0x63CA || matches!(t.0, 0x63C5 | 0x63C9 | 0x63C4 | 0x63C6) && be(t.1) != 0
            })
        });
        if narrow {
            continue;
        }
        for (_, simple) in parts.iter().filter(|x| x.0 == 0x67C8) {
            let e = ebml(simple);
            let get = |id| e.iter().find(|x| x.0 == id).map(|x| x.1);
            let Some(name) = get(0x45A3) else {
                continue;
            };
            let plain = get(0x447A).is_none_or(|l| l.starts_with(b"und"));
            if !plain && get(0x4484).is_none_or(|d| be(d) == 0) {
                continue;
            }
            let name = tags::text(name).to_lowercase();
            match get(0x4487) {
                Some(value) => words.insert(name, tags::text(value)),
                None => words.remove(&name),
            };
        }
    }
}
/// `tagged`: also dates and names are wanted
fn mkv(f: &mut File, tagged: bool) -> Option<Probe> {
    let len = f.metadata().ok()?.len();
    let (_, n) = ebml_head(f)?;
    f.seek(SeekFrom::Current(n? as i64)).ok()?;
    let (id, _) = ebml_head(f)?;
    if id != 0x1853_8067 {
        return None;
    }
    let (mut p, mut info, mut tracks) = (Probe::default(), false, false);
    // The chapters often come after the film itself; the list at the front says where
    let start = f.stream_position().ok()?;
    let (mut far, mut named) = (None, false);
    let mut left = 3 * HEADERS;
    // Lists of tags by where they begin, and where the list at the front says others are
    let (mut lists, mut listed) = (BTreeMap::new(), vec![]);
    let (mut made, mut tags_left) = (None, HEADERS);
    for _ in 0..100_000 {
        // Tags may lie anywhere before the film itself, so those files are walked up to it
        if info && tracks && !tagged || f.stream_position().ok()? >= len {
            break;
        }
        let at = f.stream_position().ok()?;
        let Some((id, size)) = ebml_head(f) else {
            break;
        };
        if id == CLUSTER && info && tracks {
            break;
        }
        let Some(size) = size else { break };
        if id == TAGS && tagged && size <= tags_left && size <= len {
            tags_left -= size;
            let mut b = vec![0; size as usize];
            // A film whose tags are cut off is still a film
            if f.read_exact(&mut b).is_err() {
                break;
            }
            lists.insert(at, b);
        } else if matches!(id, 0x1549_A966 | 0x1654_AE6B | CHAPTERS | 0x114D_9B74)
            && size <= HEADERS
            && size <= len
            && size <= left
        {
            left -= size;
            let mut b = vec![0; size as usize];
            // Once the length and the tracks are read, a film with broken rest is still a film
            if f.read_exact(&mut b).is_err() {
                if info && tracks {
                    break;
                }
                return None;
            }
            if id == 0x1549_A966 {
                let e = ebml(&b);
                let scale = e
                    .iter()
                    .find(|x| x.0 == 0x2AD7B1)
                    .map_or(1_000_000, |x| be(x.1));
                p.seconds = e.iter().find(|x| x.0 == 0x4489).map_or(0.0, |x| float(x.1))
                    * scale as f64
                    / 1e9;
                // Nanoseconds from the start of 2001
                made = e
                    .iter()
                    .find(|x| x.0 == 0x4461 && x.1.len() == 8 && tagged)
                    .map(|x| (be(x.1) as i64).div_euclid(1_000_000_000) + 978_307_200);
                info = true;
            } else if id == CHAPTERS {
                p.chapters = mkv_chapters(&b);
                named = true;
            } else if id == 0x114D_9B74 {
                let seeks = ebml(&b)
                    .into_iter()
                    .filter(|x| x.0 == 0x4DBB)
                    .map(|x| ebml(x.1))
                    .filter(|s| s.iter().any(|x| x.0 == 0x53AB && be(x.1) == TAGS as u64))
                    .filter_map(|s| s.iter().find(|x| x.0 == 0x53AC).map(|x| be(x.1)));
                listed.extend(seeks.take(16));
                far = ebml(&b)
                    .into_iter()
                    .filter(|x| x.0 == 0x4DBB)
                    .map(|x| ebml(x.1))
                    .find(|s| {
                        s.iter()
                            .any(|x| x.0 == 0x53AB && be(x.1) == CHAPTERS as u64)
                    })
                    .and_then(|s| s.iter().find(|x| x.0 == 0x53AC).map(|x| be(x.1)))
                    .or(far);
            } else {
                p.tracks = ebml(&b)
                    .into_iter()
                    .filter(|x| x.0 == 0xAE)
                    .filter_map(|x| mkv_track(x.1))
                    .take(TRACKS)
                    .collect();
                tracks = true;
            }
        } else if i64::try_from(size)
            .ok()
            .and_then(|n| f.seek(SeekFrom::Current(n)).ok())
            .is_none()
        {
            if info && tracks {
                break;
            }
            return None;
        }
    }
    if let Some(at) = far
        .filter(|_| tracks && !named)
        .and_then(|n| start.checked_add(n))
    {
        // A film without readable chapters is still a film
        p.chapters = (|| {
            f.seek(SeekFrom::Start(at)).ok()?;
            let (id, size) = ebml_head(f)?;
            let size = size.filter(|s| id == CHAPTERS && *s < 16 << 20 && *s <= len)?;
            let mut b = vec![0; size as usize];
            f.read_exact(&mut b).ok()?;
            Some(mkv_chapters(&b))
        })()
        .unwrap_or_default();
    }
    if tagged && tracks {
        // Those that lie behind the film itself
        for at in listed.into_iter().filter_map(|n| start.checked_add(n)) {
            if lists.contains_key(&at) || lists.len() >= 16 {
                continue;
            }
            let list = (|| {
                f.seek(SeekFrom::Start(at)).ok()?;
                let (id, size) = ebml_head(f)?;
                let size = size.filter(|s| id == TAGS && *s <= tags_left && *s <= len)?;
                let mut b = vec![0; size as usize];
                f.read_exact(&mut b).ok()?;
                Some(b)
            })();
            if let Some(b) = list {
                tags_left -= b.len() as u64;
                lists.insert(at, b);
            }
        }
        let mut words = Words::new();
        for b in lists.values() {
            mkv_words(b, &mut words);
        }
        p.tags = Tags::read(&words, made);
    }
    tracks.then_some(p)
}
const CHAPTERS: u32 = 0x1043_A770;
/// One of the lists a file may hold: the one it marks as the usual one, or else the first. Hidden
/// chapters stay hidden.
fn mkv_chapters(b: &[u8]) -> Vec<Chapter> {
    let on = |e: &[(u32, &[u8])], id| e.iter().any(|x| x.0 == id && be(x.1) == 1);
    let all: Vec<_> = ebml(b)
        .into_iter()
        .filter(|x| x.0 == 0x45B9)
        .map(|x| x.1)
        .take(TRACKS)
        .collect();
    let Some(e) = all
        .iter()
        .find(|e| on(&ebml(e), 0x45DB))
        .or(all.first())
        .map(|e| ebml(e))
    else {
        return vec![];
    };
    e.iter()
        .filter(|x| x.0 == 0xB6)
        .map(|x| ebml(x.1))
        .filter(|a| !on(a, 0x98))
        .filter_map(|a| {
            let at = a.iter().find(|x| x.0 == 0x91).map(|x| be(x.1))?;
            let name = a
                .iter()
                .find(|x| x.0 == 0x80)
                .and_then(|d| ebml(d.1).into_iter().find(|x| x.0 == 0x85))
                .map(|x| String::from_utf8_lossy(x.1).trim_matches('\0').to_string());
            Some(Chapter {
                at: i64::try_from(at / 100).ok()?,
                name: name.unwrap_or_default(),
            })
        })
        .take(5000)
        .collect()
}
fn mkv_track(b: &[u8]) -> Option<Track> {
    let e = ebml(b);
    let get = |id| e.iter().find(|x| x.0 == id).map(|x| x.1);
    let text = |id| {
        get(id).map(|b| {
            String::from_utf8_lossy(&b[..b.len().min(800)])
                .trim_matches('\0')
                .chars()
                .take(200)
                .collect::<String>()
        })
    };
    let kind = match be(get(0x83)?) {
        1 => "Video",
        2 => "Audio",
        17 => "Subtitle",
        _ => return None,
    };
    let codec_id = text(0x86)?;
    let mut t = Track {
        kind: kind.into(),
        lang: lang(&text(0x22B59C).unwrap_or_else(|| "eng".into())),
        title: text(0x536E),
        default: get(0x88).is_none_or(|b| be(b) == 1),
        number: be(get(0xD7)?),
        forced: get(0x55AA).is_some_and(|b| be(b) == 1),
        ..Default::default()
    };
    t.codec = match codec_id.as_str() {
        "V_MPEG4/ISO/AVC" => "h264",
        "V_MPEGH/ISO/HEVC" => "hevc",
        "V_AV1" => "av1",
        "V_VP9" => "vp9",
        "V_VP8" => "vp8",
        "V_MPEG2" => "mpeg2video",
        "A_AC3" => "ac3",
        "A_EAC3" => "eac3",
        "A_OPUS" => "opus",
        "A_VORBIS" => "vorbis",
        "A_FLAC" => "flac",
        "A_MPEG/L3" => "mp3",
        "A_TRUEHD" => "truehd",
        "S_TEXT/UTF8" => "subrip",
        "S_TEXT/ASCII" => "subrip",
        "S_TEXT/ASS" | "S_TEXT/SSA" | "S_ASS" | "S_SSA" => "ass",
        "S_TEXT/WEBVTT" => "webvtt",
        "S_HDMV/PGS" => "pgssub",
        "S_VOBSUB" => "dvdsub",
        c if c.starts_with("A_AAC") => "aac",
        c if c.starts_with("A_DTS") => "dts",
        c if c.starts_with("A_PCM") => "pcm",
        c if c.starts_with("V_MPEG4") => "mpeg4",
        _ => "unknown",
    }
    .into();
    if let Some(v) = get(0xE0).map(ebml) {
        let n = |id| v.iter().find(|x| x.0 == id).map_or(0, |x| be(x.1) as u32);
        (t.width, t.height) = (n(0xB0), n(0xBA));
    }
    if let Some(a) = get(0xE1).map(ebml) {
        t.channels = a.iter().find(|x| x.0 == 0x9F).map_or(1, |x| be(x.1) as u32);
        t.rate = a
            .iter()
            .find(|x| x.0 == 0xB5)
            .map_or(8000.0, |x| float(x.1)) as u32;
    }
    if let Some(d) = get(0x23E383).map(be).filter(|d| *d > 0 && kind == "Video") {
        t.fps = (1e12 / d as f64).round() / 1000.0;
    }
    match (t.codec.as_str(), get(0x63A2)) {
        ("h264", Some(c)) => avc(c, &mut t),
        ("hevc", Some(c)) => hevc(c, &mut t),
        _ => {}
    }
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chapters_of_both_kinds() {
        let mut b = vec![1, 0, 0, 0, 0, 0, 0, 0, 2];
        for (t, n) in [(0u64, "Start"), (300_000_000, "")] {
            b.extend(t.to_be_bytes());
            b.push(n.len() as u8);
            b.extend(n.as_bytes());
        }
        let mut p = Probe {
            seconds: 60.0,
            chapters: chpl(&b),
            ..Default::default()
        };
        order(&mut p);
        assert_eq!(
            p.chapters,
            [
                Chapter {
                    at: 0,
                    name: "Start".into()
                },
                Chapter {
                    at: 300_000_000,
                    name: "Chapter 2".into()
                }
            ]
        );
        assert!(chpl(&b[..15]).is_empty());
        let el = |id: &[u8], b: Vec<u8>| [id.to_vec(), vec![0x80 | b.len() as u8], b].concat();
        let atom = |ns: u32, hidden: u8, name: &str| {
            el(
                &[0xB6],
                [
                    el(&[0x91], ns.to_be_bytes().to_vec()),
                    el(&[0x98], vec![hidden]),
                    el(&[0x80], el(&[0x85], name.as_bytes().to_vec())),
                ]
                .concat(),
            )
        };
        let list = |usual: u8, atoms: Vec<Vec<u8>>| {
            el(
                &[0x45, 0xB9],
                [el(&[0x45, 0xDB], vec![usual]), atoms.concat()].concat(),
            )
        };
        let b = [
            list(0, vec![atom(0, 0, "No")]),
            list(
                1,
                vec![
                    atom(2_000_000_000, 0, "Two"),
                    atom(1, 1, "Hidden"),
                    atom(1_000_000_000, 0, "One"),
                ],
            ),
        ]
        .concat();
        let mut p = Probe {
            seconds: 60.0,
            chapters: mkv_chapters(&b),
            ..Default::default()
        };
        order(&mut p);
        assert_eq!(
            p.chapters,
            [
                Chapter {
                    at: 10_000_000,
                    name: "One".into()
                },
                Chapter {
                    at: 20_000_000,
                    name: "Two".into()
                }
            ]
        );
    }
    #[test]
    fn chapters_after_the_film() {
        let el = |id: u32, b: Vec<u8>| {
            [
                id.to_be_bytes()
                    .into_iter()
                    .skip_while(|x| *x == 0)
                    .collect(),
                (0x4000u16 | b.len() as u16).to_be_bytes().to_vec(),
                b,
            ]
            .concat()
        };
        let rest = [
            el(0x1549_A966, el(0x4489, 90_000f64.to_be_bytes().to_vec())),
            el(
                0x1654_AE6B,
                el(
                    0xAE,
                    [
                        el(0xD7, vec![1]),
                        el(0x83, vec![1]),
                        el(0x86, b"V_VP9".to_vec()),
                    ]
                    .concat(),
                ),
            ),
            el(0x1F43_B675, vec![0; 3000]),
        ]
        .concat();
        let head = |at: u32| {
            el(
                0x114D_9B74,
                el(
                    0x4DBB,
                    [
                        el(0x53AB, CHAPTERS.to_be_bytes().to_vec()),
                        el(0x53AC, at.to_be_bytes().to_vec()),
                    ]
                    .concat(),
                ),
            )
        };
        let far = (head(0).len() + rest.len()) as u32;
        let late = el(
            CHAPTERS,
            el(
                0x45B9,
                el(
                    0xB6,
                    [
                        el(0x91, 5_000_000_000u64.to_be_bytes().to_vec()),
                        el(0x80, el(0x85, b"Late".to_vec())),
                    ]
                    .concat(),
                ),
            ),
        );
        let f = std::env::temp_dir().join(format!("late-{}.mkv", std::process::id()));
        for (at, want) in [(far, 1), (far + 9, 0), (u32::MAX, 0)] {
            std::fs::write(
                &f,
                [
                    el(0x1A45_DFA3, vec![]),
                    el(0x1853_8067, [head(at), rest.clone(), late.clone()].concat()),
                ]
                .concat(),
            )
            .unwrap();
            let p = probe(&f);
            assert_eq!(
                (p.seconds, p.tracks.len(), p.chapters.len()),
                (90.0, 1, want)
            );
        }
        std::fs::remove_file(f).unwrap();
    }
    fn atom(kind: &[u8], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    }
    /// A value of the list that iTunes writes
    fn item(kind: &[u8], value: &[u8]) -> Vec<u8> {
        atom(
            kind,
            &atom(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0], value].concat()),
        )
    }
    fn mvhd(version: u8, created: u64) -> Vec<u8> {
        let mut b = vec![version, 0, 0, 0];
        match version {
            0 => b.extend((created as u32).to_be_bytes()),
            _ => b.extend(created.to_be_bytes()),
        }
        b.resize(120, 0);
        atom(b"mvhd", &b)
    }
    fn read(name: &str, b: &[u8]) -> Probe {
        let f = std::env::temp_dir().join(format!("tags-{}-{name}", crate::util::random_hex(8)));
        std::fs::write(&f, b).unwrap();
        let p = probe(&f);
        std::fs::remove_file(f).unwrap();
        p
    }
    fn movie(parts: &[Vec<u8>]) -> Vec<u8> {
        [atom(b"ftyp", b"isom"), atom(b"moov", &parts.concat())].concat()
    }
    /// 2019-07-14 10:30:00, as MP4 counts
    const MADE: u64 = 1_563_100_200 + 2_082_844_800;
    fn day(t: Option<i64>) -> String {
        t.map(|t| crate::util::iso(t)[..10].to_string())
            .unwrap_or_default()
    }

    #[test]
    fn dates_and_names_of_mp4() {
        let list = [
            item(b"\xa9nam", b"Not used"),
            item(b"\xa9ART", b"A; B"),
            item(b"aART", b"C"),
            item(b"\xa9alb", b"An album"),
            item(b"\xa9day", b"2015-03-02T08:00:00Z"),
        ]
        .concat();
        let meta = [vec![0; 4], atom(b"hdlr", &[0; 25]), atom(b"ilst", &list)].concat();
        let udta = atom(b"udta", &atom(b"meta", &meta));
        for version in [0, 1] {
            let p = read("a.mp4", &movie(&[mvhd(version, MADE), udta.clone()]));
            assert_eq!(day(p.tags.created), "2019-07-14");
            assert_eq!(day(p.tags.date), "2015-03-02");
            assert_eq!(p.tags.artists, ["A", "B"]);
            assert_eq!(p.tags.album_artist.as_deref(), Some("C"));
            assert_eq!(p.tags.album.as_deref(), Some("An album"));
        }
        // As QuickTime writes them
        let text = |kind: &[u8], v: &str| {
            let head = [(v.len() as u16).to_be_bytes(), [0x55, 0xC4]].concat();
            atom(kind, &[head, v.into()].concat())
        };
        let udta = atom(
            b"udta",
            &[text(b"\xa9ART", "Q"), text(b"\xa9day", "2001")].concat(),
        );
        let p = read("a.mov", &movie(&[mvhd(0, 0), udta]));
        assert_eq!((p.tags.created, p.tags.year), (None, Some(2001)));
        assert_eq!(p.tags.artists, ["Q"]);
        // A name of its own, which beats the artist
        let own = atom(
            b"----",
            &[
                atom(b"mean", b"\0\0\0\0com.apple.iTunes"),
                atom(b"name", b"\0\0\0\0ARTISTS"),
                atom(b"data", b"\0\0\0\x01\0\0\0\0X/Y"),
            ]
            .concat(),
        );
        let meta = [atom(b"hdlr", &[0; 25]), atom(b"ilst", &own)].concat();
        let p = read("b.m4v", &movie(&[atom(b"udta", &atom(b"meta", &meta))]));
        assert_eq!(p.tags.artists, ["X", "Y"]);
    }

    #[test]
    fn broken_and_huge_mp4_tags() {
        let big = vec![b'x'; 5 << 20];
        let list = [item(b"\xa9alb", &big), item(b"\xa9ART", b"After it")].concat();
        let meta = [vec![0; 4], atom(b"ilst", &list)].concat();
        let udta = atom(b"udta", &atom(b"meta", &meta));
        let whole = movie(&[mvhd(1, u64::MAX), udta]);
        let p = read("a.mp4", &whole);
        assert_eq!(p.tags.album.map(|a| a.len()), Some(1000));
        assert_eq!(
            (p.tags.artists, p.tags.created),
            (vec!["After it".into()], None)
        );
        // Cut off anywhere, and with sizes that cannot be
        let small = movie(&[
            mvhd(0, MADE),
            atom(
                b"udta",
                &atom(
                    b"meta",
                    &[vec![0; 4], atom(b"ilst", &item(b"\xa9ART", b"A"))].concat(),
                ),
            ),
        ]);
        for n in 0..small.len() {
            read("cut.mp4", &small[..n]);
        }
        for at in 12..small.len().saturating_sub(4) {
            for size in [[0xFF; 4], [0, 0, 0, 1], [0, 0, 0, 0]] {
                let mut b = small.clone();
                b[at..at + 4].copy_from_slice(&size);
                read("odd.mp4", &b);
            }
        }
    }

    fn el(id: u32, b: &[u8]) -> Vec<u8> {
        let id: Vec<u8> = id
            .to_be_bytes()
            .into_iter()
            .skip_while(|x| *x == 0)
            .collect();
        let size = (0x0100_0000_0000_0000 | b.len() as u64).to_be_bytes();
        [&id[..], &size, b].concat()
    }
    fn simple(name: &str, value: &str, more: &[u8]) -> Vec<u8> {
        let b = [
            el(0x45A3, name.as_bytes()),
            el(0x4487, value.as_bytes()),
            more.to_vec(),
        ];
        el(0x67C8, &b.concat())
    }
    fn tag(targets: &[u8], simples: &[Vec<u8>]) -> Vec<u8> {
        el(0x7373, &[el(0x63C0, targets), simples.concat()].concat())
    }
    /// A film with these tags, before the film itself or behind it
    fn matroska(tags: &[Vec<u8>], behind: bool) -> Vec<u8> {
        let made: i64 = (1_563_100_200 - 978_307_200) * 1_000_000_000;
        let info = el(
            0x1549_A966,
            &[
                el(0x4489, &90_000f64.to_be_bytes()),
                el(0x4461, &made.to_be_bytes()),
            ]
            .concat(),
        );
        let track = [el(0xD7, &[1]), el(0x83, &[1]), el(0x86, b"V_VP9")].concat();
        let tracks = el(0x1654_AE6B, &el(0xAE, &track));
        let film = el(0x1F43_B675, &[0; 3000]);
        let tags = el(TAGS, &tags.concat());
        let seek = |at: u64| {
            el(
                0x114D_9B74,
                &el(
                    0x4DBB,
                    &[
                        el(0x53AB, &TAGS.to_be_bytes()),
                        el(0x53AC, &at.to_be_bytes()),
                    ]
                    .concat(),
                ),
            )
        };
        let body = if behind {
            let at = seek(0).len() + info.len() + tracks.len() + film.len();
            [seek(at as u64), info, tracks, film, tags].concat()
        } else {
            [info, tags, tracks, film].concat()
        };
        [el(0x1A45_DFA3, &[]), el(0x1853_8067, &body)].concat()
    }

    #[test]
    fn dates_and_names_of_matroska() {
        let tags = [
            tag(
                &el(0x68CA, &[50]),
                &[
                    simple("ARTIST", "First", &[]),
                    simple("ALBUM", "An album", &[]),
                    simple("DATE_RELEASED", "2012-05-06", &[]),
                    simple("TITLE", "Not used", &[]),
                ],
            ),
            // The last one counts
            tag(
                &[],
                &[
                    simple("artist", "A/B", &[]),
                    simple("ALBUM_ARTIST", "C", &[]),
                ],
            ),
            // None of these count: one track, a named kind of target, another language
            tag(&el(0x63C5, &[9]), &[simple("ARTIST", "Of a track", &[])]),
            tag(
                &el(0x63CA, b"ALBUM"),
                &[simple("ARTIST", "Of the album", &[])],
            ),
            tag(&[], &[simple("ARTIST", "In German", &el(0x447A, b"ger"))]),
        ];
        // Also between the tracks and the film, where no list names them
        let mut late = matroska(&tags, false);
        let at = |b: &[u8], id: u32| b.windows(4).position(|w| w == id.to_be_bytes()).unwrap();
        let (from, to, film) = (at(&late, TAGS), at(&late, 0x1654_AE6B), at(&late, CLUSTER));
        late[from..film].rotate_left(to - from);
        assert_eq!(read("late.mkv", &late).tags.artists, ["A", "B"]);
        for behind in [false, true] {
            let p = read("a.mkv", &matroska(&tags, behind));
            assert_eq!(p.tags.artists, ["A", "B"], "{behind}");
            assert_eq!(p.tags.album.as_deref(), Some("An album"));
            assert_eq!(p.tags.album_artist.as_deref(), Some("C"));
            assert_eq!(day(p.tags.date), "2012-05-06");
            assert_eq!(day(p.tags.created), "2019-07-14");
            assert_eq!((p.seconds, p.tracks.len()), (90.0, 1));
            // Nothing from a WebM file
            assert!(read("a.webm", &matroska(&tags, behind)).tags.is_empty());
        }
    }

    #[test]
    fn tags_that_ffmpeg_writes() {
        let Some(films) = crate::testfilms::Films::new("tags") else {
            return;
        };
        let mut said = vec![];
        for w in [
            "title=Not used",
            "artist=One;Two",
            "album=An album",
            "date=2015",
            "creation_time=2019-07-14T10:30:00Z",
        ] {
            said.extend(["-metadata", w]);
        }
        for name in ["a.mp4", "a.mov", "a.mkv"] {
            let t = probe(&films.make(name, &[], &said)).tags;
            assert_eq!(t.artists, ["One", "Two"], "{name}");
            assert_eq!(t.album.as_deref(), Some("An album"), "{name}");
            assert_eq!((t.year, day(t.date).as_str()), (Some(2015), "2015-01-01"));
            assert_eq!(day(t.created), "2019-07-14", "{name}");
        }
    }

    #[test]
    fn what_is_broken_behind_the_tracks_costs_no_film() {
        // Chapters and a list of places that are cut off, and an element of an absurd size
        let whole = matroska(&[], false);
        let film = whole
            .windows(4)
            .position(|w| w == CLUSTER.to_be_bytes())
            .unwrap();
        let cut = |id: u32, size: u64| {
            let mut b = whole[..film].to_vec();
            b.extend(id.to_be_bytes());
            b.extend((0x0100_0000_0000_0000 | size).to_be_bytes());
            b.extend([0; 10]);
            b
        };
        for b in [
            cut(CHAPTERS, 5000),
            cut(0x114D_9B74, 5000),
            cut(0x1234_5678, (1 << 56) - 2),
        ] {
            let p = read("a.mkv", &b);
            assert_eq!((p.seconds, p.tracks.len()), (90.0, 1));
        }
    }

    #[test]
    fn broken_and_huge_matroska_tags() {
        let big = "x".repeat(5 << 20);
        let tags = [tag(
            &[],
            &[simple("ALBUM", &big, &[]), simple("ARTIST", "A", &[])],
        )];
        let p = read("a.mkv", &matroska(&tags, true));
        assert_eq!(p.tags.album.map(|a| a.len()), Some(1000));
        assert_eq!(p.tags.artists, ["A"]);
        // Past what is read at all: the film is still there
        let huge = "x".repeat(17 << 20);
        let tags = [tag(&[], &[simple("ALBUM", &huge, &[])])];
        for behind in [false, true] {
            let p = read("a.mkv", &matroska(&tags, behind));
            assert_eq!((p.tags.album, p.tracks.len()), (None, 1), "{behind}");
        }
        let small = matroska(&[tag(&[], &[simple("ARTIST", "A", &[])])], false);
        for n in 0..small.len().min(400) {
            read("cut.mkv", &small[..n]);
        }
        for at in 4..small.len().min(300) {
            let mut b = small.clone();
            b[at] = 0xFF;
            read("odd.mkv", &b);
        }
    }
    #[test]
    fn broken_files_do_not_panic() {
        let d = std::env::temp_dir().join(format!("probe-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut seed = 7u32;
        for n in 0..400usize {
            let mut b: Vec<u8> = (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            if n % 2 == 0 && n > 16 {
                b[4..8].copy_from_slice(b"ftyp");
                b[..4].copy_from_slice(&[0, 0, 0, 8]);
                b[8..16].copy_from_slice(&[0, 0, 0, (n - 8) as u8, b'm', b'o', b'o', b'v']);
            } else if n > 8 {
                b[..4].copy_from_slice(&[0x1A, 0x45, 0xDF, 0xA3]);
            }
            let f = d.join("x.mp4");
            std::fs::write(&f, &b).unwrap();
            let p = probe(&f);
            crate::embedded::extract(&f, &p.tracks);
            let t = [Track {
                number: 1,
                codec: "subrip".into(),
                ..Default::default()
            }];
            crate::embedded::extract(&f, &t);
        }
        std::fs::remove_dir_all(d).unwrap();
    }
}
