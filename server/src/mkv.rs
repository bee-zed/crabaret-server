//! Walks through the blocks of an MKV or WebM file. Only block headers are read; the pictures and
//! sound are stepped over.
use crate::{
    platform::FileExt,
    probe::{be, ebml, vint},
};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::path::Path;

const CLUSTER: u32 = 0x1F43_B675;
/// Read at once when jumping by the index, and when going through the whole film. Measured on an
/// old phone (Galaxy A20e, 2.4 GB): small steps took 39 s and reading without looking ahead 60 s,
/// but large steps 18 s, which is as fast as its storage goes.
const JUMPS: usize = 4096;
const STEPS: usize = 1 << 20;
/// More places in an index than any film has
const CUES: usize = 200_000;

/// How the data of a track was made smaller
#[derive(Clone, Debug, PartialEq)]
pub enum Packing {
    None,
    Zlib,
    Prefix(Vec<u8>),
    Unknown,
}
#[derive(Clone, Debug)]
pub struct Entry {
    pub number: u64,
    pub codec: String,
    pub packing: Packing,
}
/// Times are in ticks (100 ns). `length` is missing when the file does not state it.
pub struct Block {
    pub track: u64,
    pub at: i64,
    pub length: Option<i64>,
    pub data: Vec<u8>,
}

pub struct Mkv {
    f: File,
    len: u64,
    window: Vec<u8>,
    step: usize,
    from: u64,
    /// Where positions in the file's own index are counted from
    base: u64,
    first: u64,
    scale: u64,
    pub entries: Vec<Entry>,
    cues: Vec<u8>,
}
struct Found {
    track: u64,
    at: i64,
}

