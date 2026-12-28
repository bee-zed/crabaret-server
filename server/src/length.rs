//! How long an AVI, TS or M2TS film is: all that is read from such a file, because players do not
//! say it and without it nothing counts as watched. A length that is too short marks a film as
//! watched that was not, so wherever there is doubt there is none.
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// The headers of an AVI file lie at its start
pub(crate) const HEAD: u64 = 1 << 20;
/// Read at this many places of a TS file, spread evenly: no more than 4 MB in all
const LOOKS: u64 = 8;
const WINDOW: u64 = 1 << 19;

pub(crate) fn read_at(f: &mut File, at: u64, most: u64) -> Option<Vec<u8>> {
    let mut b = vec![];
    f.seek(SeekFrom::Start(at)).ok()?;
    f.take(most).read_to_end(&mut b).ok()?;
    Some(b)
}
fn le(b: &[u8], at: usize) -> Option<u64> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as u64)
}
/// Nothing under a second or over half a day, and no film has more than 40 MB a second
fn believable(seconds: f64, size: u64) -> Option<f64> {
    (seconds.is_finite() && (1.0..=43_200.0).contains(&seconds) && size as f64 / seconds <= 40e6)
        .then_some(seconds)
}

/// The parts of a list in a RIFF file: name and body. One that does not fit ends them.
pub(crate) fn chunks(mut b: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = usize::try_from(le(b, 4)?).ok()?;
        let body = b.get(8..size.checked_add(8)?)?;
        let name = &b[..4];
        b = b.get(8 + size + size % 2..).unwrap_or(&[]);
        Some((name, body))
    })
}
pub(crate) fn list<'a>(c: (&[u8], &'a [u8]), kind: &[u8]) -> Option<&'a [u8]> {
    (c.0 == b"LIST" && c.1.get(..4)? == kind).then(|| &c.1[4..])
}
pub fn avi(f: &mut File) -> Option<f64> {
    let size = f.metadata().ok()?.len();
    let b = read_at(f, 0, HEAD)?;
    if b.get(..4)? != b"RIFF" || b.get(8..12)? != b"AVI " {
        return None;
    }
    let header = chunks(b.get(12..)?).find_map(|c| list(c, b"hdrl"))?;
    // Time for one picture, and the pictures counted: in the main header, the video's own, and the
    // one for large files
    let (mut usual, mut main, mut each, mut count, mut all) = (0.0, 0, 0.0, 0, None);
    for c in chunks(header) {
        if c.0 == b"avih" {
            (usual, main) = (le(c.1, 0)? as f64 / 1e6, le(c.1, 16)?)
        }
        for x in list(c, b"strl")
            .into_iter()
            .flat_map(chunks)
            .filter(|x| x.0 == b"strh" && x.1.get(..4) == Some(b"vids"))
        {
            let (scale, rate) = (le(x.1, 20)?, le(x.1, 24)?);
            if scale > 0 && rate > 0 {
                each = scale as f64 / rate as f64;
                count = le(x.1, 32)?
            }
        }
        for x in list(c, b"odml")
            .into_iter()
            .flat_map(chunks)
            .filter(|x| x.0 == b"dmlh")
        {
            all = le(x.1, 0)
        }
    }
    // A large file is made of several parts, and the counts above may be those of the first alone.
    // The one for large files counts more.
    if size > le(&b, 4)? + 8 + HEAD && all.is_none_or(|a| a <= main) {
        return None;
    }
    if each == 0.0 {
        return None;
    }
    believable(
        (usual * main as f64).max(count.max(all.unwrap_or(0)) as f64 * each),
        size,
    )
}

