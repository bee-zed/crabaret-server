//! Which season a folder is, read as Jellyfin reads it (SeasonPathParser.cs): "Season 2",
//! "Staffel 2", "2. Staffel", "Temporada 2", "Show S02", "Show Season 2" in the folder of Show,
//! "Specials" and more.

use crate::library::title_year;

/// The words for "season" that Jellyfin knows
const WORDS: &[&str] = &[
    "시즌",
    "シーズン",
    "сезон",
    "season",
    "sæson",
    "saison",
    "staffel",
    "series",
    "stagione",
    "säsong",
    "seizoen",
    "seasong",
    "sezon",
    "sezona",
    "sezóna",
    "sezonul",
    "série",
    "séria",
    "serie",
    "seria",
    "temporada",
    "kausi",
];

/// The season of the folder `name` inside the series folder called `series`
pub fn number(name: &str, series: &str) -> Option<i64> {
    // "Show Season 2" in the folder "Show (2010)": Jellyfin looks for the whole name of the series
    // folder, finds no season, and puts both "Show Season 1" and "Show Season 2" in season 1
    let without_year = || as_jellyfin(name, &title_year(series).0);
    as_jellyfin(name, series)
        .or_else(without_year)
        .or_else(|| as_before(name))
}

/// Without signs between, and without the series' name: "Show - Season 2" is "season2"
fn bare(name: &str, series: &str) -> String {
    let clean = |s: &str| s.to_lowercase().replace([' ', '.', '_', '-', '[', ']'], "");
    let left = clean(name);
    match clean(series) {
        series if series.is_empty() => left,
        series => left.replace(&series, ""),
    }
}

/// As Jellyfin alone reads it
pub fn as_jellyfin(name: &str, series: &str) -> Option<i64> {
    if let Some(n) = s_and_number(name) {
        return Some(n);
    }
    let left = bare(name, series);
    if left == "specials" || left == "extras" {
        return Some(0);
    }
    if let Ok(n) = left.trim().parse::<i32>() {
        return Some(n.into());
    }
    number_then_word(left.trim_start()).or_else(|| word_then_number(left.trim_start()))
}

/// Whether the folder `name` inside `series` is a season's for Jellyfin in a mixed library, where
/// it is what makes a series of the folder around it: there "Specials", "Extras" and a number
/// alone say nothing, so the name has "S02" or a word for "season" in it (SeasonPathParser.cs,
/// with neither special names nor numbers allowed).
pub fn in_mixed(name: &str, series: &str) -> bool {
    let left = bare(name, series);
    let left = left.trim_start();
    // The word must be left when the series' name is gone: "World Series 1" in "World Series" is
    // a number alone
    s_and_number(name).is_some()
        || number_then_word(left)
            .or_else(|| word_then_number(left))
            .is_some()
}

