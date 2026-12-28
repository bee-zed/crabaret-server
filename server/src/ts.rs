//! The tracks of a transport stream (TS, M2TS, MTS). The stream says itself what it carries: a
//! table (PAT) names the programmes, and each programme has a table (PMT) that names its streams.
//! Only the start of the file is read. No FFmpeg.
use crate::headers::{describe, usual};
use crate::length::{framing, read_at};
use crate::probe::Track;
use std::fs::File;

/// How much of the file is read: more only while something is still missing
const STEPS: [u64; 3] = [1 << 19, 2 << 20, 6 << 20];
/// Far above any real film. A table has room for hundreds, and each one costs reading.
const TRACKS: usize = 64;
/// Of so many pictures and sounds the start of the stream is read
const LOOKED_INTO: usize = 16;

/// Nothing for a file that is damaged or has no tables at its start
pub fn tracks(f: &mut File) -> Vec<Track> {
    let mut found = vec![];
    for most in STEPS {
        let Some(b) = read_at(f, 0, most) else { break };
        let (tracks, complete) = parse(&b);
        found = tracks;
        if complete || (b.len() as u64) < most {
            break;
        }
    }
    found
}

/// The tracks, and whether nothing more would be learned by reading on
fn parse(b: &[u8]) -> (Vec<Track>, bool) {
    let Some(mut tracks) = program(b) else {
        return (vec![], false);
    };
    let mut complete = true;
    // Subtitles say what matters in the tables
    for t in tracks
        .iter_mut()
        .filter(|t| t.kind != "Subtitle")
        .take(LOOKED_INTO)
    {
        let (es, times) = stream_of(b, t.number);
        complete &= describe(t, &es);
        if t.kind == "Video" && t.fps == 0.0 {
            t.fps = rate_of(times);
        }
    }
    (tracks, complete)
}

/// One stream, taken out of its packets, and the moments at which its pictures are to be shown
fn stream_of(b: &[u8], pid: u64) -> (Vec<u8>, Vec<u64>) {
    let (mut es, mut times) = (vec![], vec![]);
    let mut begun = false;
    for p in packets(b).filter(|p| u64::from(p.pid) == pid) {
        if p.start {
            // A new block (PES) with a header of its own
            let Some((data, time)) = block(p.body) else {
                begun = false;
                continue;
            };
            es.extend_from_slice(data);
            times.extend(time);
            begun = true;
        } else if begun {
            es.extend_from_slice(p.body);
        }
    }
    (es, times)
}

/// What a block carries after its header, and when it is to be shown (in 90000ths of a second)
fn block(b: &[u8]) -> Option<(&[u8], Option<u64>)> {
    if b.get(..3)? != [0, 0, 1] {
        return None;
    }
    let data = b.get(9 + *b.get(8)? as usize..)?;
    // 33 bits, with a marker bit between the parts
    let time = (b.get(7)? & 0x80 != 0)
        .then(|| b.get(9..14))
        .flatten()
        .map(|t| {
            let t: Vec<u64> = t.iter().map(|&x| x.into()).collect();
            (t[0] & 0x0E) << 29 | t[1] << 22 | (t[2] & 0xFE) << 14 | t[3] << 7 | t[4] >> 1
        });
    Some((data, time))
}

/// Pictures a second, from the usual distance between two of them. For streams that do not say it.
fn rate_of(mut times: Vec<u64>) -> f64 {
    times.sort_unstable();
    times.dedup();
    let mut steps: Vec<u64> = times.windows(2).map(|w| w[1] - w[0]).collect();
    steps.sort_unstable();
    // A few pictures say too little
    match steps.get(steps.len() / 2) {
        Some(&s) if steps.len() >= 8 && (300..=90_000).contains(&s) => usual(90_000.0 / s as f64),
        _ => 0.0,
    }
}

/// One packet: whose it is, whether something new starts in it, and what it carries
struct Packet<'a> {
    pid: u16,
    start: bool,
    body: &'a [u8],
}

