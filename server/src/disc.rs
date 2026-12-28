//! Folders with BDMV/ in them, whose STREAM folder has the pieces. Two things look like that.
//!
//! A Blu-ray that was copied to a folder is one film, as in Jellyfin. We cannot join the pieces,
//! so what plays is the largest of them, which on most discs is the film itself.
//!
//! A camcorder's card (AVCHD) has the same folders, but each stream on it is a recording of its
//! own: somebody's home videos. Every one of them is listed. Jellyfin takes such a card for a disc
//! too; we knowingly differ, since a person would lose all but one of their recordings.

use crate::library::{ext, file, list};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

/// Whether this is the folder of a disc's contents
pub fn is_bdmv(dir: &Path) -> bool {
    file(dir).eq_ignore_ascii_case("bdmv")
}

/// What a BDMV folder is
#[derive(Debug, PartialEq, Eq)]
pub enum Disc {
    /// A film's disc, with the stream that stands for it
    Film(PathBuf),
    /// A camcorder's card, with the folder of its recordings
    Camera(PathBuf),
}

/// A camcorder keeps its BDMV folder in AVCHD, which on the card itself lies in PRIVATE
fn in_a_cameras_folder(bdmv: &Path) -> bool {
    bdmv.parent()
        .is_some_and(|p| file(p).eq_ignore_ascii_case("avchd"))
}

/// What BDMV/STREAM holds. A camcorder's is told by the folder it lies in, or by its streams:
/// camcorders write .mts, film discs .m2ts. A film's disc gives its largest stream, and of two of
/// one size the first by name. None: no stream.
pub fn read(bdmv: &Path) -> io::Result<Option<Disc>> {
    let stream = list(bdmv)?
        .dirs
        .into_iter()
        .find(|d| file(d).eq_ignore_ascii_case("stream"));
    let Some(stream) = stream else {
        return Ok(None);
    };
    let files = list(&stream)?.files;
    if in_a_cameras_folder(bdmv) || files.iter().any(|f| ext(f) == "mts") {
        return Ok(Some(Disc::Camera(stream)));
    }
    Ok(files
        .into_iter()
        .filter(|f| ext(f) == "m2ts")
        .max_by_key(|f| (fs::metadata(f).map_or(0, |m| m.len()), Reverse(f.clone())))
        .map(Disc::Film))
}

/// What the name of one disc of several says: the name they share, the word for a part, and its
/// number or letter. "Film (2019) Disc 2" is ("Film (2019)", "disc", "2"). As in Jellyfin's
/// stacking rules, something has to stand before the word, so a bare "Disc 2" is no such part.
fn part(name: &str) -> Option<(&str, &'static str, String)> {
    let low = name.to_ascii_lowercase();
    let apart = [' ', '_', '.', '-'];
    let mut rest = low.strip_suffix([')', ']']).unwrap_or(&low);
    // A number, or one letter from a to d
    let digits = rest.len() - rest.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let length = if digits > 0 {
        digits
    } else {
        usize::from(rest.ends_with(['a', 'b', 'c', 'd']))
    };
    if length == 0 {
        return None;
    }
    let number = rest[rest.len() - length..].to_string();
    rest = rest[..rest.len() - length].trim_end_matches(apart);
    let word = ["cd", "dvd", "part", "pt", "disc", "disk"]
        .into_iter()
        .find(|w| rest.ends_with(w))?;
    rest = &rest[..rest.len() - word.len()];
    rest = rest.strip_suffix(['(', '[']).unwrap_or(rest);
    let shared = rest.trim_end_matches(apart);
    let marked_off = shared.len() < rest.len() || shared.ends_with([']', ')', '}']);
    // Only ASCII letters were made small, so the places are those of the name as written
    marked_off.then(|| (&name[..shared.len()], word, number))
}

/// What discs of one film have in common: the shared name, the word, and whether they are counted
/// in numbers. With each, the numbers and folders found.
type Parts<'a> = BTreeMap<(String, &'static str, bool), Vec<(String, &'a PathBuf)>>;

/// A film on several discs, each in its own folder among `dirs`: the name they share and the
/// folder of the first one. As in Jellyfin, only where the names make exactly one such film.
pub fn several(dirs: &[PathBuf]) -> Option<(String, PathBuf)> {
    let mut films = Parts::new();
    for d in dirs {
        let name = file(d);
        let Some((shared, word, number)) = part(&name) else {
            continue;
        };
        let digits = number.starts_with(|c: char| c.is_ascii_digit());
        let parts = films.entry((shared.into(), word, digits)).or_default();
        if !parts.iter().any(|p| p.0 == number) {
            parts.push((number, d))
        }
    }
    films.retain(|_, parts| parts.len() > 1);
    if films.len() != 1 {
        return None;
    }
    let ((shared, ..), parts) = films.pop_first()?;
    let is_disc = |d: &Path| {
        let inside = list(d).ok()?.dirs;
        let bdmv = inside.into_iter().find(|x| is_bdmv(x))?;
        read(&bdmv).ok()?
    };
    let mut discs = parts.iter().filter(|p| is_disc(p.1).is_some());
    let first = discs.next()?.1.clone();
    discs.next().map(|_| (shared, first))
}

/// The name of the disc's folder, if `path` is a stream of a disc. "00800" says nothing to anyone.
pub fn title(path: &Path) -> Option<String> {
    let stream = path.parent()?;
    let bdmv = stream.parent()?;
    let film = ext(path) == "m2ts" && !in_a_cameras_folder(bdmv);
    (film && file(stream).eq_ignore_ascii_case("stream") && is_bdmv(bdmv))
        .then(|| bdmv.parent().map(file))?
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_film_are_told_by_their_names() {
        for (name, shared, word, number) in [
            ("Film (2019) Disc 1", "Film (2019)", "disc", "1"),
            ("Film.CD2", "Film", "cd", "2"),
            ("Film - [Part 10]", "Film", "part", "10"),
            ("Film (2019)disk b", "Film (2019)", "disk", "b"),
        ] {
            assert_eq!(part(name), Some((shared, word, number.into())), "{name}");
        }
        for name in [
            "Disc 1",
            "CD2",
            "Filmdisc 1",
            "Film 2",
            "Film Disc",
            "Ünd 1",
        ] {
            assert_eq!(part(name), None, "{name}");
        }
    }

    #[test]
    fn a_stream_is_called_after_the_folder_of_its_disc() {
        let of = |p: &str| title(Path::new(p));
        assert_eq!(
            of("f/Film (2019)/BDMV/STREAM/00800.m2ts").as_deref(),
            Some("Film (2019)")
        );
        assert_eq!(of("f/Old/bdmv/stream/1.M2TS").as_deref(), Some("Old"));
        // A camcorder's recordings are called by their own names
        let camera = ["f/AVCHD/BDMV/STREAM/1.m2ts", "f/Trip/BDMV/STREAM/1.mts"];
        for other in ["f/Film.m2ts", "f/STREAM/1.m2ts", "f/BDMV/1.m2ts"]
            .into_iter()
            .chain(camera)
        {
            assert_eq!(of(other), None, "{other}");
        }
    }
}
