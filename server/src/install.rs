//! The FFmpeg that this server adds for itself, when an administrator asks for it: what it has to
//! be is compiled into the server, and nothing else is run.
use crate::util::hex;
use ring::digest;
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

/// The build for one kind of computer: where it is and what it has to be. It is published as one
/// gzip file that holds the program alone.
#[derive(Clone, Copy, Debug)]
#[allow(dead_code)] // the address and the gzip file's size and hash: until the download uses them
pub struct Build {
    /// As `std::env::consts` names them: "linux" or "windows", "x86_64" or "aarch64"
    pub os: &'static str,
    pub arch: &'static str,
    /// Names the folder it is put in: digits, letters, dots and dashes
    pub version: &'static str,
    /// The gzip file: an https address that `update::may_ask` allows
    pub url: &'static str,
    /// Size and SHA-256 (64 hex digits) of the gzip file
    pub packed: u64,
    pub packed_sha256: &'static str,
    /// Size and SHA-256 of the program in it
    pub unpacked: u64,
    pub sha256: &'static str,
}

/// There is no build to be had yet, so nothing can be installed
pub static BUILDS: &[Build] = &[];

/// The build for this computer
pub fn ours() -> Option<Build> {
    BUILDS
        .iter()
        .find(|b| (b.os, b.arch) == (std::env::consts::OS, std::env::consts::ARCH))
        .copied()
}

/// Where the build's program is kept, in the add-on's folder
pub fn place(folder: &Path, build: &Build) -> PathBuf {
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    folder.join(build.version).join(name)
}

/// Whether anything was added: each version has a folder of its own
pub fn holds_one(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|all| all.flatten().any(|x| x.path().is_dir()))
}

/// The added FFmpeg, if it is what was installed; or why it is not run. None: nothing was added.
pub fn added(folder: &Path, build: Option<&Build>) -> Option<Result<PathBuf, String>> {
    if !holds_one(folder) {
        return None;
    }
    let Some(build) = build else {
        return Some(Err(
            "this server has no build to compare it with, so it is not used".into(),
        ));
    };
    let program = place(folder, build);
    Some(if !program.is_file() {
        Err("it is from another version of this server; install it again".into())
    } else if is(&program, build.unpacked, build.sha256) {
        Ok(program)
    } else {
        Err(
            "it has been changed since it was installed, so it is not used; install it again"
                .into(),
        )
    })
}

/// Whether the file has this size and this SHA-256
fn is(file: &Path, size: u64, sha256: &str) -> bool {
    let read = || -> std::io::Result<bool> {
        let file = crate::platform::open(file)?;
        if file.metadata()?.len() != size {
            return Ok(false);
        }
        let mut file = file.take(size);
        let mut hash = digest::Context::new(&digest::SHA256);
        let mut buffer = vec![0; 64 << 10];
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                return Ok(hex(hash.finish().as_ref()).eq_ignore_ascii_case(sha256));
            }
            hash.update(&buffer[..n]);
        }
    };
    read().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::random_hex;

    /// SHA-256 of "abc"
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn only_what_was_installed_is_taken() {
        let folder = std::env::temp_dir().join(format!("install-{}", random_hex(6)));
        let build = Build {
            os: "linux",
            arch: "x86_64",
            version: "8.1-1",
            url: "",
            packed: 1,
            packed_sha256: ABC,
            unpacked: 3,
            sha256: ABC,
        };
        assert!(added(&folder, Some(&build)).is_none());
        let program = place(&folder, &build);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        let why = |b| added(&folder, b).unwrap().unwrap_err();
        assert!(why(Some(&build)).contains("another version"));
        fs::write(&program, "abc").unwrap();
        assert_eq!(added(&folder, Some(&build)).unwrap().unwrap(), program);
        assert!(why(None).contains("no build"));
        for changed in ["abd", "abcd", ""] {
            fs::write(&program, changed).unwrap();
            assert!(why(Some(&build)).contains("changed"), "{changed}");
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_table_is_sound() {
        for b in BUILDS {
            assert!(b
                .url
                .starts_with("https://github.com/bee-zed/crabaret/releases/"));
            assert!(!b.version.is_empty() && !b.version.starts_with('.'));
            assert!(b
                .version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)));
            for hash in [b.packed_sha256, b.sha256] {
                assert!(hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()));
            }
            assert!(b.packed > 0 && b.unpacked > 0 && b.unpacked < 1 << 30);
        }
    }
}
