//! What the manager does with files. Nothing else in the program touches the cache folder.
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

/// Writes a piece under a temporary name and renames it when it is whole, so that a half-written
/// file can never be taken for a piece. It reaches the storage before it gets its name: otherwise a
/// power cut could leave an empty file that looks like a piece.
pub fn write(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let part = folder.join(format!(".{name}.part"));
    let written = || {
        let mut file = fs::File::create(&part)?;
        file.write_all(bytes)?;
        file.sync_data()?;
        drop(file);
        fs::rename(&part, folder.join(name))
    };
    written().inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

/// The pieces in a group's folder, with their sizes. Half-written files are deleted on the way, as
/// nothing is being written while the manager looks.
pub fn list(folder: &Path) -> Vec<(String, u64)> {
    let mut pieces = vec![];
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && name.ends_with(".part") {
            let _ = fs::remove_file(entry.path());
            continue;
        }
        if let Ok(m) = entry.metadata() {
            if m.is_file() {
                pieces.push((name, m.len()))
            }
        }
    }
    pieces
}

/// Removes a group's folder and all in it. A folder that is not there is removed already.
pub fn remove(folder: &Path) -> bool {
    match fs::remove_dir_all(folder) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => {
            crate::util::log(format!("the cache cannot delete a folder: {e}"));
            false
        }
    }
}
