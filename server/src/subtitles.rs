//! SRT and WebVTT files, turned into what each player asks for.
use crate::util::TICKS;
use serde_json::{json, Value};

pub struct Cue {
    pub from: i64,
    pub to: i64,
    pub text: String,
}
fn time(s: &str) -> Option<i64> {
    let s = s.trim().split_whitespace().next()?;
    let (hms, ms) = s.split_once([',', '.']).unwrap_or((s, "0"));
    let secs = hms.split(':').try_fold(0i64, |a, p| {
        Some(
            a.checked_mul(60)?
                + p.trim()
                    .parse::<i64>()
                    .ok()
                    .filter(|n| (0..100_000).contains(n))?,
        )
    })?;
    Some(secs * TICKS + format!("{ms:0<3}").get(..3)?.parse::<i64>().ok()? * 10_000)
}
/// What Windows-1252 has where Latin-1 has nothing to show: dashes, curly quotes, œ
const CP1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];
/// UTF-16 says so with a mark at the start. Files that are neither that nor UTF-8 are nearly always
/// Western European.
fn decode(b: &[u8]) -> String {
    let wide = |b: &[u8], of: fn([u8; 2]) -> u16| {
        char::decode_utf16(b.chunks_exact(2).map(|c| of([c[0], c[1]])))
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match b {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => {
            let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
            std::str::from_utf8(b)
                .map(String::from)
                .unwrap_or_else(|_| {
                    b.iter()
                        .map(|&c| {
                            if (0x80..0xa0).contains(&c) {
                                CP1252[c as usize - 0x80]
                            } else {
                                c as char
                            }
                        })
                        .collect()
                })
        }
    }
}
pub fn read(b: &[u8]) -> Vec<Cue> {
    let text = decode(b);
    let mut out: Vec<Cue> = vec![];
    let mut open = false;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for line in text.lines() {
        if out.len() > 100_000 {
            break;
        }
        if let Some((a, z)) = line
            .split_once("-->")
            .and_then(|(a, z)| Some((time(a)?, time(z)?)))
        {
            out.push(Cue {
                from: a,
                to: z,
                text: String::new(),
            });
            open = true;
        } else if line.trim().is_empty() {
            open = false;
        } else if open {
            let c = out.last_mut().unwrap();
            if !c.text.is_empty() {
                c.text.push('\n')
            }
            c.text.push_str(line.trim_end());
        }
    }
    out.retain(|c| !c.text.is_empty() && c.to > c.from);
    out.sort_by_key(|c| c.from);
    out
}
fn stamp(t: i64, sep: char) -> String {
    let ms = t / 10_000;
    format!(
        "{:02}:{:02}:{:02}{sep}{:03}",
        ms / 3_600_000,
        ms / 60_000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}
pub fn write(c: &[Cue], format: &str) -> Option<(&'static str, String)> {
    let blocks = |sep| {
        c.iter()
            .enumerate()
            .map(|(n, c)| {
                format!(
                    "{}{} --> {}\n{}\n\n",
                    if sep == ',' {
                        format!("{}\n", n + 1)
                    } else {
                        String::new()
                    },
                    stamp(c.from, sep),
                    stamp(c.to, sep),
                    c.text
                )
            })
            .collect::<String>()
    };
    Some(match format {
        "vtt" => (
            "text/vtt; charset=utf-8",
            format!("WEBVTT\n\n{}", blocks('.')),
        ),
        "srt" | "subrip" => ("application/x-subrip; charset=utf-8", blocks(',')),
        "js" | "json" => (
            "application/json; charset=utf-8",
            json!({
                "TrackEvents": c.iter().enumerate().map(|(n, c)| json!({
                    "Id": (n + 1).to_string(),
                    "Text": c.text,
                    "StartPositionTicks": c.from,
                    "EndPositionTicks": c.to,
                })).collect::<Vec<Value>>(),
            })
            .to_string(),
        ),
        _ => return None,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn converts() {
        let c = read(
            "\u{feff}1\r\n00:00:01,500 --> \
            00:01:02,000\r\nHello\r\n<i>there</i>\r\n\r\n2\r\nbroken --> \
            x\r\n\r\n3\r\n01:00:00,000 --> 01:00:01,000\r\nEnd"
                .as_bytes(),
        );
        assert_eq!(
            (c.len(), c[0].from, c[0].text.as_str()),
            (2, 15_000_000, "Hello\n<i>there</i>")
        );
        assert!(write(&c, "vtt")
            .unwrap()
            .1
            .starts_with("WEBVTT\n\n00:00:01.500 --> 00:01:02.000\nHello"));
        assert_eq!(
            read(b"1\n00:00:01,000 --> 00:00:02,000\ncaf\xe9")[0].text,
            "café"
        );
        assert_eq!(
            read(b"1\n00:00:01,000 --> 00:00:02,000\n\x93c\x9cur\x94 \x96 l\x92\x81")[0].text,
            "“cœur” – l’\u{81}"
        );
        let srt = "1\r\n00:00:01,000 --> 00:00:02,000\r\n日本 🎬";
        for (mark, of) in [
            ([0xff, 0xfe], u16::to_le_bytes as fn(u16) -> [u8; 2]),
            ([0xfe, 0xff], u16::to_be_bytes),
        ] {
            let mut b = mark.to_vec();
            b.extend(srt.encode_utf16().flat_map(of));
            // Half a letter at the end of a cut file does no harm
            b.push(0);
            assert_eq!(read(&b)[0].text, "日本 🎬");
        }
    }
}
