//! What a file says about itself in MP4/MOV and Matroska tags: when it was made or released, and
//! whose music it is. Read as Jellyfin reads what ffprobe reports (ProbeResultNormalizer.cs). The
//! title tag is not used.
use crate::util::{parse_date, TICKS};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tags {
    /// When the file was made, as its container says
    pub created: Option<i64>,
    /// The day of release, from a tag
    pub date: Option<i64>,
    /// A tag that names a year alone
    pub year: Option<i64>,
    pub artists: Vec<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
}

/// Names of tags in small letters, with what they say
pub type Words = HashMap<String, String>;

/// What a value may hold. Nothing real comes near it.
const LONGEST: usize = 1000;
const ARTISTS: usize = 50;
/// Names that hold a sign which otherwise stands between two names
const ONE_NAME: &[&str] = &["AC/DC", "K/DA", "Au/Ra", "22/7", "+/-"];

/// A value as it is kept: no longer than `LONGEST` signs
pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.len().min(4 * LONGEST)])
        .trim_matches('\0')
        .chars()
        .take(LONGEST)
        .collect()
}

impl Tags {
    pub fn is_empty(&self) -> bool {
        *self == Tags::default()
    }
    /// `created` is in seconds since 1970
    pub fn read(words: &Words, created: Option<i64>) -> Tags {
        let word = |k: &str| words.get(k).map(|v| v.trim()).filter(|v| !v.is_empty());
        let artists = match word("artists") {
            Some(all) => names(all, &['/', ';'], false),
            None => word("artist")
                .map(|a| names(a, &['/', ';', '|', '\\'], true))
                .unwrap_or_default(),
        };
        Tags {
            // Years 1601 to 9999, far around anything real
            created: created
                .filter(|s| (-11_644_473_600..=253_402_300_799).contains(s))
                .map(|s| s * TICKS),
            // The first that reads as a date. Jellyfin does not read DATE_RECORDED; it comes
            // last here.
            date: [
                "originaldate",
                "retaildate",
                "retail date",
                "retail_date",
                "date_released",
                "date",
                "date_recorded",
            ]
            .iter()
            .find_map(|k| date(word(k)?)),
            year: word("date")
                .and_then(|y| y.parse().ok())
                .filter(|y| (1..=9999).contains(y)),
            artists,
            album_artist: ["albumartist", "album artist", "album_artist"]
                .iter()
                .find_map(|k| word(k))
                .map(String::from),
            album: word("album").map(String::from),
        }
    }
}

/// "2015", "2015-03", "2015-03-01", with or without a time and a time zone. Without a zone it is
/// taken as UTC.
fn date(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let digits = |from: usize, to: usize| {
        b.get(from..to)
            .is_some_and(|x| x.iter().all(u8::is_ascii_digit))
    };
    let sign = |at: usize| matches!(b.get(at), Some(b'-' | b'/' | b'.' | b':'));
    if !digits(0, 4) {
        return None;
    }
    let year = &s[..4];
    if b.len() == 4 {
        return parse_date(&format!("{year}-01-01"));
    }
    if !sign(4) || !digits(5, 7) {
        return None;
    }
    if b.len() == 7 {
        return parse_date(&format!("{s}-01"));
    }
    if !sign(7) || !digits(8, 10) || b.get(10).is_some_and(|c| !matches!(c, b'T' | b' ')) {
        return None;
    }
    let at = parse_date(s)?;
    // "+02:00" or "-0530" after the time
    let zone = s
        .get(11..)
        .and_then(|t| Some(&t[t.find(['+', '-'])?..]))
        .and_then(|z| {
            let d: String = z[1..].chars().filter(char::is_ascii_digit).collect();
            let n: i64 = d.get(..4)?.parse().ok()?;
            let off = (n / 100 * 3600 + n % 100 * 60) * TICKS;
            Some(if z.starts_with('-') { -off } else { off })
        })
        .unwrap_or(0);
    Some(at - zone)
}

/// Stands where something was taken out of a tag. No tag holds it: a NUL ends a text there.
const CUT: char = '\0';