impl Mkv {
    pub fn open(p: &Path) -> Option<Mkv> {
        let f = File::open(p).ok()?;
        let len = f.metadata().ok()?.len();
        let mut m = Mkv {
            f,
            len,
            window: vec![],
            step: JUMPS,
            from: 0,
            base: 0,
            first: 0,
            scale: 1_000_000,
            entries: vec![],
            cues: vec![],
        };
        let (id, size, at) = m.head(0)?;
        if id != 0x1A45_DFA3 {
            return None;
        }
        let (id, _, at) = m.head(at.checked_add(size?)?)?;
        if id != 0x1853_8067 {
            return None;
        }
        m.base = at;
        let (mut pos, mut index) = (at, None);
        for _ in 0..100_000 {
            let Some((id, size, at)) = m.head(pos) else {
                break;
            };
            if id == CLUSTER {
                m.first = pos;
                break;
            }
            let size = size?;
            match id {
                0x1549_A966 => {
                    m.scale = ebml(&m.body(at, size)?)
                        .iter()
                        .find(|x| x.0 == 0x2AD7B1)
                        .map_or(1_000_000, |x| be(x.1))
                        .max(1)
                }
                0x1654_AE6B => {
                    m.entries = ebml(&m.body(at, size)?)
                        .into_iter()
                        .filter(|x| x.0 == 0xAE)
                        .filter_map(|x| entry(x.1))
                        .take(200)
                        .collect()
                }
                0x1C53_BB6B => m.cues = m.body(at, size)?,
                0x114D_9B74 => {
                    for (_, s) in ebml(&m.body(at, size)?)
                        .into_iter()
                        .filter(|x| x.0 == 0x4DBB)
                    {
                        let e = ebml(s);
                        let get = |id| e.iter().find(|x| x.0 == id).map(|x| be(x.1));
                        if get(0x53AB) == Some(0x1C53_BB6B) {
                            index = get(0x53AC)
                        }
                    }
                }
                _ => {}
            }
            pos = at.checked_add(size)?;
        }
        if m.cues.is_empty() {
            if let Some((0x1C53_BB6B, Some(size), at)) = index
                .and_then(|i| m.base.checked_add(i))
                .and_then(|p| m.head(p))
            {
                m.cues = m.body(at, size).unwrap_or_default()
            }
        }
        (!m.entries.is_empty()).then_some(m)
    }
    fn fill(&mut self, pos: u64, n: usize) -> Option<&[u8]> {
        if pos < self.from || pos + n as u64 > self.from + self.window.len() as u64 {
            self.window.resize(self.step.max(n), 0);
            let mut got = 0;
            while got < self.window.len() {
                match self.f.read_at(&mut self.window[got..], pos + got as u64) {
                    Ok(0) => break,
                    Ok(k) => got += k,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        got = 0;
                        break;
                    }
                }
            }
            self.window.truncate(got);
            self.from = pos;
        }
        let a = (pos - self.from) as usize;
        self.window.get(a..a + n)
    }
    fn body(&mut self, at: u64, size: u64) -> Option<Vec<u8>> {
        if size > 32 << 20 || at.checked_add(size)? > self.len {
            return None;
        }
        let mut b = vec![0; size as usize];
        self.f.read_exact_at(&mut b, at).ok()?;
        Some(b)
    }
    /// id, body length (None = not stated), where the body starts
    fn head(&mut self, pos: u64) -> Option<(u32, Option<u64>, u64)> {
        if pos >= self.len {
            return None;
        }
        let b = self.fill(pos, 12.min(self.len - pos) as usize)?;
        let n = b[0].leading_zeros() as usize + 1;
        if n > 4 {
            return None;
        }
        let id = be(b.get(..n)?) as u32;
        let (v, m) = vint(b.get(n..)?)?;
        Some((id, v, pos + (n + m) as u64))
    }
    /// Reads a block's header, and its data when `want` says so.
    fn block(
        &mut self,
        id: u32,
        at: u64,
        size: u64,
        cluster: i64,
        want: &dyn Fn(u64) -> bool,
        out: &mut dyn FnMut(Block),
    ) -> Option<Found> {
        let (mut at, mut size, mut length, group) = (at, size, None, id == 0xA0);
        let end = at.checked_add(size)?;
        if group {
            let (mut p, mut inner) = (at, None);
            while p < end {
                let (id, n, b) = self.head(p)?;
                let n = n?;
                match id {
                    0xA1 => inner = Some((b, n)),
                    0x9B if n <= 8 => length = Some(be(self.fill(b, n as usize)?)),
                    _ => {}
                }
                p = b.checked_add(n)?;
            }
            (at, size) = inner?;
        }
        let head = self.fill(at, 12.min(size) as usize)?;
        let (track, n) = vint(head)?;
        let track = track?;
        let time =
            cluster.saturating_add(i16::from_be_bytes(head.get(n..n + 2)?.try_into().ok()?) as i64);
        let ticks = |t: i64, s: u64| (t as i128 * s as i128 / 100) as i64;
        let found = Found {
            track,
            at: ticks(time, self.scale),
        };
        let skip = n as u64 + 3;
        if want(track) && size >= skip && size < 4 << 20 {
            let data = self.body(at + skip, size - skip)?;
            out(Block {
                track,
                at: found.at,
                length: length.map(|l| ticks(l.min(i64::MAX as u64) as i64, self.scale)),
                data,
            });
        }
        Some(found)
    }
    /// Every block of the wanted tracks, in the order of the file. False when the file ends too
    /// early.
    pub fn walk(&mut self, want: &dyn Fn(u64) -> bool, out: &mut dyn FnMut(Block)) -> bool {
        let (mut pos, mut time) = (self.first, 0i64);
        if pos == 0 {
            return true;
        }
        self.step = STEPS;
        while pos < self.len {
            let Some((id, size, at)) = self.head(pos) else {
                return false;
            };
            // Clusters are entered, not stepped over, so it does not matter whether their length is
            // stated
            if id == CLUSTER {
                pos = at;
                continue;
            }
            let Some(size) = size else { return false };
            match id {
                0xE7 if size <= 8 => {
                    time = self.fill(at, size as usize).map_or(0, |b| be(b) as i64)
                }
                0xA0 | 0xA3 => {
                    self.block(id, at, size, time, want, out);
                }
                _ => {}
            }
            let Some(p) = at.checked_add(size) else {
                return false;
            };
            pos = p;
        }
        true
    }
    /// The same through the file's own index, which reads far less. False when the index does not
    /// cover every wanted track.
    pub fn indexed(&mut self, wanted: &[u64], out: &mut dyn FnMut(Block)) -> bool {
        let mut points = vec![];
        for (_, c) in ebml(&self.cues).into_iter().filter(|x| x.0 == 0xBB) {
            for (_, t) in ebml(c).into_iter().filter(|x| x.0 == 0xB7) {
                let e = ebml(t);
                let get = |id| e.iter().find(|x| x.0 == id).map(|x| be(x.1));
                let Some(track) = get(0xF7).filter(|t| wanted.contains(t)) else {
                    continue;
                };
                let (Some(cluster), Some(inside)) = (get(0xF1), get(0xF0)) else {
                    return false;
                };
                points.push((track, cluster, inside));
            }
        }
        if !wanted.iter().all(|w| points.iter().any(|p| p.0 == *w)) {
            return false;
        }
        points.sort_by_key(|p| (p.1, p.2));
        let (mut clusters, mut seen, mut steps) = (HashMap::new(), HashSet::new(), 0);
        for (track, cluster, inside) in points {
            let Some((start, end, time)) = clusters.get(&cluster).copied().or_else(|| {
                let c = self.cluster(cluster)?;
                clusters.insert(cluster, c);
                Some(c)
            }) else {
                return false;
            };
            let (Some(mut pos), mut until) = (u64::checked_add(start, inside), None) else {
                return false;
            };
            // Some programs list only one of several lines that start together, so the blocks right
            // after it are looked at too
            while pos < end {
                // An index that leads to the same places over and over would never end
                steps += 1;
                if steps > 5_000_000 {
                    return false;
                }
                let Some((id, Some(size), at)) = self.head(pos) else {
                    break;
                };
                if id == CLUSTER {
                    break;
                }
                if matches!(id, 0xA0 | 0xA3) {
                    let new = seen.insert(pos);
                    let Some(b) =
                        self.block(id, at, size, time, &|t| new && wanted.contains(&t), out)
                    else {
                        return false;
                    };
                    match until {
                        None if b.track != track => return false,
                        None => until = Some(b.at + 1_000_000),
                        // Pictures are not stored in the order they are shown, so only the other
                        // tracks tell the time
                        Some(u)
                            if b.at > u
                                && self
                                    .entries
                                    .iter()
                                    .any(|e| e.number == b.track && !e.codec.starts_with("V_")) =>
                        {
                            break
                        }
                        _ => {}
                    }
                } else if until.is_none() {
                    return false;
                }
                let Some(p) = at.checked_add(size) else {
                    return false;
                };
                pos = p;
            }
            if until.is_none() {
                return false;
            }
        }
        true
    }
    /// The times, in ticks, at which the file's index says this track can be started. None when
    /// there is no index, or one that does not read to its end.
    pub fn cue_times(&self, track: u64) -> Option<Vec<i64>> {
        let points = ebml(&self.cues);
        let whole = points.last()?.1.as_ptr_range().end == self.cues.as_ptr_range().end;
        if !whole || points.len() > CUES {
            return None;
        }
        let mut times = vec![];
        for (_, point) in points.into_iter().filter(|x| x.0 == 0xBB) {
            let point = ebml(point);
            let of_track = point
                .iter()
                .filter(|x| x.0 == 0xB7)
                .any(|x| ebml(x.1).iter().any(|y| y.0 == 0xF7 && be(y.1) == track));
            if of_track {
                let time = point.iter().find(|x| x.0 == 0xB3).map(|x| be(x.1))?;
                let ticks = i128::from(time) * i128::from(self.scale) / 100;
                times.push(i64::try_from(ticks).ok()?);
            }
        }
        Some(times)
    }
    /// The earliest moment of any picture or sound, in ticks, judging by the first blocks of the
    /// file. A track that starts later than those does not matter.
    pub fn first_time(&mut self) -> Option<i64> {
        let (mut pos, mut time, mut first) = (self.first, 0i64, None::<i64>);
        if pos == 0 {
            return None;
        }
        let heard_or_seen: HashSet<u64> = self
            .entries
            .iter()
            .filter(|e| e.codec.starts_with("V_") || e.codec.starts_with("A_"))
            .map(|e| e.number)
            .collect();
        for _ in 0..1000 {
            let Some((id, size, at)) = self.head(pos) else {
                break;
            };
            if id == CLUSTER {
                pos = at;
                continue;
            }
            let Some(size) = size else { break };
            match id {
                0xE7 if size <= 8 => {
                    time = self.fill(at, size as usize).map_or(0, |b| be(b) as i64)
                }
                0xA0 | 0xA3 => {
                    let found = self.block(id, at, size, time, &|_| false, &mut |_| {});
                    // A block's own time is what FFmpeg starts from, whatever delay the track has
                    if let Some(f) = found.filter(|f| heard_or_seen.contains(&f.track)) {
                        first = Some(first.map_or(f.at, |first| first.min(f.at)));
                    }
                }
                _ => {}
            }
            let Some(next) = at.checked_add(size) else {
                break;
            };
            pos = next;
        }
        first
    }
    /// where the body starts, where it ends, the time it starts from
    fn cluster(&mut self, at: u64) -> Option<(u64, u64, i64)> {
        let (id, size, start) = self.head(self.base.checked_add(at)?)?;
        if id != CLUSTER {
            return None;
        }
        let end = size
            .and_then(|s| start.checked_add(s))
            .unwrap_or(self.len)
            .min(self.len);
        let mut p = start;
        while p < end {
            let (id, n, b) = self.head(p)?;
            let n = n?;
            if id == 0xE7 && n <= 8 {
                return Some((start, end, be(self.fill(b, n as usize)?) as i64));
            }
            p = b.checked_add(n)?;
        }
        None
    }
}
fn entry(b: &[u8]) -> Option<Entry> {
    let e = ebml(b);
    let get = |id| e.iter().find(|x| x.0 == id).map(|x| x.1);
    let packing = match get(0x6D80).map(ebml) {
        None => Packing::None,
        Some(all) if all.len() == 1 => {
            let one = ebml(all[0].1);
            let kind = one.iter().find(|x| x.0 == 0x5033).map_or(0, |x| be(x.1));
            let how = one
                .iter()
                .find(|x| x.0 == 0x5034)
                .map(|x| ebml(x.1))
                .unwrap_or_default();
            let set = |id| how.iter().find(|x| x.0 == id).map(|x| x.1);
            match (kind, set(0x4254).map_or(0, be)) {
                (0, 0) => Packing::Zlib,
                (0, 3) => Packing::Prefix(set(0x4255).filter(|p| p.len() <= 1024)?.to_vec()),
                _ => Packing::Unknown,
            }
        }
        _ => Packing::Unknown,
    };
    Some(Entry {
        number: be(get(0xD7)?),
        codec: String::from_utf8_lossy(get(0x86)?)
            .trim_matches('\0')
            .into(),
        packing,
    })
}
