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