/// The clock that a packet of a transport stream may carry, in 90000ths of a second, and whose it
/// is
fn clock(p: &[u8]) -> Option<(u16, u64)> {
    let p = p.get(..12)?;
    if p[0] != 0x47 || p[1] & 0x80 != 0 || p[3] & 0x20 == 0 || p[4] < 7 || p[5] & 0x10 == 0 {
        return None;
    }
    let t = p[6..11].iter().fold(0u64, |a, x| a << 8 | *x as u64);
    Some((u16::from_be_bytes([p[1] & 0x1f, p[2]]), t >> 7))
}
/// How a part of a file is divided into packets, and where the first one begins. Packets are 188
/// bytes long, on Blu-ray and camcorders 192, and a part may begin inside one.
pub(crate) fn framing(b: &[u8]) -> Option<(usize, usize)> {
    [188, 192].into_iter().find_map(|step| {
        Some((
            step,
            (0..step).find(|s| (0..5).all(|k| b.get(s + k * step) == Some(&0x47)))?,
        ))
    })
}
/// Where the clocks are in a part of the file
fn clocks(b: &[u8], at: u64) -> impl Iterator<Item = (u64, u16, u64)> + '_ {
    framing(b).into_iter().flat_map(move |(step, start)| {
        (start..b.len())
            .step_by(step)
            .filter_map(move |n| clock(&b[n..]).map(|(id, t)| (at + n as u64, id, t)))
    })
}
pub fn ts(f: &mut File) -> Option<f64> {
    let size = f.metadata().ok()?.len();
    let first = clocks(&read_at(f, 0, WINDOW)?, 0).next()?;
    let end = size.saturating_sub(WINDOW);
    let last = clocks(&read_at(f, end, WINDOW)?, end)
        .filter(|c| c.1 == first.1)
        .last()?;
    let mut seen = vec![first];
    for n in 1..LOOKS - 1 {
        let at = size / (LOOKS - 1) * n;
        seen.push(clocks(&read_at(f, at, WINDOW)?, at).find(|c| c.1 == first.1)?);
    }
    seen.push(last);
    seen.dedup_by_key(|c| c.0);
    // From look to look the clock goes on, with bytes a second near those of the whole film. Where
    // not, it has jumped, as in recordings joined together.
    let (mut seconds, mut least, mut most) = (0.0, f64::MAX, 0.0f64);
    for w in seen.windows(2) {
        // The clock has 33 bits and starts again at 0
        let (s, bytes) = (
            (w[1].2.wrapping_sub(w[0].2) & ((1 << 33) - 1)) as f64 / 90_000.0,
            w[1].0.checked_sub(w[0].0)? as f64,
        );
        if s <= 0.0 || bytes <= 0.0 {
            return None;
        }
        (seconds, least, most) = (seconds + s, least.min(bytes / s), most.max(bytes / s));
    }
    let whole = (last.0 - first.0) as f64 / seconds;
    if most > 2.0 * whole || least < whole / 2.0 {
        return None;
    }
    believable(seconds, size)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chunk(name: &[u8], body: Vec<u8>) -> Vec<u8> {
        [
            name.to_vec(),
            (body.len() as u32).to_le_bytes().to_vec(),
            body,
        ]
        .concat()
    }
    fn words(v: &[u32]) -> Vec<u8> {
        v.iter().flat_map(|n| n.to_le_bytes()).collect()
    }
    /// 25 pictures a second; `main`, `own` and `all` pictures as the three headers count them
    fn film(main: u32, own: u32, all: Option<u32>) -> Vec<u8> {
        let strl = chunk(
            b"LIST",
            [
                b"strl".to_vec(),
                chunk(
                    b"strh",
                    [b"vids".to_vec(), words(&[0, 0, 0, 0, 1, 25, 0, own])].concat(),
                ),
            ]
            .concat(),
        );
        let odml = all.map_or(vec![], |n| {
            chunk(
                b"LIST",
                [b"odml".to_vec(), chunk(b"dmlh", words(&[n]))].concat(),
            )
        });
        let header = chunk(
            b"LIST",
            [
                b"hdrl".to_vec(),
                chunk(b"avih", words(&[40_000, 0, 0, 0, main])),
                strl,
                odml,
            ]
            .concat(),
        );
        chunk(b"RIFF", [b"AVI ".to_vec(), header].concat())
    }
    fn of(read: fn(&mut File) -> Option<f64>, b: &[u8], name: &str) -> Option<f64> {
        let p = std::env::temp_dir().join(format!("length-{name}-{}", std::process::id()));
        std::fs::write(&p, b).unwrap();
        let s = read(&mut File::open(&p).unwrap());
        std::fs::remove_file(p).unwrap();
        s
    }
    #[test]
    fn of_avi_files() {
        let hour = 25 * 3600;
        assert_eq!(of(avi, &film(hour, hour, None), "a"), Some(3600.0));
        // A large file: the first header counts only the first part
        assert_eq!(
            of(avi, &film(hour / 4, hour / 4, Some(hour)), "a"),
            Some(3600.0)
        );
        let long = [film(hour, hour, None), vec![0; 2 << 20]].concat();
        assert_eq!(of(avi, &long, "a"), None);
        // Of no use there: nothing, or again the first part's count
        for all in [0, hour / 4] {
            assert_eq!(
                of(
                    avi,
                    &[film(hour / 4, hour / 4, Some(all)), vec![0; 2 << 20]].concat(),
                    "a"
                ),
                None
            )
        }
        assert_eq!(
            of(
                avi,
                &[film(hour / 4, hour, Some(hour)), vec![0; 2 << 20]].concat(),
                "a"
            ),
            Some(3600.0)
        );
        for b in [
            film(0, 0, None),
            film(u32::MAX, u32::MAX, None),
            b"RIFF\xff\xff\xff\xffAVI LIST\xff\xff\xff\xff".to_vec(),
        ] {
            assert_eq!(of(avi, &b, "a"), None)
        }
        let whole = film(hour, hour, Some(hour));
        for n in 0..whole.len() {
            of(avi, &whole[..n], "a");
        }
    }
    /// Parts joined, each with a clock that runs `seconds` from `from`; a packet for every second
    fn stream(step: usize, parts: &[(u64, f64)]) -> Vec<u8> {
        let mut o = vec![];
        for &(from, seconds) in parts {
            for n in 0..=seconds as u64 {
                let t = (from + n * 90_000) & ((1 << 33) - 1);
                let mut p = vec![0x47, 0x01, 0x00, 0x20, 183, 0x10];
                p.extend(&(t << 7).to_be_bytes()[3..]);
                p.resize(188, 0xff);
                o.extend(std::iter::repeat_n(0, step - 188));
                o.extend(p);
            }
        }
        o
    }
    #[test]
    fn of_transport_streams() {
        let near = |b: &[u8], want: f64| of(ts, b, "t").is_some_and(|s| (s - want).abs() < 2.0);
        for step in [188, 192] {
            assert!(near(&stream(step, &[(500, 3600.0)]), 3600.0))
        }
        // Starts inside a packet, and the clock goes round
        assert!(near(
            &stream(188, &[((1 << 33) - 90_000, 3600.0)])[100..],
            3600.0
        ));
        // Joined: the clock starts again, or leaps ahead
        for parts in [
            &[1800.0, 1800.0][..],
            &[1000.0, 3000.0],
            &[3000.0, 1000.0],
            &[1000.0, 1000.0, 1000.0],
            &[500.0, 2000.0, 700.0],
        ] {
            let parts: Vec<_> = parts.iter().map(|&s| (0, s)).collect();
            assert_eq!(of(ts, &stream(188, &parts), "t"), None, "{parts:?}");
        }
        assert_eq!(
            of(ts, &stream(188, &[(0, 600.0), (900_000_000, 600.0)]), "t"),
            None
        );
        // A short piece in front changes little
        assert!(of(ts, &stream(188, &[(0, 100.0), (0, 3000.0)]), "t").is_none_or(|s| s > 2900.0));
        for b in [vec![], vec![0x47; 4000], stream(188, &[(0, 0.0)])] {
            assert_eq!(of(ts, &b, "t"), None)
        }
    }
}
