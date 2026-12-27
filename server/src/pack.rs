//! Films that are already cut into pieces: HLS (.m3u8) and DASH (.mpd). They are sent as they are,
//! nothing is converted. For DASH the matching HLS lists are written from the DASH one, because
//! every app made for Jellyfin plays HLS.
use crate::probe::{Probe, Track};
use quick_xml::{events::Event, Reader};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{Arc, Mutex},
    time::SystemTime,
};

#[derive(Default, Debug)]
pub struct Pack {
    /// Address of the first list, relative to the folder of the package
    pub main: String,
    pub probe: Probe,
    /// Every file that belongs to the film, relative to the same folder. Nothing else is sent.
    pub files: HashSet<String>,
    /// Lists written by this server, by name
    pub lists: HashMap<String, String>,
}
type Res<T> = Result<T, String>;
/// Lists are written by strangers. A film of four hours in twenty versions has some 100,000 pieces;
/// more than this no film has.
const MOST: usize = 200_000;
const NAMES: usize = 16 << 20;
const VERSIONS: usize = 500;
fn fits(pieces: usize, name: usize) -> Res<()> {
    if pieces > MOST || pieces.saturating_mul(name) > NAMES {
        Err("too many pieces".into())
    } else {
        Ok(())
    }
}

pub fn is_list(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("mpd"))
}
/// Names that say nothing about the film: master.m3u8, hls/, 720p/
pub fn plain_name(s: &str) -> bool {
    let l = s.to_lowercase();
    [
        "master",
        "index",
        "manifest",
        "playlist",
        "stream",
        "main",
        "video",
        "prog_index",
        "output",
        "out",
        "hls",
        "dash",
        "cmaf",
    ]
    .contains(&l.as_str())
        || l.strip_suffix('p')
            .is_some_and(|n| n.len() > 2 && n.bytes().all(|b| b.is_ascii_digit()))
}
/// The films opened last, so that a list is not read again for every piece
pub fn cached(p: &Path) -> Res<Arc<Pack>> {
    type Entry = (std::path::PathBuf, Option<SystemTime>, Arc<Pack>);
    static LAST: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let t = fs::metadata(p).and_then(|m| m.modified()).ok();
    if let Some(x) = LAST.lock().unwrap().iter().find(|x| x.0 == p && x.1 == t) {
        return Ok(x.2.clone());
    }
    let new = Arc::new(read(p)?);
    let mut l = LAST.lock().unwrap();
    l.retain(|x| x.0 != p);
    while l.len() >= 8
        || !l.is_empty()
            && l.iter().map(|x| x.2.files.len()).sum::<usize>() + new.files.len() > MOST
    {
        l.remove(0);
    }
    l.push((p.into(), t, new.clone()));
    Ok(new)
}
pub fn read(p: &Path) -> Res<Pack> {
    let mut k = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mpd")) {
        dash(p)?
    } else {
        hls(p)?
    };
    let dir = p.parent().ok_or("no folder")?;
    k.probe.size = k
        .files
        .iter()
        .filter_map(|f| fs::metadata(dir.join(f)).ok())
        .map(|m| m.len())
        .sum();
    if k.probe.size == 0 {
        return Err("its pieces are missing".into());
    }
    Ok(k)
}
fn text(p: &Path) -> Res<String> {
    if fs::metadata(p).map_err(|e| e.to_string())?.len() > 8 << 20 {
        return Err("the list is too large".into());
    }
    let t = String::from_utf8(fs::read(p).map_err(|e| e.to_string())?)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    Ok(match t.strip_prefix('\u{feff}') {
        Some(x) => x.into(),
        None => t,
    })
}
/// Joins an address in a list to the folder of that list. None: it is elsewhere, or tries to leave
/// the folder.
fn join(base: &str, uri: &str) -> Option<String> {
    let u = uri.split(['?', '#']).next()?;
    if u.is_empty() || u.starts_with('/') || u.contains("://") || u.starts_with("data:") {
        return None;
    }
    let u = percent_encoding::percent_decode_str(u).decode_utf8().ok()?;
    let mut out: Vec<&str> = base.split('/').filter(|s| !s.is_empty()).collect();
    for s in u.split('/') {
        match s {
            "" | "." => {}
            ".." => {
                out.pop()?;
            }
            s if s.contains(['\\', '\0']) || crate::platform::odd_name(s) => return None,
            s => out.push(s),
        }
    }
    (!out.is_empty())
        .then(|| out.join("/"))
        .filter(|f| f.len() <= 1024)
}
fn folder(f: &str) -> &str {
    f.rfind('/').map_or("", |i| &f[..i + 1])
}
pub fn address(f: &str) -> String {
    const KEEP: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    f.split('/')
        .map(|s| percent_encoding::utf8_percent_encode(s, KEEP).to_string())
        .collect::<Vec<_>>()
        .join("/")
}
/// "avc1.640028" -> ("h264", video)
fn codec(c: &str) -> (&'static str, bool) {
    match c
        .trim()
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "avc1" | "avc3" => ("h264", true),
        "hvc1" | "hev1" | "dvh1" | "dvhe" => ("hevc", true),
        "av01" => ("av1", true),
        "vp09" | "vp9" => ("vp9", true),
        "ac-3" => ("ac3", false),
        "ec-3" => ("eac3", false),
        "opus" => ("opus", false),
        "flac" => ("flac", false),
        "mp3" => ("mp3", false),
        "mp4a" if matches!(c.trim(), "mp4a.40.34" | "mp4a.69" | "mp4a.6B" | "mp4a.6b") => {
            ("mp3", false)
        }
        _ => ("aac", false),
    }
}
fn sound(
    codec: &str,
    lang: Option<String>,
    title: Option<String>,
    channels: u32,
    default: bool,
) -> Track {
    Track {
        kind: "Audio".into(),
        codec: codec.into(),
        lang,
        title,
        channels: if channels == 0 { 2 } else { channels },
        default,
        ..Default::default()
    }
}