fn packets(b: &[u8]) -> impl Iterator<Item = Packet<'_>> {
    framing(b).into_iter().flat_map(move |(step, first)| {
        (first..b.len())
            .step_by(step)
            .filter_map(move |n| packet(b.get(n..n + 188)?))
    })
}

fn packet(p: &[u8]) -> Option<Packet<'_>> {
    // Not a packet, damaged on the way, or scrambled
    if p[0] != 0x47 || p[1] & 0x80 != 0 || p[3] & 0xC0 != 0 || p[3] & 0x10 == 0 {
        return None;
    }
    // Some packets have a field of their own in front of what they carry
    let from = if p[3] & 0x20 != 0 {
        5 + p[4] as usize
    } else {
        4
    };
    Some(Packet {
        pid: u16::from_be_bytes([p[1] & 0x1F, p[2]]),
        start: p[1] & 0x40 != 0,
        body: p.get(from..)?,
    })
}

/// A table of the stream, put together from its packets, without its check sum
fn section(b: &[u8], pid: u16, table: u8) -> Option<Vec<u8>> {
    // What has come of the table that is being put together; None between two
    let mut s: Option<Vec<u8>> = None;
    for p in packets(b).filter(|p| p.pid == pid) {
        // The first byte of a packet where one starts says how much of the one before is in front
        let (before, after) = match p.body.split_first() {
            Some((&n, rest)) if p.start => rest.split_at(rest.len().min(n.into())),
            None if p.start => continue,
            _ => (p.body, &[][..]),
        };
        if let Some(s) = &mut s {
            s.extend_from_slice(before);
        }
        if let Some(found) = s.as_deref().and_then(|s| wanted(s, table)) {
            return Some(found);
        }
        if p.start {
            s = Some(after.to_vec());
            if let Some(found) = wanted(after, table) {
                return Some(found);
            }
        }
        // Full, and not the one looked for: nothing more belongs to it
        if s.as_deref().is_some_and(full) {
            s = None;
        }
    }
    None
}

/// Whether all of a table is there, as far as its own length says
fn full(s: &[u8]) -> bool {
    twelve_bits(s, 1).is_some_and(|length| s.len() >= 3 + length)
}
/// The table, if it is all there, is the kind asked for and counts now, not one that is announced
fn wanted(s: &[u8], table: u8) -> Option<Vec<u8>> {
    let length = twelve_bits(s, 1).filter(|l| *l >= 9)?;
    let t = s.get(..3 + length)?;
    (t[0] == table && t[5] & 1 == 1).then(|| t[..t.len() - 4].to_vec())
}
/// A length, as the tables write it
fn twelve_bits(b: &[u8], at: usize) -> Option<usize> {
    let b = b.get(at..at + 2)?;
    Some(usize::from(u16::from_be_bytes([b[0], b[1]]) & 0x0FFF))
}
fn pid_at(b: &[u8], at: usize) -> Option<u16> {
    let b = b.get(at..at + 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]) & 0x1FFF)
}

/// The tracks of the first programme
fn program(b: &[u8]) -> Option<Vec<Track>> {
    let pat = section(b, 0, 0x00)?;
    // Programme 0 is not a programme but says where the network's table is
    let pmt = pat
        .get(8..)?
        .as_chunks::<4>()
        .0
        .iter()
        .find(|e| e[0] != 0 || e[1] != 0)
        .and_then(|e| pid_at(e, 2))?;
    let pmt = section(b, pmt, 0x02)?;
    let own = twelve_bits(&pmt, 10)?;
    // Blu-ray and camcorders say "HDMV" here, and have numbers of their own for their streams
    let disc = descriptors(pmt.get(12..12 + own)?).any(|d| d.0 == 5 && d.1 == b"HDMV")
        || framing(b).is_some_and(|f| f.0 == 192);
    let mut rest = pmt.get(12 + own..)?;
    let mut tracks = vec![];
    while rest.len() >= 5 && tracks.len() < TRACKS {
        let (kind, pid, length) = (rest[0], pid_at(rest, 1)?, twelve_bits(rest, 3)?);
        let Some(info) = rest.get(5..5 + length) else {
            break;
        };
        add(&mut tracks, kind, pid, info, disc);
        rest = &rest[5 + length..];
    }
    Some(tracks)
}

