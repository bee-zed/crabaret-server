//! The tracks of an AVI film, from the list at its start: for each one a `strh` chunk (what kind it
//! is and how fast it runs) and a `strf` chunk (how it is packed). No FFmpeg.
use crate::length::{chunks, list, read_at, HEAD};
use crate::probe::Track;
use std::fs::File;

/// Far above any real film
const TRACKS: usize = 200;

/// Nothing for a file that is damaged or not an AVI
pub fn tracks(f: &mut File) -> Vec<Track> {
    read_at(f, 0, HEAD).map_or(vec![], |b| parse(&b))
}

/// `b`: the start of the file
fn parse(b: &[u8]) -> Vec<Track> {
    let body = match (b.get(..4), b.get(8..12), b.get(12..)) {
        (Some(b"RIFF"), Some(b"AVI "), Some(body)) => body,
        _ => return vec![],
    };
    let Some(header) = chunks(body).find_map(|c| list(c, b"hdrl")) else {
        return vec![];
    };
    let mut tracks: Vec<Track> = chunks(header)
        .filter_map(|c| list(c, b"strl"))
        .take(TRACKS)
        .enumerate()
        .filter_map(|(n, l)| track(n, l))
        .collect();
    if let Some(t) = tracks.iter_mut().find(|t| t.codec == "h264") {
        profile(t, b);
    }
    tracks
}

/// H.264 says its profile and level in the stream itself, which begins after the list
fn profile(t: &mut Track, b: &[u8]) {
    let mut said = t.clone();
    if crate::headers::h264(&mut said, b).is_some() {
        (t.profile, t.level, t.bit_depth) = (said.profile, said.level, said.bit_depth);
    }
}

/// One `strl` list. `n` is the place of the stream in the file.
fn track(n: usize, l: &[u8]) -> Option<Track> {
    let part = |name: &[u8]| chunks(l).find(|c| c.0 == name).map(|c| c.1);
    let (head, format) = (part(b"strh")?, part(b"strf")?);
    let mut t = Track {
        number: n as u64,
        title: part(b"strn").and_then(text),
        ..Default::default()
    };
    match head.get(..4)? {
        b"vids" => video(&mut t, head, format),
        b"auds" => audio(&mut t, format),
        // Text subtitles are left out: they cannot be taken out of an AVI here, so offering them
        // would offer something that does not work
        _ => return None,
    }
    Some(t)
}

fn video(t: &mut Track, head: &[u8], format: &[u8]) {
    let handler = head.get(4..8).unwrap_or(b"");
    let packed = format.get(16..20).unwrap_or(b"");
    let codec = video_codec(packed).or_else(|| video_codec(handler));
    // Pictures as subtitles are stored as if they were video
    let pictures = packed.eq_ignore_ascii_case(b"DXSB") || packed.eq_ignore_ascii_case(b"DXSA");
    t.kind = if pictures { "Subtitle" } else { "Video" }.into();
    t.codec = match codec {
        _ if pictures => "xsub",
        Some(c) => c,
        None if packed == [0; 4] => "rawvideo",
        None => "unknown",
    }
    .into();
    if pictures {
        return;
    }
    // A negative height means that the top line comes first
    let size = |at| {
        let n = number(format, at).map_or(0, |n| (n as i32).unsigned_abs());
        if n <= 16_384 {
            n
        } else {
            0
        }
    };
    (t.width, t.height) = (size(4), size(8));
    if let (Some(scale), Some(rate)) = (number(head, 20), number(head, 24)) {
        if scale > 0 && rate / scale <= 1000 {
            t.fps = (rate as f64 / scale as f64 * 1000.0).round() / 1000.0;
        }
    }
}

/// `format` is a WAVEFORMATEX
fn audio(t: &mut Track, format: &[u8]) {
    let short = |at: usize| {
        format
            .get(at..at + 2)
            .map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
    };
    t.kind = "Audio".into();
    t.channels = u32::from(short(2)).min(64);
    t.rate = number(format, 4).filter(|r| *r <= 1_000_000).unwrap_or(0);
    let (mut tag, bits) = (short(0), short(14));
    t.codec = "unknown".into();
    if tag == 0xFFFE {
        // WAVE_FORMAT_EXTENSIBLE: the real format is named further on
        match format.get(24..40) {
            Some(id) if id[2..] == STANDARD_ID => tag = u16::from_le_bytes([id[0], id[1]]),
            Some(id) if id == DOLBY_DIGITAL_PLUS => {
                t.codec = "eac3".into();
                return;
            }
            _ => return,
        }
    }
    if let Some(c) = audio_codec(tag, bits) {
        t.codec = c.into();
    }
}

/// The end of the identifiers that only carry an old format number at their start
const STANDARD_ID: [u8; 14] = [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71];
const DOLBY_DIGITAL_PLUS: [u8; 16] = [
    0xAF, 0x87, 0xFB, 0xA7, 0x02, 0x2D, 0xFB, 0x42, 0xA4, 0xD4, 0x05, 0xCD, 0x93, 0x84, 0x3B, 0xDD,
];