// ---- HLS

/// A=1,B="x,y" -> pairs
fn attributes(s: &str) -> HashMap<String, String> {
    let (mut out, mut rest) = (HashMap::new(), s);
    while let Some((k, v)) = rest.split_once('=') {
        let (v, r) = match v.strip_prefix('"') {
            Some(q) => {
                let e = q.find('"').unwrap_or(q.len());
                (&q[..e], q.get(e + 1..).unwrap_or(""))
            }
            None => {
                let e = v.find(',').unwrap_or(v.len());
                (&v[..e], &v[e..])
            }
        };
        out.insert(k.trim().to_string(), v.to_string());
        rest = r.trim_start_matches([',', ' ']);
    }
    out
}
/// The length of one media list. Adds what it names to `files`.
fn media(t: &str, base: &str, files: &mut HashSet<String>) -> Res<f64> {
    let (mut s, mut names) = (0.0, 0);
    let one = |files: &mut HashSet<String>, names: &mut usize, u: Option<String>| -> Res<()> {
        if let Some(u) = u {
            *names += u.len();
            files.insert(u);
        }
        if files.len() > MOST || *names > NAMES {
            Err("too many pieces".into())
        } else {
            Ok(())
        }
    };
    for l in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(d) = l.strip_prefix("#EXTINF:") {
            s += d
                .split(',')
                .next()
                .and_then(|d| d.trim().parse::<f64>().ok())
                .unwrap_or(0.0)
        } else if l.starts_with("#EXT-X-MAP:") || l.starts_with("#EXT-X-KEY:") {
            one(
                files,
                &mut names,
                l.split_once(':')
                    .and_then(|x| attributes(x.1).remove("URI"))
                    .and_then(|u| join(base, &u)),
            )?
        } else if !l.starts_with('#') {
            one(files, &mut names, join(base, l))?
        }
    }
    Ok(s)
}
fn hls(p: &Path) -> Res<Pack> {
    let t = text(p)?;
    if !t.trim_start().starts_with("#EXTM3U") {
        return Err("not an HLS list".into());
    }
    let dir = p.parent().ok_or("no folder")?;
    let main = p
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("its name cannot be read")?
        .to_string();
    let mut k = Pack {
        files: HashSet::from([main.clone()]),
        main,
        ..Default::default()
    };
    k.probe.container = "hls".into();
    if !t.contains("#EXT-X-STREAM-INF:") {
        if !t.contains("#EXTINF:") {
            return Err("an empty list".into());
        }
        k.probe.seconds = media(&t, "", &mut k.files)?;
        if k.files.len() < 2 {
            return Err("its pieces are not in this folder".into());
        }
        k.probe.tracks = vec![
            Track {
                kind: "Video".into(),
                codec: "h264".into(),
                default: true,
                ..Default::default()
            },
            sound("aac", None, None, 2, true),
        ];
        return Ok(k);
    }
    let (mut best, mut spoken, mut lists, mut names) = (
        Track {
            kind: "Video".into(),
            codec: "h264".into(),
            default: true,
            ..Default::default()
        },
        "aac",
        vec![],
        HashSet::new(),
    );
    let (mut sounds, mut next) = (vec![], false);
    for l in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(a) = l.strip_prefix("#EXT-X-STREAM-INF:") {
            let a = attributes(a);
            next = true;
            let (w, h) = a
                .get("RESOLUTION")
                .and_then(|r| r.split_once(['x', 'X']))
                .map_or((0, 0), |(w, h)| {
                    (w.parse().unwrap_or(0), h.parse().unwrap_or(0))
                });
            for c in a.get("CODECS").into_iter().flat_map(|c| c.split(',')) {
                match codec(c) {
                    (c, true) if h >= best.height => best.codec = c.into(),
                    (c, false) => spoken = c,
                    _ => {}
                }
            }
            if h >= best.height {
                (best.width, best.height, best.fps) = (
                    w,
                    h,
                    a.get("FRAME-RATE")
                        .and_then(|f| f.parse().ok())
                        .unwrap_or(0.0),
                )
            }
        } else if let Some(a) = l.strip_prefix("#EXT-X-MEDIA:") {
            let a = attributes(a);
            lists.extend(a.get("URI").and_then(|u| join("", u)).map(|u| (u, false)));
            let name: String = a
                .get("NAME")
                .map(|n| n.chars().take(200).collect())
                .unwrap_or_default();
            if a.get("TYPE").is_some_and(|t| t == "AUDIO") && names.insert(name.clone()) {
                sounds.push((
                    a.get("LANGUAGE").cloned(),
                    name,
                    a.get("CHANNELS")
                        .and_then(|c| c.split('/').next()?.parse().ok())
                        .unwrap_or(2),
                    a.get("DEFAULT").is_some_and(|d| d == "YES"),
                ));
            }
        } else if let Some(a) = l.strip_prefix("#EXT-X-I-FRAME-STREAM-INF:") {
            lists.extend(
                attributes(a)
                    .get("URI")
                    .and_then(|u| join("", u))
                    .map(|u| (u, false)),
            );
        } else if !l.starts_with('#') && std::mem::take(&mut next) {
            lists.extend(join("", l).map(|u| (u, true)));
        }
    }
    if lists.len() > VERSIONS || sounds.len() > VERSIONS {
        return Err("too many versions".into());
    }
    for (f, picture) in lists {
        if !k.files.insert(f.clone()) {
            continue;
        }
        // Subtitle lists may be missing; the film still plays
        let Ok(t) = text(&dir.join(&f)) else {
            if picture {
                return Err(format!("{f} is missing"));
            }
            continue;
        };
        let s = media(&t, folder(&f), &mut k.files)?;
        if picture {
            k.probe.seconds = k.probe.seconds.max(s)
        }
    }
    if k.probe.seconds <= 0.0 {
        return Err("its pieces are not in this folder".into());
    }
    k.probe.tracks.push(best);
    if sounds.is_empty() {
        k.probe.tracks.push(sound(spoken, None, None, 2, true))
    }
    k.probe.tracks.extend(
        sounds
            .into_iter()
            .map(|(l, n, c, d)| sound(spoken, l, Some(n), c, d)),
    );
    Ok(k)
}
/// A first list in which the chosen sound (its place among the sounds) is the one that starts
pub fn choose_sound(t: &str, n: usize) -> String {
    let mut names: Vec<String> = vec![];
    t.lines()
        .map(|l| {
            let Some(a) = l
                .strip_prefix("#EXT-X-MEDIA:")
                .map(attributes)
                .filter(|a| a.get("TYPE").is_some_and(|t| t == "AUDIO"))
            else {
                return l.to_string();
            };
            let name = a.get("NAME").cloned().unwrap_or_default();
            let at = names.iter().position(|x| *x == name).unwrap_or_else(|| {
                names.push(name);
                names.len() - 1
            });
            let l = l
                .replace(",DEFAULT=YES", "")
                .replace(",DEFAULT=NO", "")
                .replace(",AUTOSELECT=YES", "")
                .replace(",AUTOSELECT=NO", "");
            l + if at == n {
                ",DEFAULT=YES,AUTOSELECT=YES"
            } else {
                ",DEFAULT=NO,AUTOSELECT=YES"
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}
/// A recording that was never closed would be shown as a live broadcast without a length
pub fn closed(t: String) -> String {
    if t.contains("#EXTINF:") && !t.contains("#EXT-X-ENDLIST") {
        t.trim_end().to_string() + "\n#EXT-X-ENDLIST\n"
    } else {
        t
    }
}

// ---- DASH

/// What is looked at in such a list. Everything else is passed over, so that a long list takes
/// little memory.
const NODES: &[&str] = &[
    "MPD",
    "Period",
    "AdaptationSet",
    "Representation",
    "BaseURL",
    "Label",
    "ContentProtection",
    "AudioChannelConfiguration",
    "SegmentTemplate",
    "SegmentTimeline",
    "SegmentList",
    "SegmentURL",
    "SegmentBase",
    "Initialization",
];
const NOTES: &[&str] = &[
    "type",
    "duration",
    "mediaPresentationDuration",
    "mimeType",
    "contentType",
    "codecs",
    "bandwidth",
    "id",
    "lang",
    "value",
    "width",
    "height",
    "frameRate",
    "timescale",
    "startNumber",
    "media",
    "initialization",
    "presentationTimeOffset",
    "sourceURL",
    "range",
    "mediaRange",
    "indexRange",
];
fn known(all: &'static [&'static str], n: &[u8]) -> Option<&'static str> {
    all.iter().find(|x| x.as_bytes() == n).copied()
}
/// One line of a timeline: `r` + 1 pieces of the length `d`
#[derive(Debug, Clone, Copy)]
struct Line {
    t: Option<i64>,
    d: i64,
    r: i64,
}
#[derive(Default, Debug, Clone)]
struct El<'a> {
    name: &'static str,
    attr: Vec<(&'static str, Cow<'a, str>)>,
    kids: Vec<El<'a>>,
    lines: Vec<Line>,
    text: String,
}
impl<'a> El<'a> {
    fn all<'b>(&'b self, n: &'b str) -> impl Iterator<Item = &'b El<'a>> {
        self.kids.iter().filter(move |k| k.name == n)
    }
    fn one(&self, n: &str) -> Option<&El<'a>> {
        self.kids.iter().find(|k| k.name == n)
    }
    fn get(&self, n: &str) -> Option<&str> {
        self.attr.iter().find(|a| a.0 == n).map(|a| &*a.1)
    }
    fn num(&self, n: &str) -> Option<i64> {
        self.get(n)?.parse().ok()
    }
}
fn tree(t: &str) -> Res<El<'_>> {
    // A value without special signs is not copied, only where it is in the list
    let keep = |v: Cow<str>| match &v {
        Cow::Borrowed(b) => (b.as_ptr() as usize)
            .checked_sub(t.as_ptr() as usize)
            .and_then(|a| t.get(a..a + b.len()))
            .map_or_else(|| Cow::Owned(b.to_string()), Cow::Borrowed),
        Cow::Owned(o) => Cow::Owned(o.clone()),
    };
    let open = |s: &quick_xml::events::BytesStart, name: &'static str| {
        let mut attr: Vec<_> = s
            .attributes()
            .flatten()
            .take(64)
            .filter_map(|a| {
                Some((
                    known(NOTES, a.key.local_name().as_ref())?,
                    a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .ok()
                        .filter(|v| v.len() <= 2048)
                        .map(keep)?,
                ))
            })
            .collect();
        attr.shrink_to_fit();
        El {
            name,
            attr,
            ..Default::default()
        }
    };
    let line = |s: &quick_xml::events::BytesStart| {
        let mut l = Line {
            t: None,
            d: 0,
            r: 0,
        };
        for a in s.attributes().flatten().take(64) {
            let Some(n) = std::str::from_utf8(&a.value)
                .ok()
                .and_then(|v| v.trim().parse().ok())
            else {
                continue;
            };
            match a.key.local_name().as_ref() {
                b"t" => l.t = Some(n),
                b"d" => l.d = n,
                b"r" => l.r = n,
                _ => {}
            }
        }
        l
    };
    let (mut r, mut stack, mut count) = (Reader::from_str(t), vec![El::default()], 0);
    // How deep inside something that is passed over
    let mut over = 0usize;
    loop {
        let e = r.read_event().map_err(|e| format!("damaged list: {e}"))?;
        let (Event::Start(s) | Event::Empty(s)) = &e else {
            match e {
                Event::End(_) if over > 0 => over -= 1,
                Event::End(_) => {
                    let mut e = stack.pop().unwrap();
                    e.kids.shrink_to_fit();
                    stack.last_mut().ok_or("damaged list")?.kids.push(e)
                }
                Event::Text(t)
                    if over == 0 && matches!(stack.last().unwrap().name, "BaseURL" | "Label") =>
                {
                    stack.last_mut().unwrap().text += t.decode().unwrap_or_default().trim()
                }
                Event::GeneralRef(g) if over == 0 && g.as_ref() == b"amp" => {
                    stack.last_mut().unwrap().text.push('&')
                }
                Event::Eof => break,
                _ => {}
            }
            continue;
        };
        let (starts, name) = (matches!(e, Event::Start(_)), s.local_name());
        let top = stack.last_mut().unwrap();
        let node = known(NODES, name.as_ref()).filter(|_| over == 0);
        if over == 0 && name.as_ref() == b"S" && top.name == "SegmentTimeline" {
            top.lines.push(line(s))
        }
        if node.is_some() || name.as_ref() == b"S" {
            count += 1
        }
        if count > MOST {
            return Err("the list is too large".into());
        }
        match node {
            None => over += starts as usize,
            Some(n) if starts => {
                if stack.len() > 32 {
                    return Err("damaged list".into());
                }
                stack.push(open(s, n))
            }
            Some(n) => top.kids.push(open(s, n)),
        }
    }
    if stack.len() != 1 || over > 0 {
        return Err("damaged list".into());
    }
    stack
        .remove(0)
        .kids
        .into_iter()
        .find(|k| k.name == "MPD")
        .ok_or_else(|| "not a DASH list".into())
}
/// PT1H2M3.5S -> seconds
fn duration(s: &str) -> Option<f64> {
    let (day, time) = s
        .strip_prefix('P')?
        .split_once('T')
        .unwrap_or((&s[1..], ""));
    let (mut total, mut n) = (0.0, String::new());
    for (part, units) in [
        (day, [('D', 86400.0), ('H', 0.0), ('M', 0.0)]),
        (time, [('H', 3600.0), ('M', 60.0), ('S', 1.0)]),
    ] {
        for c in part.chars() {
            if c.is_ascii_digit() || c == '.' {
                n.push(c)
            } else {
                total +=
                    std::mem::take(&mut n).parse::<f64>().ok()? * units.iter().find(|u| u.0 == c)?.1
            }
        }
    }
    Some(total)
}
fn fill(t: &str, id: &str, bandwidth: i64, number: i64, time: i64) -> Res<String> {
    let mut out = String::new();
    for (n, part) in t.split('$').enumerate() {
        if n % 2 == 0 {
            out += part;
            continue;
        }
        let (key, wide) = part.split_once('%').map_or((part, 0), |(k, f)| {
            (
                k,
                f.trim_start_matches('0')
                    .trim_end_matches('d')
                    .parse::<usize>()
                    .unwrap_or(0)
                    .min(32),
            )
        });
        match key {
            "" => out.push('$'),
            "RepresentationID" => out += id,
            "Bandwidth" => out += &format!("{bandwidth:0wide$}"),
            "Number" => out += &format!("{number:0wide$}"),
            "Time" => out += &format!("{time:0wide$}"),
            _ => return Err(format!("unknown name part ${part}$")),
        }
    }
    Ok(out)
}
struct Piece {
    file: String,
    seconds: f64,
    range: Option<(u64, u64)>,
}
struct Cut {
    start: Option<Piece>,
    pieces: Vec<Piece>,
}