/// Notes what a descriptor, a tagged piece of information, says about a stream
fn descriptors(mut b: &[u8]) -> impl Iterator<Item = (u8, &[u8])> {
    std::iter::from_fn(move || {
        let (tag, length) = (*b.first()?, *b.get(1)? as usize);
        let body = b.get(2..2 + length)?;
        b = &b[2 + length..];
        Some((tag, body))
    })
}

/// One stream of the programme. Those that are neither picture, sound nor subtitles are left out.
fn add(tracks: &mut Vec<Track>, stream_type: u8, pid: u16, info: &[u8], disc: bool) {
    let Some((kind, codec)) = codec(stream_type, info, disc) else {
        return;
    };
    let t = Track {
        kind: kind.into(),
        codec: codec.into(),
        lang: language(info),
        number: pid.into(),
        ..Default::default()
    };
    // A Blu-ray puts plain AC-3 beside TrueHD in one stream, and FFmpeg lists the two
    let core = (codec == "truehd").then(|| Track {
        codec: "ac3".into(),
        ..t.clone()
    });
    tracks.push(t);
    tracks.extend(core);
}

/// The kind and the name FFmpeg and Jellyfin use
fn codec(stream_type: u8, info: &[u8], disc: bool) -> Option<(&'static str, &'static str)> {
    let video = |c| Some(("Video", c));
    let sound = |c| Some(("Audio", c));
    let words = |c| Some(("Subtitle", c));
    match stream_type {
        0x01 => video("mpeg1video"),
        0x02 => video("mpeg2video"),
        0x10 => video("mpeg4"),
        0x1B => video("h264"),
        0x24 => video("hevc"),
        0xEA => video("vc1"),
        // Which layer it is, the sound itself says
        0x03 | 0x04 => sound("mp2"),
        0x0F => sound("aac"),
        0x11 => sound("aac_latm"),
        0x81 => sound("ac3"),
        0x87 => sound("eac3"),
        0x80 if disc => sound("pcm_bluray"),
        0x82 | 0x85 | 0x86 | 0xA2 if disc => sound("dts"),
        0x83 if disc => sound("truehd"),
        0x84 | 0xA1 if disc => sound("eac3"),
        0x90 if disc => words("pgssub"),
        // "Private" data: only the descriptors say what it is
        _ => descriptors(info).find_map(|(tag, body)| match (tag, body.get(..4)) {
            (0x05, Some(b"AC-3")) => sound("ac3"),
            (0x05, Some(b"EAC3")) => sound("eac3"),
            (0x05, Some(b"DTS1" | b"DTS2" | b"DTS3")) => sound("dts"),
            (0x05, Some(b"Opus")) => sound("opus"),
            (0x05, Some(b"HEVC")) => video("hevc"),
            (0x05, Some(b"VC-1")) => video("vc1"),
            (0x6A, _) => sound("ac3"),
            (0x7A, _) => sound("eac3"),
            (0x7B, _) => sound("dts"),
            (0x7C, _) => sound("aac"),
            (0x59, _) => words("dvbsub"),
            (0x46 | 0x56, _) => words("dvbtxt"),
            _ => None,
        }),
    }
}

