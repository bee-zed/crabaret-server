//! The pictures people give themselves. Each is one file, `people/<user id>/<tag>.<ending>` in the
//! data folder. The tag is new with every upload, so that apps fetch the new picture.
use crate::{platform, store::Store, util::random_hex};
use std::{fs, io, path::PathBuf};

/// The largest picture that is kept
pub const MOST: usize = 5 << 20;

/// The ending for the kind of picture that these bytes begin like, or nothing for anything else.
/// The type that an app declares proves nothing.
pub fn kind(b: &[u8]) -> Option<&'static str> {
    match b {
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, ..] => Some("png"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some("gif"),
        _ => None,
    }
}

/// Somebody's picture
pub struct Portrait {
    pub path: PathBuf,
    pub tag: String,
}

impl Store {
    /// The folder of one person's picture. `user` is the id of an account, never text from a
    /// request.
    fn portrait_folder(&self, user: &str) -> PathBuf {
        self.portraits.join(user)
    }

    pub fn portrait(&self, user: &str) -> Option<Portrait> {
        fs::read_dir(self.portrait_folder(user))
            .ok()?
            .flatten()
            .find_map(|f| {
                let path = f.path();
                // A file that is still being written has another ending
                if !matches!(path.extension()?.to_str()?, "jpg" | "png" | "webp" | "gif") {
                    return None;
                }
                let tag = path.file_stem()?.to_str()?.to_string();
                Some(Portrait { path, tag })
            })
    }

    /// Keeps a new picture in place of the old one. `ending` is what `kind` said. False: there is
    /// no such user (any more).
    pub fn set_portrait(&self, user: &str, ending: &str, picture: &[u8]) -> io::Result<bool> {
        let _one = self.portrait_change.lock().unwrap();
        if self.user(user).is_none() {
            return Ok(false);
        }
        let folder = self.portrait_folder(user);
        fs::create_dir_all(&folder)?;
        let tag = random_hex(16);
        // Written under another name first: a full disk leaves the old picture as it was
        let half = folder.join(format!("{tag}.part"));
        let new = folder.join(format!("{tag}.{ending}"));
        fs::write(&half, picture)?;
        platform::make_private(&half);
        platform::replace(&half, &new)?;
        for old in fs::read_dir(&folder)?.flatten() {
            if old.path() != new {
                fs::remove_file(old.path())?;
            }
        }
        Ok(true)
    }

    pub fn remove_portrait(&self, user: &str) -> io::Result<()> {
        let _one = self.portrait_change.lock().unwrap();
        match fs::remove_dir_all(self.portrait_folder(user)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_are_taken_for_pictures() {
        assert_eq!(kind(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(kind(b"\x89PNG\r\n\x1a\nrest"), Some("png"));
        assert_eq!(kind(b"RIFF\x10\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(kind(b"GIF89a..."), Some("gif"));
        for other in [&b""[..], b"hello", b"<svg></svg>", b"RIFF\x10\0\0\0WAVE"] {
            assert_eq!(kind(other), None);
        }
    }

    #[test]
    fn a_picture_survives_a_restart_and_goes_with_its_owner() {
        let d = std::env::temp_dir().join(format!("portraits-{}", random_hex(8)));
        let s = Store::open(&d).unwrap();
        s.add_user("ana", "", "", "secret", true).unwrap();
        let bo = s.add_user("bo", "", "", "secret", false).unwrap().id;
        assert!(s.portrait(&bo).is_none());
        assert!(s.set_portrait(&bo, "png", b"first").unwrap());
        let first = s.portrait(&bo).unwrap();
        assert!(s.set_portrait(&bo, "gif", b"second").unwrap());
        drop(s);
        let s = Store::open(&d).unwrap();
        let second = s.portrait(&bo).unwrap();
        assert_eq!(fs::read(&second.path).unwrap(), b"second");
        assert_ne!(first.tag, second.tag);
        assert!(!first.path.exists());
        s.delete_user(&bo).unwrap();
        assert!(!second.path.exists() && s.portrait(&bo).is_none());
        // Nothing is kept for somebody who is gone
        assert!(!s.set_portrait(&bo, "png", b"late").unwrap());
        drop(s);
        fs::remove_dir_all(d).unwrap();
    }
}