/// The names FFmpeg and Jellyfin use for the four letters that say how a picture is packed
fn video_codec(four: &[u8]) -> Option<&'static str> {
    let four: [u8; 4] = four.try_into().ok()?;
    Some(match &four.to_ascii_uppercase()[..] {
        b"XVID" | b"DIVX" | b"DX50" | b"FMP4" | b"MP4V" | b"M4S2" | b"3IV2" => "mpeg4",
        b"DIV3" | b"DIV4" | b"DIV5" | b"DIV6" | b"MP43" | b"AP41" | b"COL1" => "msmpeg4v3",
        b"MP42" | b"DIV2" => "msmpeg4v2",
        b"MPG4" => "msmpeg4v1",
        b"H264" | b"X264" | b"AVC1" | b"DAVC" => "h264",
        b"HEVC" | b"H265" | b"HVC1" | b"HEV1" => "hevc",
        b"MPG1" => "mpeg1video",
        b"MPG2" | b"MPEG" => "mpeg2video",
        b"MJPG" => "mjpeg",
        b"WMV1" => "wmv1",
        b"WMV2" => "wmv2",
        b"WMV3" => "wmv3",
        b"WVC1" => "vc1",
        b"VP60" | b"VP61" | b"VP62" => "vp6",
        b"VP80" => "vp8",
        b"VP90" => "vp9",
        b"AV01" => "av1",
        b"DVSD" | b"DVHD" | b"DVSL" | b"DV25" | b"DV50" => "dvvideo",
        b"CVID" => "cinepak",
        _ => return None,
    })
}

/// The same for the format number of a sound. `bits`: how many a sample has, for plain PCM.
fn audio_codec(tag: u16, bits: u16) -> Option<&'static str> {
    Some(match (tag, bits) {
        (1, 8) => "pcm_u8",
        (1, 16) => "pcm_s16le",
        (1, 24) => "pcm_s24le",
        (1, 32) => "pcm_s32le",
        (3, 32) => "pcm_f32le",
        (2, _) => "adpcm_ms",
        (6, _) => "pcm_alaw",
        (7, _) => "pcm_mulaw",
        (0x11, _) => "adpcm_ima_wav",
        (0x50, _) => "mp2",
        (0x55, _) => "mp3",
        (0xFF | 0x1600 | 0x1610, _) => "aac",
        (0x92 | 0x2000, _) => "ac3",
        (0x2001, _) => "dts",
        (0x160, _) => "wmav1",
        (0x161, _) => "wmav2",
        (0x162, _) => "wmapro",
        (0xF1AC, _) => "flac",
        (0x566F | 0x674F | 0x6750 | 0x6751, _) => "vorbis",
        _ => return None,
    })
}

fn number(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// A name, which ends at its first zero
fn text(b: &[u8]) -> Option<String> {
    let b = b.split(|x| *x == 0).next()?;
    let s: String = String::from_utf8_lossy(&b[..b.len().min(800)])
        .trim()
        .chars()
        .take(200)
        .collect();
    (!s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chunk(name: &[u8], body: &[u8]) -> Vec<u8> {
        let size = (body.len() as u32).to_le_bytes();
        let pad: &[u8] = if body.len() % 2 == 1 { &[0] } else { &[] };
        [name, &size, body, pad].concat()
    }
    fn stream(kind: &[u8], handler: &[u8], format: &[u8], name: &str) -> Vec<u8> {
        let mut head = [kind, handler].concat();
        head.resize(20, 0);
        head.extend([1001u32, 30_000].iter().flat_map(|n| n.to_le_bytes()));
        let mut parts = [chunk(b"strh", &head), chunk(b"strf", format)].concat();
        if !name.is_empty() {
            parts.extend(chunk(b"strn", format!("{name}\0").as_bytes()));
        }
        chunk(b"LIST", &[b"strl".to_vec(), parts].concat())
    }
    fn picture(width: i32, height: i32, four: &[u8]) -> Vec<u8> {
        let mut f = vec![40, 0, 0, 0];
        f.extend(width.to_le_bytes());
        f.extend(height.to_le_bytes());
        f.extend([1, 0, 24, 0]);
        f.extend(four);
        f.resize(40, 0);
        f
    }
    fn sound(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
        let mut f = [tag.to_le_bytes(), channels.to_le_bytes()].concat();
        f.extend(rate.to_le_bytes());
        f.extend([0; 6]);
        f.extend(bits.to_le_bytes());
        f
    }
    fn film(streams: &[Vec<u8>]) -> Vec<u8> {
        let header = chunk(b"LIST", &[b"hdrl".to_vec(), streams.concat()].concat());
        chunk(b"RIFF", &[b"AVI ".to_vec(), header].concat())
    }
    fn example() -> Vec<u8> {
        let mut long = sound(0xFFFE, 6, 48_000, 16);
        long.extend([22, 0, 16, 0, 0x3F, 0, 0, 0, 0x00, 0x20]);
        long.extend(STANDARD_ID);
        film(&[
            stream(b"vids", b"xvid", &picture(624, -352, b"XVID"), ""),
            stream(b"auds", b"\0\0\0\0", &sound(0x55, 2, 44_100, 0), "Music"),
            stream(b"auds", b"\0\0\0\0", &long, ""),
            stream(b"txts", b"\0\0\0\0", &[], ""),
            stream(b"auds", b"\0\0\0\0", &sound(1, 1, 8000, 16), ""),
        ])
    }
    #[test]
    fn the_tracks_of_a_film() {
        let t = parse(&example());
        let short: Vec<_> = t
            .iter()
            .map(|t| (t.kind.as_str(), t.codec.as_str(), t.channels, t.number))
            .collect();
        assert_eq!(
            short,
            [
                ("Video", "mpeg4", 0, 0),
                ("Audio", "mp3", 2, 1),
                ("Audio", "ac3", 6, 2),
                ("Audio", "pcm_s16le", 1, 4),
            ]
        );
        assert_eq!((t[0].width, t[0].height, t[0].fps), (624, 352, 29.97));
        assert_eq!((t[1].rate, t[1].title.as_deref()), (44_100, Some("Music")));
    }
    #[test]
    fn damaged_files_do_not_panic() {
        let whole = example();
        for n in 0..whole.len() {
            parse(&whole[..n]);
            for x in [0, 1, 0x7F, 0xFF] {
                let mut b = whole.clone();
                b[n] = x;
                parse(&b);
            }
        }
    }
}