/// Where the pieces of one version are
fn cut(dir: &Path, base: &str, levels: [&El; 3], total: f64) -> Res<Cut> {
    let rep = levels[2];
    let (id, bw) = (
        rep.get("id").unwrap_or(""),
        rep.num("bandwidth").unwrap_or(0),
    );
    let here =
        |u: &str| join(base, u).ok_or_else(|| "its pieces are not in this folder".to_string());
    let found: Vec<&El> = levels
        .iter()
        .filter_map(|l| l.one("SegmentTemplate"))
        .collect();
    if !found.is_empty() {
        // A setting of the version itself goes before one of its group
        let get = |k: &str| found.iter().rev().find_map(|t| t.get(k));
        let num = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok());
        let scale = num("timescale").unwrap_or(1).max(1) as f64;
        let first = num("startNumber").unwrap_or(1);
        let name = get("media").ok_or("names of the pieces are missing")?;
        let start = get("initialization")
            .map(|i| here(&fill(i, id, bw, 0, 0)?))
            .transpose()?
            .map(|file| Piece {
                file,
                seconds: 0.0,
                range: None,
            });
        let mut pieces = vec![];
        if let Some(line) = found.iter().rev().find_map(|t| t.one("SegmentTimeline")) {
            let offset = num("presentationTimeOffset").unwrap_or(0);
            let mut t = 0;
            for (n, s) in line.lines.iter().enumerate() {
                t = s.t.unwrap_or(t);
                let d = Some(s.d).filter(|d| *d > 0).ok_or("damaged list")?;
                let r = match s.r {
                    r if r >= 0 => r,
                    _ => {
                        let end = line
                            .lines
                            .get(n + 1)
                            .and_then(|x| x.t)
                            .unwrap_or((total * scale) as i64 + offset);
                        ((end - t) as f64 / d as f64).ceil() as i64 - 1
                    }
                };
                for _ in 0..=r.max(0) {
                    fits(
                        pieces.len() + 1,
                        pieces.last().map_or(0, |p: &Piece| p.file.len()),
                    )?;
                    pieces.push(Piece {
                        file: here(&fill(name, id, bw, first + pieces.len() as i64, t)?)?,
                        seconds: d as f64 / scale,
                        range: None,
                    });
                    t = t.checked_add(d).ok_or("damaged list")?;
                }
            }
        } else {
            let d = num("duration")
                .filter(|d| *d > 0)
                .ok_or("length of the pieces is missing")?;
            let n = (total / (d as f64 / scale) - 1e-3).ceil().max(1.0) as usize;
            fits(n, base.len() + name.len() + id.len())?;
            for x in 0..n {
                pieces.push(Piece {
                    file: here(&fill(name, id, bw, first + x as i64, x as i64 * d)?)?,
                    seconds: (d as f64 / scale)
                        .min(total - x as f64 * d as f64 / scale)
                        .max(0.001),
                    range: None,
                })
            }
            // The length is rounded, so the last piece that is counted may not exist
            while pieces.len() > 1 && !dir.join(&pieces[pieces.len() - 1].file).is_file() {
                pieces.pop();
            }
        }
        return Ok(Cut { start, pieces });
    }
    let span = |s: &str| -> Option<(u64, u64)> {
        let (a, b) = s.split_once('-')?;
        let (a, b): (u64, u64) = (a.parse().ok()?, b.parse().ok()?);
        Some((a, b.checked_sub(a)? + 1))
    };
    if let Some(l) = levels.iter().rev().find_map(|l| l.one("SegmentList")) {
        let secs =
            l.num("duration").unwrap_or(0) as f64 / l.num("timescale").unwrap_or(1).max(1) as f64;
        if secs <= 0.0 {
            return Err("length of the pieces is missing".into());
        }
        let piece = |u: Option<&str>, r: Option<&str>, seconds| -> Res<Piece> {
            Ok(Piece {
                file: match u {
                    Some(u) => here(u)?,
                    None => base.trim_end_matches('/').to_string(),
                },
                seconds,
                range: r.and_then(span),
            })
        };
        let start = l
            .one("Initialization")
            .map(|i| piece(i.get("sourceURL"), i.get("range"), 0.0))
            .transpose()?;
        fits(l.all("SegmentURL").count(), base.len())?;
        return Ok(Cut {
            start,
            pieces: l
                .all("SegmentURL")
                .map(|s| piece(s.get("media"), s.get("mediaRange"), secs))
                .collect::<Res<_>>()?,
        });
    }
    // One file, with an index inside
    let file = base.trim_end_matches('/').to_string();
    let own = levels.iter().rev().find_map(|l| l.one("SegmentBase"));
    let (begin, index) = sidx(
        &dir.join(&file),
        own.and_then(|s| s.get("indexRange"))
            .and_then(span)
            .map(|r| r.0),
    )?;
    fits(index.1.len(), file.len())?;
    let mut at = index.0;
    let pieces = index
        .1
        .into_iter()
        .map(|(n, seconds)| {
            at += n;
            Piece {
                file: file.clone(),
                seconds,
                range: Some((at - n, n)),
            }
        })
        .collect();
    let init = own
        .and_then(|s| s.one("Initialization"))
        .and_then(|i| i.get("range"))
        .and_then(span)
        .unwrap_or((0, begin));
    Ok(Cut {
        start: Some(Piece {
            file,
            seconds: 0.0,
            range: Some(init),
        }),
        pieces,
    })
}
type Index = (u64, Vec<(u64, f64)>);
/// Reads the index of an MP4 file: where it begins, where the first piece begins, and size and
/// length of each piece
fn sidx(p: &Path, at: Option<u64>) -> Res<(u64, Index)> {
    let mut f = fs::File::open(p).map_err(|_| {
        format!(
            "{} is missing",
            p.file_name().unwrap_or_default().to_string_lossy()
        )
    })?;
    let mut at = at.unwrap_or(0);
    let be = |b: &[u8]| b.iter().fold(0u64, |a, x| a << 8 | *x as u64);
    for _ in 0..64 {
        let mut h = [0u8; 16];
        f.seek(SeekFrom::Start(at))
            .and_then(|_| f.read_exact(&mut h))
            .map_err(|_| "the file has no index")?;
        let (mut n, mut head) = (be(&h[..4]), 8);
        if n == 1 {
            (n, head) = (be(&h[8..]), 16)
        }
        if n < head {
            return Err("the file has no index".into());
        }
        if &h[4..8] != b"sidx" {
            at = at.checked_add(n).ok_or("damaged file")?;
            continue;
        }
        if n > 8 << 20 {
            return Err("damaged file".into());
        }
        let mut b = vec![0u8; (n - head) as usize];
        f.seek(SeekFrom::Start(at + head))
            .and_then(|_| f.read_exact(&mut b))
            .map_err(|_| "damaged file")?;
        let wide = if *b.first().ok_or("damaged file")? == 0 {
            4
        } else {
            8
        };
        let get = |i: usize, n: usize| b.get(i..i + n).map(be).ok_or("damaged file");
        let scale = get(8, 4)?.max(1) as f64;
        let first = at + n + get(12 + wide, wide)?;
        let count = get(12 + 2 * wide + 2, 2)? as usize;
        let mut v = vec![];
        for i in 0..count {
            let o = 16 + 2 * wide + i * 12;
            let size = get(o, 4)?;
            if size >> 31 == 1 {
                return Err("an index inside an index is not supported yet".into());
            }
            v.push((size, get(o + 4, 4)? as f64 / scale));
        }
        return Ok((at, (first, v)));
    }
    Err("the file has no index".into())
}
fn list(c: &Cut) -> String {
    let longest = c
        .pieces
        .iter()
        .map(|p| p.seconds)
        .fold(1.0, f64::max)
        .ceil();
    let mut o = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{longest}\n\
        #EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n"
    );
    if let Some(s) = &c.start {
        o += &format!(
            "#EXT-X-MAP:URI=\"{}\"{}\n",
            address(&s.file),
            s.range
                .map_or(String::new(), |(a, n)| format!(",BYTERANGE=\"{n}@{a}\""))
        )
    }
    for p in &c.pieces {
        o += &format!("#EXTINF:{:.6},\n", p.seconds);
        if let Some((a, n)) = p.range {
            o += &format!("#EXT-X-BYTERANGE:{n}@{a}\n")
        }
        o += &address(&p.file);
        o.push('\n');
    }
    o + "#EXT-X-ENDLIST\n"
}
fn dash(p: &Path) -> Res<Pack> {
    let t = text(p)?;
    let m = tree(&t)?;
    let dir = p.parent().ok_or("no folder")?;
    if m.get("type") == Some("dynamic") {
        return Err("a live broadcast, not a film".into());
    }
    let periods: Vec<&El> = m.all("Period").collect();
    let [period] = periods[..] else {
        return Err("a DASH film in several parts is not supported yet".into());
    };
    let total = period
        .get("duration")
        .or(m.get("mediaPresentationDuration"))
        .and_then(duration)
        .unwrap_or(0.0);
    let mut k = Pack {
        main: "_main.m3u8".into(),
        ..Default::default()
    };
    k.files
        .extend(p.file_name().and_then(|n| n.to_str()).map(String::from));
    k.probe.container = "dash".into();
    let base = |b: &str, e: &El| -> Res<String> {
        e.one("BaseURL").map_or(Ok(b.to_string()), |u| {
            if matches!(u.text.as_str(), "" | "." | "./") {
                Ok(b.into())
            } else {
                join(folder(b), &u.text)
                    .map(|j| if u.text.ends_with('/') { j + "/" } else { j })
                    .ok_or_else(|| "its pieces are not in this folder".into())
            }
        })
    };
    let top = base(&base("", &m)?, period)?;
    struct Version {
        list: String,
        bw: i64,
        codecs: String,
        w: i64,
        h: i64,
        fps: f64,
    }
    struct Sound {
        list: String,
        bw: i64,
        codecs: String,
        lang: Option<String>,
        name: String,
        channels: u32,
    }
    let (mut count, mut names) = (0, 0);
    let (mut views, mut sounds, mut seconds): (Vec<Version>, Vec<Sound>, f64) =
        (vec![], vec![], 0.0);
    for set in period.all("AdaptationSet") {
        let set_base = base(&top, set)?;
        let mut heard: Option<Sound> = None;
        for rep in set.all("Representation") {
            let get = |n: &str| rep.get(n).or(set.get(n));
            let mime = get("mimeType").or(get("contentType")).unwrap_or("");
            let (picture, voice) = (mime.starts_with("video"), mime.starts_with("audio"));
            // Subtitles are found as files beside the list
            if !picture && !voice {
                continue;
            }
            if mime.ends_with("webm") {
                return Err("DASH with WebM pieces is not supported yet, only MP4 pieces".into());
            }
            if set
                .one("ContentProtection")
                .or(rep.one("ContentProtection"))
                .is_some()
            {
                return Err("it is copy-protected".into());
            }
            let c = cut(dir, &base(&set_base, rep)?, [period, set, rep], total)?;
            count += c.pieces.len();
            // As it is written below, which is what stays in memory
            let written = list(&c);
            names += written.len();
            if count > MOST || names > NAMES {
                return Err("too many pieces".into());
            }
            if k.lists.len() >= VERSIONS {
                return Err("too many versions".into());
            }
            let first = c.pieces.first().ok_or("it has no pieces")?;
            if !dir.join(&first.file).is_file() {
                return Err(format!("{} is missing", first.file));
            }
            seconds = seconds.max(c.pieces.iter().map(|p| p.seconds).sum());
            k.files
                .extend(c.start.iter().chain(&c.pieces).map(|p| p.file.clone()));
            let name = format!("_{}.m3u8", k.lists.len());
            k.lists.insert(name.clone(), written);
            let (bw, codecs) = (
                rep.num("bandwidth").unwrap_or(1_000_000),
                get("codecs")
                    .unwrap_or(if picture { "avc1.640028" } else { "mp4a.40.2" })
                    .replace(['"', '\n', '\r'], ""),
            );
            if picture {
                let fps = get("frameRate")
                    .and_then(|f| match f.split_once('/') {
                        Some((a, b)) => Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?),
                        None => f.parse().ok(),
                    })
                    .filter(|f| f.is_finite())
                    .unwrap_or(0.0);
                let size = |n: &str| get(n).and_then(|v| v.parse().ok()).unwrap_or(0);
                views.push(Version {
                    list: name,
                    bw,
                    codecs,
                    w: size("width"),
                    h: size("height"),
                    fps,
                });
            } else if heard.as_ref().map_or(true, |h| h.bw < bw) {
                let channels = rep
                    .one("AudioChannelConfiguration")
                    .or(set.one("AudioChannelConfiguration"))
                    .and_then(|c| c.get("value")?.parse().ok())
                    .filter(|c| *c <= 16)
                    .unwrap_or(2);
                heard = Some(Sound {
                    list: name,
                    bw,
                    codecs,
                    lang: set
                        .get("lang")
                        .filter(|l| *l != "und")
                        .map(|l| l.replace('"', "")),
                    name: set
                        .one("Label")
                        .map(|l| l.text.replace(['"', '\n'], ""))
                        .unwrap_or_default(),
                    channels,
                });
            }
        }
        sounds.extend(heard);
    }
    if views.is_empty() {
        return Err("it has no picture".into());
    }
    let mut names = HashSet::new();
    for (n, s) in sounds.iter_mut().enumerate() {
        if s.name.is_empty() {
            s.name = s.lang.clone().unwrap_or_else(|| format!("Audio {}", n + 1))
        }
        if !names.insert(s.name.clone()) {
            s.name = format!("{} {}", s.name, n + 1);
            names.insert(s.name.clone());
        }
    }
    let mut o = String::from("#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n");
    let mut groups: Vec<(&str, i64)> = vec![];
    for (n, s) in sounds.iter().enumerate() {
        let g = codec(&s.codecs).0;
        match groups.iter_mut().find(|x| x.0 == g) {
            Some(x) => x.1 = x.1.max(s.bw),
            None => groups.push((g, s.bw)),
        }
        let language = s
            .lang
            .as_ref()
            .map_or(String::new(), |l| format!(",LANGUAGE=\"{l}\""));
        o += &format!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"{g}\",NAME=\"{}\"{},CHANNELS=\"{}\",\
            DEFAULT={},AUTOSELECT=YES,URI=\"{}\"\n",
            s.name,
            language,
            s.channels,
            if n == 0 { "YES" } else { "NO" },
            s.list
        );
    }
    views.sort_by_key(|v| v.bw);
    for g in groups
        .iter()
        .map(Some)
        .chain(groups.is_empty().then_some(None))
    {
        for v in &views {
            let spoken = g
                .and_then(|g| sounds.iter().find(|s| codec(&s.codecs).0 == g.0))
                .map_or(String::new(), |s| format!(",{}", s.codecs));
            o += &format!(
                "#EXT-X-STREAM-INF:BANDWIDTH={},CODECS=\"{}{spoken}\"",
                v.bw + g.map_or(0, |g| g.1),
                v.codecs
            );
            if v.h > 0 {
                o += &format!(",RESOLUTION={}x{}", v.w, v.h)
            }
            if v.fps > 0.0 {
                o += &format!(",FRAME-RATE={:.3}", v.fps)
            }
            if let Some(g) = g {
                o += &format!(",AUDIO=\"{}\"", g.0)
            }
            o += &format!("\n{}\n", v.list);
        }
    }
    k.lists.insert(k.main.clone(), o);
    k.probe.seconds = if total > 0.0 { total } else { seconds };
    let b = views.iter().max_by_key(|v| (v.h, v.bw)).unwrap();
    k.probe.tracks.push(Track {
        kind: "Video".into(),
        codec: codec(&b.codecs).0.into(),
        width: b.w.max(0) as u32,
        height: b.h.max(0) as u32,
        fps: b.fps,
        default: true,
        ..Default::default()
    });
    k.probe
        .tracks
        .extend(sounds.iter().enumerate().map(|(n, s)| {
            sound(
                codec(&s.codecs).0,
                s.lang.clone(),
                Some(s.name.clone()),
                s.channels,
                n == 0,
            )
        }));
    Ok(k)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_stay_in_the_folder() {
        assert_eq!(
            join("720p/", "a%20b.ts?x=1").as_deref(),
            Some("720p/a b.ts")
        );
        assert_eq!(join("720p/", "../x.ts").as_deref(), Some("x.ts"));
        for bad in ["../x", "/etc/passwd", "http://x/y", "%2e%2e/x", "a%5cb", ""] {
            assert_eq!(join("", bad), None, "{bad}")
        }
        assert_eq!(address("a b/ü#.ts"), "a%20b/%C3%BC%23.ts");
    }
    #[test]
    fn small_parts() {
        assert_eq!(duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(duration("P1DT1M"), Some(86460.0));
        assert_eq!(duration("nonsense"), None);
        assert_eq!(
            fill(
                "$RepresentationID$/s$$-$Number%05d$-$Time$.m4s",
                "v1",
                9,
                7,
                90
            )
            .unwrap(),
            "v1/s$-00007-90.m4s"
        );
        let a = attributes("BANDWIDTH=5,CODECS=\"avc1.4d,mp4a.40.2\",RESOLUTION=1x2");
        assert_eq!(
            (a["CODECS"].as_str(), a["RESOLUTION"].as_str()),
            ("avc1.4d,mp4a.40.2", "1x2")
        );
        assert!(
            plain_name("master")
                && plain_name("1080p")
                && !plain_name("Up")
                && !plain_name("Sintel")
        );
        assert!(closed("#EXTINF:1,\na.ts".into()).ends_with("ENDLIST\n"));
    }
    #[test]
    fn sound_choice() {
        let t = "#EXTM3U\n\
            #EXT-X-MEDIA:TYPE=AUDIO,NAME=\"a\",DEFAULT=YES,AUTOSELECT=YES,URI=\"a\"\n\
            #EXT-X-MEDIA:TYPE=AUDIO,NAME=\"b\",DEFAULT=NO,URI=\"b\"";
        let c = choose_sound(t, 1);
        assert!(
            c.contains("URI=\"a\",DEFAULT=NO") && c.contains("URI=\"b\",DEFAULT=YES"),
            "{c}"
        );
    }
    #[test]
    fn damaged_lists_are_refused() {
        let d = std::env::temp_dir().join(format!("pack-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let endless = "<MPD><Period><AdaptationSet mimeType='video/mp4'><Representation \
            id='1'><SegmentTemplate media='$Number$' timescale='1'><SegmentTimeline><S d='1' \
            r='999999999'/></SegmentTimeline></SegmentTemplate></Representation></AdaptationSet>\
            </Period></MPD>";
        for (n, t) in [
            ("a.m3u8", "hello"),
            ("b.m3u8", "#EXTM3U\n"),
            ("c.m3u8", "#EXTM3U\n#EXTINF:4,\nhttp://x/a.ts\n"),
            ("d.mpd", "<MPD"),
            ("e.mpd", "<MPD/>"),
            ("f.mpd", endless),
        ] {
            fs::write(d.join(n), t).unwrap();
            assert!(read(&d.join(n)).is_err(), "{n}");
        }
        fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn only_what_is_needed_is_kept() {
        let t = "<?xml version='1.0'?><!-- x --><MPD xmlns:a='b' type='static' \
            a:other='1'><Info><Period>no</Period><b/></Info>\
            <Period><BaseURL>a&amp;b/</BaseURL><EventStream><S \
            d='9'/></EventStream><SegmentTemplate media='x&quot;$Number$'><SegmentTimeline><S \
            t='5' d='2' r='3'/><S \
            d='4'></S></SegmentTimeline></SegmentTemplate></Period></MPD>";
        let m = tree(t).unwrap();
        let (p, s) = (
            m.one("Period").unwrap(),
            m.one("Period").unwrap().one("SegmentTemplate").unwrap(),
        );
        assert_eq!(
            (
                m.attr.len(),
                m.kids.len(),
                m.get("type"),
                p.kids.len(),
                p.one("BaseURL").unwrap().text.as_str(),
                s.get("media")
            ),
            (1, 1, Some("static"), 2, "a&b/", Some("x\"$Number$"))
        );
        assert_eq!(
            s.kids[0]
                .lines
                .iter()
                .map(|l| (l.t, l.d, l.r))
                .collect::<Vec<_>>(),
            [(Some(5), 2, 3), (None, 4, 0)]
        );
        assert!(matches!(m.attr[0].1, Cow::Borrowed(_)));
        for bad in [
            "<MPD><Info>",
            "<MPD><Info></MPD>",
            "<MPD></MPD></MPD>",
            "<Info/>",
        ] {
            assert!(tree(bad).is_err(), "{bad}")
        }
        assert!(
            tree(&format!("<MPD>{}</MPD>", "<BaseURL/>".repeat(MOST + 1))).is_err()
                && tree(&format!("<MPD>{}</MPD>", "<x/>".repeat(MOST + 1))).is_ok()
        );
    }
    #[test]
    fn a_small_list_cannot_stand_for_endless_pieces() {
        let d = std::env::temp_dir().join(format!("endless-{}", crate::util::random_hex(8)));
        fs::create_dir_all(&d).unwrap();
        for r in 0..5 {
            fs::write(d.join(format!("{r}-1.m4s")), b"x").unwrap()
        }
        let of = |reps: usize| {
            let reps: String = (0..reps)
                .map(|r| format!("<Representation id=\"{r}\" bandwidth=\"1\"/>"))
                .collect();
            let list = format!(
                "<MPD mediaPresentationDuration=\"PT60000S\"><Period><AdaptationSet \
                mimeType=\"video/mp4\"><SegmentTemplate \
                media=\"$RepresentationID$-$Number$.m4s\"><SegmentTimeline><S t=\"0\" d=\"1\" \
                r=\"59999\"/></SegmentTimeline></SegmentTemplate>{reps}\
                </AdaptationSet></Period></MPD>"
            );
            fs::write(d.join("a.mpd"), list).unwrap();
            read(&d.join("a.mpd")).map(|k| k.files.len())
        };
        assert_eq!((of(3), of(4)), (Ok(180_001), Err("too many pieces".into())));
        fs::remove_dir_all(d).unwrap();
    }
}
