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
    fs, io,
    path::{Path, PathBuf},
};

/// Whether this is the folder of a disc's contents
pub fn is_bdmv(dir: &Path) -> bool {
    file(dir).eq_ignore_ascii_case("bdmv")
}

/// Whether `file` is a piece of a disc or a recording of a card, in `BDMV/STREAM`. Its name is a
/// counter, "00000", and says nothing about an episode.
pub fn is_stream(file: &Path) -> bool {
    let mut around = file.ancestors().skip(1);
    let stream = around.next().is_some_and(|d| {
        let name = d.file_name();
        name.is_some_and(|n| n.eq_ignore_ascii_case("stream"))
    });
    stream && around.next().is_some_and(is_bdmv)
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

/// The disc mark that a folder's name ends with, as "Disc 1" of "Film (2019) Disc 1" or "CD2": the
/// name before it, which is empty where the mark is all there is, and the mark as we show it.
/// "D1" counts alone or after a bracket only: "Formula D1" may be the name of a film. "Part 2" is
/// not one, since it may be the second film of two.
pub fn mark(name: &str) -> Option<(&str, String)> {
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
    let number = &rest[rest.len() - length..];
    let number = match number.parse::<u32>() {
        Ok(n) => n.to_string(),
        Err(_) if digits == 0 && length == 1 => number.to_ascii_uppercase(),
        Err(_) => return None,
    };
    rest = rest[..rest.len() - length].trim_end_matches(apart);
    let word = ["disc", "disk", "dvd", "cd", "d"]
        .into_iter()
        .find(|w| rest.ends_with(w))?;
    rest = &rest[..rest.len() - word.len()];
    rest = rest.strip_suffix(['(', '[']).unwrap_or(rest);
    let before = rest.trim_end_matches(apart);
    let bracket = before.ends_with([']', ')', '}']);
    let marked_off = before.is_empty() || bracket || before.len() < rest.len();
    let short = word == "d" && (digits == 0 || !(before.is_empty() || bracket));
    // Only ASCII letters were made small, so the places are those of the name as written
    (marked_off && !short).then(|| (&name[..before.len()], format!("Disc {number}")))
}

/// The name of the disc's folder, if `path` is a stream of a disc. "00800" says nothing to anyone.
pub fn title(path: &Path) -> Option<String> {
    let stream = path.parent()?;
    let bdmv = stream.parent()?;
    let film = ext(path) == "m2ts" && !in_a_cameras_folder(bdmv);
    let folder = (film && file(stream).eq_ignore_ascii_case("stream") && is_bdmv(bdmv))
        .then(|| bdmv.parent())??;
    let name = Some(file(folder)).filter(|name| !name.is_empty())?;
    // "Disc 1" alone says nothing about which film
    match (mark(&name), folder.parent().map(file)) {
        (Some(("", disc)), Some(film)) if !film.is_empty() => Some(format!("{film} - {disc}")),
        _ => Some(name),
    }
}

/// What apps are told a video is, by Jellyfin's names: a stream of a film's disc is "BluRay"
/// and every other video a file. DVD folders and disc images are not listed at all.
pub fn video_type(path: &Path) -> &'static str {
    match title(path) {
        Some(_) => "BluRay",
        None => "VideoFile",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disc_marks() {
        for (name, before, shown) in [
            ("Disc 1", "", "Disc 1"),
            ("CD2", "", "Disc 2"),
            ("D1", "", "Disc 1"),
            ("disk 02", "", "Disc 2"),
            ("DVD b", "", "Disc B"),
            ("Film (2019) Disc 1", "Film (2019)", "Disc 1"),
            ("Film.CD2", "Film", "Disc 2"),
            ("Film - [Disk 10]", "Film", "Disc 10"),
            ("Film (2019) D1", "Film (2019)", "Disc 1"),
            ("Ünd (2001)disc 3", "Ünd (2001)", "Disc 3"),
        ] {
            assert_eq!(mark(name), Some((before, shown.into())), "{name}");
        }
        for name in [
            "Formula D1",
            "Film D",
            "Filmdisc 1",
            "Film 2",
            "Film Disc",
            "Dune Part 2",
            "ABCD 1",
            "Disc 99999999999",
            "1",
            "",
        ] {
            assert_eq!(mark(name), None, "{name}");
        }
    }

    #[test]
    fn a_stream_of_a_films_disc_is_a_blu_ray() {
        let of = |p: &str| video_type(Path::new(p));
        assert_eq!(of("f/Film (2019)/BDMV/STREAM/00800.m2ts"), "BluRay");
        for file in [
            "f/Film.mkv",
            "f/Film.m2ts",
            "f/AVCHD/BDMV/STREAM/1.m2ts",
            "f/Trip/BDMV/STREAM/1.mts",
        ] {
            assert_eq!(of(file), "VideoFile", "{file}");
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
        let second = of("f/Film (2019)/Disc 2/BDMV/STREAM/1.m2ts");
        assert_eq!(second.as_deref(), Some("Film (2019) - Disc 2"));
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