/// The names in a tag that may hold several, each once
fn names(all: &str, between: &[char], featuring: bool) -> Vec<String> {
    let mut left = all.replace(CUT, "");
    let mut found: Vec<String> = vec![];
    if featuring {
        for word in [" featuring ", " feat. "] {
            left = replace(&left, word, "\0").0;
        }
    }
    for name in ONE_NAME {
        let (rest, was) = replace(&left, name, "\0");
        if was {
            found.push(name.to_string());
            left = rest
        }
    }
    found.extend(
        left.split(|c| c == CUT || between.contains(&c))
            .map(|n| n.trim().to_string()),
    );
    let mut seen = std::collections::HashSet::new();
    found.retain(|n| !n.is_empty() && seen.insert(n.to_lowercase()));
    found.truncate(ARTISTS);
    found
}

/// `what`, which is plain ASCII, replaced in any mix of small and capital letters
fn replace(s: &str, what: &str, with: &str) -> (String, bool) {
    // Changing the case of ASCII letters only keeps every sign where it is
    let (low, what) = (s.to_ascii_lowercase(), what.to_ascii_lowercase());
    let (mut out, mut at, mut was) = (String::new(), 0, false);
    for (i, _) in low.match_indices(&what) {
        out.push_str(&s[at..i]);
        out.push_str(with);
        (at, was) = (i + what.len(), true);
    }
    out.push_str(&s[at..]);
    (out, was)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::iso;

    fn read(words: &[(&str, &str)]) -> Tags {
        let words = words
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Tags::read(&words, None)
    }
    fn day(t: Option<i64>) -> String {
        t.map(|t| iso(t)[..19].to_string()).unwrap_or_default()
    }

    #[test]
    fn which_date_and_year_count() {
        let t = read(&[("date", "2015")]);
        assert_eq!(
            (day(t.date).as_str(), t.year),
            ("2015-01-01T00:00:00", Some(2015))
        );
        let t = read(&[("date", "2015-03-02"), ("date_released", "2012-05-06")]);
        assert_eq!(
            (day(t.date).as_str(), t.year),
            ("2012-05-06T00:00:00", None)
        );
        let t = read(&[("date_recorded", "2011-01-02"), ("date", "not a date")]);
        assert_eq!(day(t.date), "2011-01-02T00:00:00");
        for (said, want) in [
            ("2015-03", "2015-03-01T00:00:00"),
            ("2015-03-02T10:30:00Z", "2015-03-02T10:30:00"),
            ("2015-03-02 10:30:00+02:00", "2015-03-02T08:30:00"),
            ("2015-03-02T23:30:00-0100", "2015-03-03T00:30:00"),
            ("20150302", ""),
            ("2015x03y02", ""),
            ("March 2015", ""),
            ("", ""),
            ("2015-13-01", ""),
            ("2015-é", ""),
        ] {
            assert_eq!(day(date(said)), want, "{said}");
        }
    }

    #[test]
    fn artists_are_split_as_in_jellyfin() {
        let of = |k: &str, v: &str| read(&[(k, v)]).artists;
        assert_eq!(of("artist", "A; B/C|D\\E"), ["A", "B", "C", "D", "E"]);
        assert_eq!(of("artist", "A Feat. B featuring C"), ["A", "B", "C"]);
        assert_eq!(of("artist", "A, B & C"), ["A, B & C"]);
        assert_eq!(of("artist", "ac/dc; X; x"), ["AC/DC", "X"]);
        assert_eq!(of("artists", "AC/DC"), ["AC/DC"]);
        assert_eq!(of("artists", "AC/DC;X"), ["AC/DC", "X"]);
        // The tag that is made for several is split at fewer signs, and wins
        let t = read(&[("artists", "A feat. B;C|D"), ("artist", "Not")]);
        assert_eq!(t.artists, ["A feat. B", "C|D"]);
        assert_eq!(of("artist", " ; "), Vec::<String>::new());
        assert_eq!(of("artist", &"a;".repeat(5000)), ["a"]);
    }

    #[test]
    fn huge_and_odd_values_are_cut_or_left_out() {
        assert_eq!(text(&vec![b'a'; 5 << 20]).len(), LONGEST);
        assert_eq!(text("é".repeat(3000).as_bytes()).chars().count(), LONGEST);
        assert!(Tags::read(&Words::new(), Some(i64::MAX)).is_empty());
        assert_eq!(
            day(Tags::read(&Words::new(), Some(1_563_100_200)).created),
            "2019-07-14T10:30:00"
        );
        let t = read(&[("album", "  "), ("album_artist", " B ")]);
        assert_eq!((t.album, t.album_artist.as_deref()), (None, Some("B")));
    }
}
