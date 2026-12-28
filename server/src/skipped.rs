//! Files and folders that are never part of a library: recycle bins, what a NAS keeps for itself,
//! and samples. The names are those that Jellyfin always leaves out, in IgnorePatterns.cs.
//! Without this, a film that somebody deleted on Windows or on a NAS comes back from the bin.

/// Whole names, in small letters. Names that begin with a dot are not here: a scan leaves out all
/// of those anyway.
const NAMES: &[&str] = &[
    // Recycle bins of Windows, Synology and QNAP
    "$recycle.bin",
    "#recycle",
    "@recycle",
    // What systems and NAS boxes keep for themselves
    "system volume information",
    "lost+found",
    "@eadir",
    "eadir",
    // Recordings that Windows Media Center is still writing
    "temprec",
    "tempsbe",
    // PlayStation 3
    "ps3_update",
    "ps3_vprm",
    // Extra pictures, subtitles and other things that media programs put beside films
    "metadata",
    "extrafanart",
    "extrathumbs",
    "subs",
    "small.jpg",
    "albumart.jpg",
    "thumbs.db",
    // Folders that hold samples alone. "minta" is the Hungarian word.
    "sample",
    "minta",
];
/// How the names of some others end
const ENDINGS: &[&str] = &[".trickplay", ".bts", ".sync"];

/// Whether a scan leaves this file or folder out, whatever is in it. Capitals do not matter.
pub fn skipped(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    NAMES.contains(&n.as_str())
        || ENDINGS.iter().any(|e| n.ends_with(e))
        || ["sample", "minta"].iter().any(|w| is_sample(&n, w))
}

/// Whether the name marks a sample: "sample.mkv" or "Film.sample.mkv". The word has to be the whole
/// name or stand between two dots just before the ending, so "Sample People (2000).mkv" and a
/// folder "Samples of Life" are films like any other.
fn is_sample(name: &str, word: &str) -> bool {
    // What may follow the word: a dot and one to five characters
    let ending = |rest: &str| {
        rest.strip_prefix('.')
            .is_some_and(|e| (1..=5).contains(&e.chars().count()))
    };
    let whole = name.strip_prefix(word).is_some_and(ending);
    let marked = name
        .rfind(&format!(".{word}."))
        .is_some_and(|at| ending(&name[at + 1 + word.len()..]));
    whole || marked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_left_out() {
        for name in NAMES {
            assert!(skipped(name), "{name}");
            assert!(skipped(&name.to_uppercase()), "{name} in capitals");
        }
        for name in [
            "$RECYCLE.BIN",
            "@Recycle",
            "System Volume Information",
            "@eaDir",
            "TempSBE",
            "Film.trickplay",
            "a.bts",
            "a.SYNC",
            "sample.mkv",
            "Sample.webm",
            "sample.m",
            "sample.abcde",
            "sample.a.mkv",
            // Jellyfin leaves this out too: four characters after "sample."
            "Sample.2012",
            "Film.sample.mkv",
            "Film (2000).SAMPLE.mp4",
            "minta.mkv",
            "Film.minta.avi",
        ] {
            assert!(skipped(name), "{name}");
        }
    }

    #[test]
    fn what_stays() {
        for name in [
            "Sample People (2000).mkv",
            "Samples of Life",
            "The Sample (2001).mkv",
            "Sample.This.2012.mkv",
            "Film.sample (2000).mkv",
            "Film sample.mkv",
            "Mintaka.mkv",
            "sample.",
            "sample.abcdef",
            "Metadata (2011).mkv",
            "Metadata Inc",
            "My Subs",
            "Subsidence.mkv",
            "Recycle Bin (2014).mkv",
            "$Recycle.Bin.Story.mkv",
            "Lost and Found",
            "eaDir2",
            "small.mkv",
            "albumart.png",
            "trickplay",
            "Extras",
        ] {
            assert!(!skipped(name), "{name}");
        }
    }
}
