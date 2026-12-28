//! SRT and WebVTT files, turned into what each player asks for.
use crate::{
    charsets::{
        self, Table, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253, WINDOWS_1254,
        WINDOWS_1255, WINDOWS_1256,
    },
    util::TICKS,
};
use serde_json::{json, Value};

pub struct Cue {
    pub from: i64,
    pub to: i64,
    pub text: String,
}
fn time(s: &str) -> Option<i64> {
    let s = s.split_whitespace().next()?;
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
/// The character set that goes with the language in a subtitle file's name, as three letters where
/// `library::three_letters` knows them and two where it does not
fn named(lang: &str) -> Option<&'static Table> {
    Some(match lang {
        "rus" | "ukr" | "bg" | "bul" | "be" | "bel" | "mk" | "mkd" | "mac" => &WINDOWS_1251,
        "ara" | "fa" | "fas" | "per" | "ur" | "urd" => &WINDOWS_1256,
        "heb" => &WINDOWS_1255,
        "ell" | "gre" => &WINDOWS_1253,
        "tur" => &WINDOWS_1254,
        "pol" | "ces" | "cze" | "hun" | "ron" | "rum" | "hr" | "hrv" | "sk" | "slk" | "slo"
        | "sl" | "slv" => &WINDOWS_1250,
        _ => return None,
    })
}
/// How many of the letters are bytes from 0xC0 up, and how many are ASCII. Tags are not counted.
/// Also how many of the former are from 0xE0 to 0xEF, and from 0xF0 up.
fn letters(b: &[u8]) -> (usize, usize, usize, usize) {
    let (mut high, mut ascii, mut e, mut f, mut tag) = (0, 0, 0, 0, false);
    for &c in b {
        match c {
            b'<' | b'{' => tag = true,
            b'>' | b'}' | b'\n' => tag = false,
            _ if tag => {}
            0xc0.. => {
                high += 1;
                e += usize::from((0xe0..0xf0).contains(&c));
                f += usize::from(c >= 0xf0)
            }
            _ => ascii += usize::from(c.is_ascii_alphabetic()),
        }
    }
    (high, ascii, e, f)
}
/// The character set of a file that is not Unicode. The name counts first. Without it this is a
/// guess, not a detector. In Western European text the letters from 0xC0 up are accents among ASCII
/// letters, while in Cyrillic and Arabic whole words are made of them: that part is safe for more
/// than a few words. Arabic (with Persian and Urdu) is told from Cyrillic by where the letters lie.
/// Small Russian letters are often from 0xF0 up, about three in ten, where Arabic has little.
/// Russian capitals have next to nothing from 0xE0 up, where Arabic has lam, meem, noon and more.
/// A very short file can go either way. Greek, Hebrew, Thai and KOI8 without a language in the
/// file's name come out wrong, as they did before.
fn charset(b: &[u8], lang: Option<&str>) -> &'static Table {
    if let Some(e) = lang.and_then(named) {
        return e;
    }
    let (high, ascii, e, f) = letters(b);
    let own_letters = high >= 8 && high > ascii;
    match lang {
        // Serbian is written in both alphabets
        Some("sr" | "srp" | "scc") if own_letters => &WINDOWS_1251,
        Some("sr" | "srp" | "scc") => &WINDOWS_1250,
        _ if !own_letters => &WINDOWS_1252,
        _ if f * 100 < high * 15 && e * 100 > high * 15 => &WINDOWS_1256,
        _ => &WINDOWS_1251,
    }
}
/// A mark at the start says which Unicode it is. Without one, a file that is valid UTF-8 is that.
fn decode(b: &[u8], lang: Option<&str>) -> String {
    let wide = |b: &[u8], of: fn([u8; 2]) -> u16| {
        char::decode_utf16(b.as_chunks::<2>().0.iter().map(|&c| of(c)))
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match b {
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => std::str::from_utf8(b)
            .map_or_else(|_| charsets::decode(b, charset(b, lang)), String::from),
    }
}
/// `lang`: the language that the file's name gives, if it is a file of its own
pub fn read(b: &[u8], lang: Option<&str>) -> Vec<Cue> {
    let text = decode(b, lang);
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
    use encoding_rs::{
        Encoding, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252, WINDOWS_1253, WINDOWS_1254,
        WINDOWS_1255, WINDOWS_1256,
    };
    #[test]
    fn converts() {
        let c = read(
            "\u{feff}1\r\n00:00:01,500 --> \
            00:01:02,000\r\nHello\r\n<i>there</i>\r\n\r\n2\r\nbroken --> \
            x\r\n\r\n3\r\n01:00:00,000 --> 01:00:01,000\r\nEnd"
                .as_bytes(),
            None,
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
            read(b"1\n00:00:01,000 --> 00:00:02,000\ncaf\xe9", None)[0].text,
            "café"
        );
        assert_eq!(
            read(
                b"1\n00:00:01,000 --> 00:00:02,000\n\x93c\x9cur\x94 \x96 l\x92\x81",
                None
            )[0]
            .text,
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
            assert_eq!(read(&b, None)[0].text, "日本 🎬");
        }
    }
    /// What comes out of a file with this text in this character set
    fn through(text: &str, of: &'static Encoding, lang: Option<&str>) -> String {
        let (bytes, _, lost) = of.encode(text);
        assert!(!lost, "{text}");
        let mut b = b"1\n00:00:01,000 --> 00:00:02,000\n<font color=\"#ffffff\">".to_vec();
        b.extend_from_slice(&bytes);
        read(&b, lang)[0].text.split_once('>').unwrap().1.into()
    }
    #[test]
    fn other_alphabets() {
        // "Привет, мир" in Windows-1251 and "مرحبا" in Windows-1256, byte for byte
        let head = b"1\n00:00:01,000 --> 00:00:02,000\n";
        let ru = [&head[..], b"\xcf\xf0\xe8\xe2\xe5\xf2, \xec\xe8\xf0"].concat();
        let ar = [&head[..], b"\xe3\xd1\xcd\xc8\xc7"].concat();
        assert_eq!(read(&ru, Some("rus"))[0].text, "Привет, мир");
        assert_eq!(read(&ar, Some("ara"))[0].text, "مرحبا");

        let russian = "Где ты был вчера вечером? Я ждал тебя, John.";
        let capitals = "ЗДРАВСТВУЙТЕ! ЭТО ЗА БОЛЬШИМ ЗАБОРОМ.";
        let arabic = "أين كنت الليلة الماضية؟ لقد انتظرتك طويلا.";
        for (text, of, lang) in [
            (russian, WINDOWS_1251, "rus"),
            (capitals, WINDOWS_1251, "bg"),
            (arabic, WINDOWS_1256, "ara"),
        ] {
            // By the name, without one, and with a word in the name that is no language
            for lang in [Some(lang), None, Some("web")] {
                assert_eq!(through(text, of, lang), text, "{lang:?}");
            }
        }
        // Persian and Urdu have the alef but little lam
        for text in [
            "من ديشب منتظر تو بودم، کجا رفتي؟ چرا زنگ نزدي؟ خيلي نگران شدم.",
            "تم کہاں تھے؟ مجھے بہت فکر ہوئي. ميں کل رات تمہارا انتظار کر رہا تھا.",
        ] {
            assert_eq!(through(text, WINDOWS_1256, None), text);
        }
        // Accents, however many, stay Western European
        for text in [
            "Été à côté, très gêné: où ça ?",
            "Über die Brücke läuft ein schöner Bär.",
            "Þú átt að fá það núna, sjáðu!",
        ] {
            assert_eq!(through(text, WINDOWS_1252, None), text);
        }
        for (text, of, lang) in [
            ("Zażółć gęślą jaźń", WINDOWS_1250, "pol"),
            ("Příliš žluťoučký kůň", WINDOWS_1250, "ces"),
            ("Şimdi ağır ol, İpek", WINDOWS_1254, "tur"),
            ("Καλημέρα σας", WINDOWS_1253, "ell"),
            ("שלום לכולם", WINDOWS_1255, "heb"),
            ("Добар дан свима", WINDOWS_1251, "sr"),
            ("Čovek je došao kući", WINDOWS_1250, "sr"),
        ] {
            assert_eq!(through(text, of, Some(lang)), text);
        }
        // Unicode is taken as it is, whatever the name says
        assert_eq!(
            read(&[&head[..], "café".as_bytes()].concat(), Some("rus"))[0].text,
            "café"
        );
    }
}
