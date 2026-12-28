//! Blu-ray discs that were copied to a folder. Such a folder holds BDMV/, whose STREAM folder has
//! the pieces the disc plays. It is one film, as in Jellyfin. We cannot join the pieces, so what
//! plays is the largest of them, which on most discs is the film itself.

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

/// The largest stream in BDMV/STREAM, and of two of one size the first by name. None: no stream.
pub fn main_stream(bdmv: &Path) -> io::Result<Option<PathBuf>> {
    let stream = list(bdmv)?
        .dirs
        .into_iter()
        .find(|d| file(d).eq_ignore_ascii_case("stream"));
    let Some(stream) = stream else {
        return Ok(None);
    };
    // Camcorders call their pieces .mts, discs .m2ts
    Ok(list(&stream)?
        .files
        .into_iter()
        .filter(|f| matches!(ext(f).as_str(), "m2ts" | "mts"))
        .max_by_key(|f| (fs::metadata(f).map_or(0, |m| m.len()), Reverse(f.clone()))))
}

/// The name of the disc's folder, if `path` is a stream of a disc. "00800" says nothing to anyone.
pub fn title(path: &Path) -> Option<String> {
    let stream = path.parent()?;
    let bdmv = stream.parent()?;
    (file(stream).eq_ignore_ascii_case("stream") && is_bdmv(bdmv))
        .then(|| bdmv.parent().map(file))?
        .filter(|name| !name.is_empty())
}