/// "S02" as a part of its own in the name: "Show S02", "Show.S02.1080p"
fn s_and_number(name: &str) -> Option<i64> {
    let c: Vec<char> = name.chars().collect();
    (0..c.len()).find_map(|i| {
        if !matches!(c[i], 's' | 'S') || i > 0 && c[i - 1].is_ascii_alphanumeric() {
            return None;
        }
        let digits: String = c[i + 1..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        let after = c.get(i + 1 + digits.len());
        let ends =
            after.is_none_or(|&a| matches!(a, '.' | '_' | '-' | '[' | ']') || a.is_whitespace());
        (digits.len() <= 4 && ends)
            .then(|| digits.parse().ok())
            .flatten()
    })
}

/// Whether "e05" follows: then the number is an episode's, not a season's
fn before_an_episode(rest: &str) -> bool {
    rest.trim_start()
        .strip_prefix('e')
        .is_some_and(|r| r.trim_start().starts_with(|c: char| c.is_ascii_digit()))
}

/// "2season", "3rdseason": what is left of "2nd Season" or "3.Staffel"
fn number_then_word(s: &str) -> Option<i64> {
    let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (number, mut rest) = s.split_at(digits);
    // The endings are taken off one at a time: "stagione" begins with "st" itself
    loop {
        let word_follows = WORDS.iter().any(|w| rest.trim_start().starts_with(w));
        if word_follows && !before_an_episode(rest) {
            return number.parse::<i32>().ok().map(i64::from);
        }
        rest = ["st", "nd", "rd", "th"]
            .iter()
            .find_map(|e| rest.strip_prefix(e))?;
    }
}

/// "season2", "staffel7(2016)", "season011080p"
fn word_then_number(s: &str) -> Option<i64> {
    WORDS.iter().find_map(|word| {
        let rest = s.strip_prefix(word)?.trim_start();
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        // The shortest number that something else than a digit follows, or a size such as 1080p
        (1..=digits).find_map(|n| {
            let (number, after) = rest.split_at(n);
            let size = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
            let ends = size == 0 || (3..=4).contains(&size) && after[size..].starts_with('p');
            if !ends || before_an_episode(after) {
                return None;
            }
            number.parse::<i32>().ok().map(i64::from)
        })
    })
}

/// What we took for a season before Jellyfin's rules: a number at the start, or after "s" or a
/// word. Kept for the names in which Jellyfin finds nothing, such as "2 - The Return", so that no
/// season that was here is lost.
pub fn as_before(name: &str) -> Option<i64> {
    let l = name.trim().to_lowercase();
    // Jellyfin takes the series' name out of the folder's: "Specials" of a series called "A" is
    // "specils" there
    if l == "specials" {
        return Some(0);
    }
    let t = ["season", "staffel", "saison", "series", "s"]
        .iter()
        .find_map(|p| l.strip_prefix(p))
        .unwrap_or(&l);
    t.trim()
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .filter(|x| !x.is_empty() && x.len() < 5)
        .and_then(|x| x.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_makes_a_series_in_a_mixed_library() {
        for name in [
            "Season 1",
            "season01",
            "2. Staffel",
            "3rd Season",
            "S02",
            "Show S02",
            "Show - Season 2",
        ] {
            assert!(in_mixed(name, "Show"), "{name}");
        }
        for name in [
            "Specials",
            "Extras",
            "2019",
            "1",
            "Disc 1",
            "Season",
            "Part 2",
            "S01E02",
            "The Series",
        ] {
            assert!(!in_mixed(name, "Show"), "{name}");
        }
        assert!(!in_mixed("World Series 1", "World Series"));
    }

    /// The cases of Jellyfin's SeasonPathParserTests: series folder, folder, season
    #[test]
    fn as_jellyfin_reads_them() {
        for word in [
            "Season",
            "SEASON",
            "Staffel",
            "STAFFEL",
            "Stagione",
            "STAGIONE",
            "sæson",
            "SÆSON",
            "Temporada",
            "TEMPORADA",
            "series",
            "SERIES",
            "Kausi",
            "KAUSI",
            "Säsong",
            "SÄSONG",
            "Seizoen",
            "SEIZOEN",
            "Seasong",
            "SEASONG",
            "Sezon",
            "SEZON",
            "sezona",
            "SEZONA",
            "sezóna",
            "SEZÓNA",
            "Sezonul",
            "SEZONUL",
            "시즌",
            "シーズン",
            "сезон",
            "Сезон",
            "СЕЗОН",
            "série",
            "séria",
            "serie",
            "seria",
            "Saison",
        ] {
            assert_eq!(
                as_jellyfin(&format!("{word} 1"), "Drive"),
                Some(1),
                "{word}"
            );
        }
        for (series, name, season) in [
            ("Drive", "Season 10", Some(10)),
            ("Drive", "Season 100", Some(100)),
            ("Drive", "s1", Some(1)),
            ("Drive", "S1", Some(1)),
            ("Drive", "Season 02", Some(2)),
            ("Seinfeld", "S02", Some(2)),
            ("Seinfeld", "2", Some(2)),
            ("Drive", "Seinfeld Season 2", None),
            ("Seinfeld", "Seinfeld Season 2", Some(2)),
            ("Drive", "Season 2009", Some(2009)),
            ("Drive", "Season1", Some(1)),
            (
                "The Wonder Years",
                "The.Wonder.Years.S04.PDTV.x264-JCH",
                Some(4),
            ),
            (
                "The Wonder Years",
                "[The.Wonder.Years.S04.1080p.PDTV.x264-JCH]",
                Some(4),
            ),
            (
                "The Wonder Years",
                "The.Wonder.Years [S04][1080p.PDTV.x264-JCH]",
                Some(4),
            ),
            (
                "The Wonder Years",
                "The Wonder Years Season 01 1080p",
                Some(1),
            ),
            ("Drive", "Season 7 (2016)", Some(7)),
            ("Drive", "Staffel 7 (2016)", Some(7)),
            ("Drive", "Stagione 7 (2016)", Some(7)),
            ("Stargate SG-1", "Season 1", Some(1)),
            ("Stargate SG-1", "Stargate SG-1 Season 1", Some(1)),
            ("Drive", "Season (8)", None),
            ("Drive", "3.Staffel", Some(3)),
            ("Drive", "2nd Season", Some(2)),
            ("Drive", "2 Stagione", Some(2)),
            ("Drive", "s06e05", None),
            (
                "Drive",
                "The.Legend.of.Condor.Heroes.2017.V2.web-dl.1080p.h264.aac-hdctv",
                None,
            ),
            ("Drive", "extras", Some(0)),
            ("Drive", "EXTRAS", Some(0)),
            ("Drive", "specials", Some(0)),
            ("Drive", "SPECIALS", Some(0)),
            ("Drive", "Episode 1 Season 2", None),
            ("Drive", "Episode 1 SEASON 2", None),
            (
                "Devyn Johnston",
                "2024-01-24 4070 Ti SUPER in under 7 minutes",
                None,
            ),
            ("Devyn Johnston", "2025-01-28 5090 vs 2 SFF Cases", None),
            ("Drive", "202401244070", None),
            ("Drive", "Drive.S01.2160p.WEB-DL.DDP5.1.H.265-XXXX", Some(1)),
            ("My Collection", "Video A_BV1ERCpY2Es4", None),
            ("Show", "Season 2 (2011)", Some(2)),
            ("Show", "Show S02", Some(2)),
            ("Show", "S02 Behind", Some(2)),
            ("Show", "Show - Temporada 3", Some(3)),
        ] {
            assert_eq!(as_jellyfin(name, series), season, "{series}/{name}");
        }
    }

    #[test]
    fn what_was_a_season_before_still_is_one() {
        for (name, season) in [("2 - The Return", 2), ("s 3", 3), ("Season 4 extra", 4)] {
            assert_eq!(number(name, "Show"), Some(season), "{name}");
        }
        assert_eq!(number("Bonus", "Show"), None);
        assert_eq!(number("Specials", "A"), Some(0));
        assert_eq!(as_jellyfin("Show Season 2", "Show (2010)"), None);
        assert_eq!(number("Show Season 2", "Show (2010)"), Some(2));
    }
}