/// The first language that is named, by the descriptor for it or by one for subtitles
fn language(info: &[u8]) -> Option<String> {
    descriptors(info)
        .filter(|d| matches!(d.0, 0x0A | 0x46 | 0x56 | 0x59))
        .find_map(|d| d.1.get(..3))
        .filter(|l| l.iter().all(u8::is_ascii_alphabetic) && l != b"und")
        .map(|l| String::from_utf8_lossy(l).to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// One table in packets of `step` bytes, cut into pieces of `piece` bytes
    fn table(step: usize, pid: u16, id: u8, body: &[u8], piece: usize) -> Vec<u8> {
        let length = (5 + body.len() + 4) as u16;
        let mut s = vec![0, id];
        s.extend((0xB000 | length).to_be_bytes());
        s.extend([0, 1, 0xC1, 0, 0]);
        s.extend(body);
        s.extend([0; 4]);
        let mut o = vec![];
        for (n, part) in s.chunks(piece).enumerate() {
            let mut p = vec![0x47];
            p.extend((pid | if n == 0 { 0x4000 } else { 0 }).to_be_bytes());
            // A field of filling in front of what the packet carries
            let fill = 188 - 4 - 1 - part.len();
            p.extend([0x30, fill as u8]);
            p.extend(std::iter::repeat_n(0, fill));
            p.extend(part);
            o.extend(std::iter::repeat_n(0, step - 188));
            o.extend(p);
        }
        o
    }
    fn entry(stream_type: u8, pid: u16, info: &[u8]) -> Vec<u8> {
        let mut o = vec![stream_type];
        o.extend((0xE000 | pid).to_be_bytes());
        o.extend((0xF000 | info.len() as u16).to_be_bytes());
        o.extend(info);
        o
    }
    /// A programme of the streams given. `own`: descriptors of the whole programme.
    fn stream(step: usize, own: &[u8], entries: &[Vec<u8>], piece: usize) -> Vec<u8> {
        let pat = [0, 0, 0xE0, 0x10, 0, 1, 0xE1, 0x00];
        let mut pmt = vec![0xE1, 0x01, 0xF0, own.len() as u8];
        pmt.extend(own);
        pmt.extend(entries.concat());
        let mut o = table(step, 0, 0, &pat, 180);
        o.extend(table(step, 0x100, 2, &pmt, piece));
        // Enough packets to find where they begin
        for _ in 0..5 {
            o.extend(table(step, 0x1FFF, 0xFF, &[], 180));
        }
        o
    }
    fn short(b: &[u8]) -> Vec<(String, String, Option<String>, u64)> {
        parse(b)
            .0
            .into_iter()
            .map(|t| (t.kind, t.codec, t.lang, t.number))
            .collect()
    }
    fn line(k: &str, c: &str, l: &str, n: u64) -> (String, String, Option<String>, u64) {
        (k.into(), c.into(), (!l.is_empty()).then(|| l.into()), n)
    }
    fn broadcast() -> Vec<u8> {
        stream(
            188,
            &[],
            &[
                entry(0x1B, 0x101, &[]),
                entry(0x03, 0x102, &[0x0A, 4, b'e', b'n', b'g', 0]),
                entry(0x06, 0x103, &[0x7A, 0, 0x0A, 4, b'F', b'R', b'A', 0]),
                entry(0x06, 0x104, &[0x59, 8, b'd', b'e', b'u', 0x10, 0, 1, 0, 1]),
                entry(0x06, 0x105, &[0x56, 5, b'u', b'n', b'd', 0, 0]),
                entry(0x86, 0x106, &[]),
                entry(0x06, 0x107, &[]),
            ],
            20,
        )
    }
    #[test]
    fn the_streams_of_a_broadcast() {
        assert_eq!(
            short(&broadcast()),
            [
                line("Video", "h264", "", 0x101),
                line("Audio", "mp2", "eng", 0x102),
                line("Audio", "eac3", "fra", 0x103),
                line("Subtitle", "dvbsub", "deu", 0x104),
                line("Subtitle", "dvbtxt", "", 0x105),
            ]
        );
    }
    #[test]
    fn the_streams_of_a_disc() {
        let entries = [
            entry(0xEA, 0x1011, &[]),
            entry(0x83, 0x1100, &[]),
            entry(0x86, 0x1101, &[]),
            entry(0x80, 0x1102, &[]),
            entry(0x90, 0x1200, &[]),
        ];
        // Told by the programme, or by packets of 192 bytes
        for b in [
            stream(188, &[5, 4, b'H', b'D', b'M', b'V'], &entries, 180),
            stream(192, &[], &entries, 180),
        ] {
            assert_eq!(
                short(&b),
                [
                    line("Video", "vc1", "", 0x1011),
                    line("Audio", "truehd", "", 0x1100),
                    line("Audio", "ac3", "", 0x1100),
                    line("Audio", "dts", "", 0x1101),
                    line("Audio", "pcm_bluray", "", 0x1102),
                    line("Subtitle", "pgssub", "", 0x1200),
                ]
            );
        }
    }
    /// A block of one stream in one packet, shown at `time`
    fn pes(pid: u16, time: u64, data: &[u8]) -> Vec<u8> {
        let mut b = vec![0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5];
        let part = |from: u32| (time >> from) as u8;
        b.extend([
            0x21 | part(29) & 0x0E,
            part(22),
            part(14) | 1,
            part(7),
            part(0) << 1 | 1,
        ]);
        b.extend(data);
        let fill = 188 - 4 - 1 - b.len();
        let mut p = vec![0x47];
        p.extend((pid | 0x4000).to_be_bytes());
        p.extend([0x30, fill as u8]);
        p.extend(std::iter::repeat_n(0, fill));
        p.extend(b);
        p
    }
    fn with_pictures() -> Vec<u8> {
        let mpeg = [0, 0, 1, 0xB3, 0x2D, 0x02, 0x40, 0x23];
        let mut b = stream(
            188,
            &[],
            &[entry(0x02, 0x101, &[]), entry(0x81, 0x102, &[])],
            180,
        );
        b.extend(pes(0x101, 90_000, &mpeg));
        let ac3 = [0x0B, 0x77, 0, 0, 0x1E, 0x40, 0xE1, 0, 0, 0];
        b.extend(pes(0x102, 90_000, &[ac3, ac3].concat()));
        b
    }
    #[test]
    fn a_table_that_ends_where_the_next_begins() {
        let whole = table(
            188,
            0x100,
            2,
            &[0xE1, 1, 0xF0, 0, 0x1B, 0xE1, 1, 0xF0, 0],
            8,
        );
        let mut b = whole.clone();
        // The last packet of the table also starts another one: its end is in front
        let last = b.len() - 188;
        let part = b[last..].to_vec();
        let fill = part[4] as usize;
        let end = part[5 + fill..].to_vec();
        let mut body = vec![end.len() as u8];
        body.extend(&end);
        body.extend([0xFF; 4]);
        let fill = 188 - 5 - body.len();
        let mut p = vec![0x47, 0x41, 0x00, 0x30, fill as u8];
        p.extend(std::iter::repeat_n(0, fill));
        p.extend(body);
        b.truncate(last);
        b.extend(p);
        // An empty packet that claims to start one, and enough packets to find where they begin
        let mut empty = vec![0x47, 0x41, 0x00, 0x30, 183];
        empty.resize(188, 0);
        b.splice(188..188, empty);
        for _ in 0..5 {
            b.extend(table(188, 0x1FFF, 0xFF, &[], 180));
        }
        assert_eq!(section(&b, 0x100, 2), section(&whole.repeat(2), 0x100, 2));
        assert!(section(&b, 0x100, 2).is_some());
    }
    #[test]
    fn the_start_of_each_stream() {
        let (t, complete) = parse(&with_pictures());
        assert!(complete);
        assert_eq!((t[0].width, t[0].height, t[0].fps), (720, 576, 25.0));
        assert_eq!((t[1].channels, t[1].rate), (6, 48_000));
        // Without the pictures there is something left to read
        assert!(!parse(&broadcast()).1);
    }
    #[test]
    fn speed_from_the_moments_of_pictures() {
        // 29.97 a second, out of order as pictures that lean on later ones are
        let times = [
            0, 9009, 3003, 6006, 18018, 12012, 15015, 27027, 21021, 24024,
        ];
        assert_eq!(rate_of(times.to_vec()), 29.97);
        assert_eq!(rate_of(vec![0, 3600]), 0.0);
    }
    #[test]
    fn damaged_streams_do_not_panic() {
        let whole = with_pictures();
        for n in 0..whole.len() {
            parse(&whole[..n]);
            for x in [0, 1, 0x47, 0xFF] {
                let mut b = whole.clone();
                b[n] = x;
                parse(&b);
            }
        }
    }
}
