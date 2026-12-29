//! Small helpers used everywhere: ids, hashes, times, and the log.
use md5::{Digest, Md5};
use std::time::{SystemTime, UNIX_EPOCH};

pub const TICKS: i64 = 10_000_000;
pub const NO_DATE: &str = "0001-01-01T00:00:00.0000000Z";

pub fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        s.push(char::from_digit((x >> 4) as u32, 16).unwrap());
        s.push(char::from_digit((x & 15) as u32, 16).unwrap());
    }
    s
}
pub fn md5_hex(s: &str) -> String {
    hex(&Md5::digest(s.as_bytes()))
}
pub fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    getrandom::getrandom(&mut b).expect("the system has no random numbers");
    hex(&b)
}
/// Reads base64 text, line breaks and all. None for anything that is not base64.
pub fn from_base64(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    // Six bits come in with each character, and a byte goes out as soon as eight are there
    let (mut bits, mut count, mut length, mut padding) = (0u32, 0, 0, 0);
    for &c in text.iter().filter(|c| !c.is_ascii_whitespace()) {
        length += 1;
        if c == b'=' {
            padding += 1;
            continue;
        }
        let six = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        // Nothing may follow the padding
        if padding > 0 {
            return None;
        }
        bits = (bits << 6 | u32::from(six)) & 0x3fff;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    (length % 4 == 0 && padding <= 2).then_some(out)
}
/// Accepts an id with or without dashes; anything else is None.
pub fn norm_id(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .filter(|c| *c != '-')
        .collect::<String>()
        .to_ascii_lowercase();
    (t.len() == 32 && t.bytes().all(|b| b.is_ascii_hexdigit())).then_some(t)
}
pub fn dashed(id: &str) -> String {
    if id.len() != 32 {
        return id.into();
    }
    format!(
        "{}-{}-{}-{}-{}",
        &id[..8],
        &id[8..12],
        &id[12..16],
        &id[16..20],
        &id[20..]
    )
}
/// Time as ticks (100 ns) since 1970.
pub fn now() -> i64 {
    to_ticks(SystemTime::now())
}
/// For waits and what ends after a time: goes on evenly whatever happens to the clock of the
/// device. Says nothing about the time of day.
pub fn tick() -> i64 {
    crate::platform::uptime() as i64 * (TICKS / 1000)
}
pub fn to_ticks(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| (d.as_nanos() / 100) as i64)
        .unwrap_or(0)
}
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}
/// 2017-05-11T22:00:00.0000000Z
pub fn iso(ticks: i64) -> String {
    let secs = ticks.div_euclid(TICKS);
    let (y, m, d) = civil(secs.div_euclid(86_400));
    let s = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:07}Z",
        s / 3600,
        s / 60 % 60,
        s % 60,
        ticks.rem_euclid(TICKS)
    )
}
/// Reads the start of an ISO date ("2017-05-11" or longer) as ticks.
pub fn parse_date(s: &str) -> Option<i64> {
    let y: i64 = s.get(..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let n = |a, b| {
        s.get(a..b)
            .and_then(|x: &str| x.parse::<i64>().ok())
            .unwrap_or(0)
    };
    Some((days * 86_400 + n(11, 13) * 3600 + n(14, 16) * 60 + n(17, 19)) * TICKS)
}
/// Lower case, articles dropped, numbers padded so that 2 sorts before 10.
pub fn sort_name(s: &str) -> String {
    let l = s.trim().to_lowercase();
    let l = ["the ", "a ", "an "]
        .iter()
        .find_map(|a| l.strip_prefix(a))
        .unwrap_or(&l);
    let (mut out, mut num) = (String::new(), String::new());
    for c in l.chars().chain(['\0']) {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        if !num.is_empty() {
            out.push_str(&format!("{num:0>10}"));
            num.clear();
        }
        if c.is_alphanumeric() || c == ' ' {
            out.push(c);
        }
    }
    out
}
/// One line without anything that a reader or a program could take for more: names of films,
/// addresses and devices come from outside
pub fn one_line(s: &str) -> String {
    let odd = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{2028}'
                    | '\u{2029}'
                    | '\u{200e}'
                    | '\u{200f}'
                    | '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
            )
    };
    s.chars()
        .take(2000)
        .map(|c| if odd(c) { ' ' } else { c })
        .collect()
}
/// A seal that only this server can make. `text` begins with what it is for, so that a seal for one
/// thing is worth nothing for another.
pub fn seal(key: &str, text: &str) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key.as_bytes());
    ring::hmac::sign(&key, text.as_bytes()).as_ref()[..12]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
/// Messages go to standard error. Standard output is only for `signal`.
pub fn log(msg: impl std::fmt::Display) {
    eprintln!("{} {}", &iso(now())[..19], one_line(&msg.to_string()));
}
/// Tells the program that runs this one that there is something to ask for. Nothing else is ever
/// written there, so no text from outside can pass for it.
pub fn signal(what: &str) {
    println!("@{what}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates_go_both_ways() {
        for s in [
            "2017-05-11T22:00:00.0000000Z",
            "1902-07-11T21:50:00.0000000Z",
            "2000-02-29T23:59:59.0000000Z",
            "1970-01-01T00:00:00.0000000Z",
        ] {
            assert_eq!(iso(parse_date(s).unwrap()), s);
        }
        assert_eq!(parse_date("2017-13-01"), None);
        assert_eq!(parse_date("né"), None);
    }
    #[test]
    fn base64() {
        for (text, bytes) in [
            ("", &b""[..]),
            ("Zg==", b"f"),
            ("Zm8=", b"fo"),
            ("Zm9v", b"foo"),
            ("Zm9v\r\nYmFy", b"foobar"),
            ("/+8A", &[0xff, 0xef, 0]),
        ] {
            assert_eq!(from_base64(text.as_bytes()).as_deref(), Some(bytes));
        }
        for bad in [
            "Zg",
            "Zg=",
            "Zg==Zg==",
            "Z===",
            "Zm9*",
            "data:image/png;base64,Zg==",
        ] {
            assert_eq!(from_base64(bad.as_bytes()), None, "{bad}");
        }
    }
    #[test]
    fn ids() {
        assert_eq!(
            norm_id("A52475A0-2b9e-7b9b-dfd6-e3b339dd056a").as_deref(),
            Some("a52475a02b9e7b9bdfd6e3b339dd056a")
        );
        assert_eq!(norm_id("not-a-guid"), None);
        assert_eq!(
            dashed("a52475a02b9e7b9bdfd6e3b339dd056a"),
            "a52475a0-2b9e-7b9b-dfd6-e3b339dd056a"
        );
    }
    #[test]
    fn a_message_is_one_line() {
        assert_eq!(
            one_line("a\nb\r\t\u{1b}[31mc\u{202e}d\u{85}é"),
            "a b   [31mc d é"
        );
        assert_eq!(one_line(&"x".repeat(9000)).len(), 2000);
    }
    #[test]
    fn sorting() {
        assert!(sort_name("Part 2") < sort_name("Part 10"));
        assert_eq!(sort_name("The Kid"), "kid");
    }
}
