//! What is noted about the file that was converted, so that pieces of a film that was replaced
//! are not played. A whole film is never read for this.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

/// The size of each of the three parts that are compared
const PART: u64 = 64 << 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    pub size: u64,
    /// When the file was last changed, in ticks
    pub modified: i64,
    /// A hash of the start, the middle and the end of the file
    pub parts: String,
}
impl Facts {
    /// Looks at a file. `known`: what was noted before. With the same size and time of change the
    /// file is trusted to be the same one, and not read at all.
    pub fn read(path: &Path, known: Option<&Facts>) -> io::Result<Facts> {
        let m = fs::metadata(path)?;
        let (size, modified) = (
            m.len(),
            m.modified().map(crate::util::to_ticks).unwrap_or(0),
        );
        match known {
            Some(k) if k.size == size && k.modified == modified => Ok(k.clone()),
            _ => Ok(Facts {
                size,
                modified,
                parts: parts(path, size)?,
            }),
        }
    }
    /// Whether this is still the file that `old` was noted about
    pub fn same_file(&self, old: &Facts) -> bool {
        self.size == old.size && (self.modified == old.modified || self.parts == old.parts)
    }
}

/// The hash of three small parts of a file
fn parts(path: &Path, size: u64) -> io::Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let last = size.saturating_sub(PART);
    for from in [0, last / 2, last] {
        let mut part = vec![];
        file.seek(SeekFrom::Start(from))?;
        (&mut file).take(PART).read_to_end(&mut part)?;
        hash.update(&part);
    }
    Ok(hash
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}
