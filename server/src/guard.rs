//! Which file is being read just now, so that a file that brings the server down (no memory left,
//! for example) can be left alone the next time. The note goes away as soon as the file is read. It
//! is written into a small file without waiting for the disk: the system keeps it when this program
//! dies, and only that matters. When the whole device goes off, nobody can tell what the reason
//! was.
use crate::{platform, util::*};
use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

/// So often the server must have died while reading a file before the file is left alone
pub const TWICE: u32 = 2;
/// And so long it is left alone. Then it gets one more try.
const REST: i64 = 7 * 24 * 3600 * TICKS;

/// Path -> for which state of the file, how often, and when last
pub type Marks = HashMap<String, (String, u32, i64)>;
/// Since when the device is on: a name for this start, where the system has one, and the seconds
/// since
type Start = (String, u64);

enum Note {
    Closed,
    Open(fs::File),
    Stopped,
}
pub struct Reading {
    place: PathBuf,
    note: Mutex<Note>,
    again: AtomicBool,
}
impl Reading {
    pub fn new(dir: &Path) -> Self {
        Self {
            place: dir.join("reading"),
            note: Mutex::new(Note::Closed),
            again: AtomicBool::new(false),
        }
    }
    fn put(&self, text: &str) {
        let mut n = self.note.lock().unwrap_or_else(|e| e.into_inner());
        if let Note::Closed = *n {
            if let Ok(f) = fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&self.place)
            {
                platform::make_private(&self.place);
                *n = Note::Open(f)
            }
        }
        // One write, so that the note is there as a whole or not at all. What is left of a longer
        // one comes after the end of the line.
        if let Note::Open(f) = &mut *n {
            let _ = f.rewind().and_then(|_| f.write_all(text.as_bytes()));
        }
    }
    pub fn begin(&self, path: &str, stamp: &str) {
        self.put(&format!("{}\n", serde_json::json!([path, stamp, start()])))
    }
    pub fn end(&self) {
        self.put("\n")
    }
    /// The server ends in good order, perhaps in the middle of a file. Nothing is noted after this.
    pub fn stop(&self) {
        self.end();
        *self.note.lock().unwrap_or_else(|e| e.into_inner()) = Note::Stopped;
    }
    /// Somebody asks to look at everything again
    pub fn try_all(&self) {
        self.again.store(true, Ordering::SeqCst)
    }
    /// The file that was being read when the server died, once
    fn died(&self) -> Option<(String, String)> {
        let mut b = vec![];
        fs::File::open(&self.place)
            .ok()?
            .take(64 << 10)
            .read_to_end(&mut b)
            .ok()?;
        self.end();
        let (path, stamp, then) =
            serde_json::from_slice::<(String, String, Start)>(b.split(|b| *b == b'\n').next()?)
                .ok()?;
        same(&then, &start()).then_some((path, stamp))
    }
    /// The marks as they hold for the next scan. Also: the files that are left alone from now on.
    pub fn marks(&self, mut m: Marks, t: i64) -> (Marks, Vec<String>) {
        let again = self.again.swap(false, Ordering::SeqCst);
        // One try is enough to find out that nothing has changed. A time that is still to come is
        // from a clock that was wrong.
        for h in m
            .values_mut()
            .filter(|h| again || t - h.2 > REST || h.2 > t)
        {
            *h = (std::mem::take(&mut h.0), h.1.min(TWICE - 1), t)
        }
        let mut new = vec![];
        if let Some((path, stamp)) = self.died() {
            let n = m.get(&path).filter(|h| h.0 == stamp).map_or(0, |h| h.1) + 1;
            if n == TWICE {
                new.push(path.clone())
            }
            m.insert(path, (stamp, n, t));
        }
        (m, new)
    }
}
fn start() -> Start {
    (platform::this_start(), platform::uptime() / 1000)
}
/// Whether the device has been on all the time between the two
fn same(then: &Start, now: &Start) -> bool {
    then.0 == now.0 && then.1 <= now.1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_file_is_blamed_only_when_the_program_died_in_it() {
        let d = std::env::temp_dir().join(format!("guard-{}", random_hex(8)));
        fs::create_dir_all(&d).unwrap();
        let new = || Reading::new(&d);
        let day = 24 * 3600 * TICKS;
        // Read to the end, or stopped in good order
        let r = new();
        r.begin("/a long name", "1");
        r.end();
        assert_eq!(new().marks(Marks::new(), 1), (Marks::new(), vec![]));
        let r = new();
        r.begin("/a", "1");
        r.stop();
        r.begin("/b", "1");
        assert_eq!(new().marks(Marks::new(), 1), (Marks::new(), vec![]));
        // Died: a shorter note over a longer one, seen once, and the second time it counts
        let r = new();
        r.begin("/ééééééééé long name", "1");
        r.begin("/a", "1");
        let (m, told) = new().marks(Marks::new(), day);
        assert!(
            m["/a"] == ("1".into(), 1, day)
                && m.len() == 1
                && told.is_empty()
                && new().marks(m.clone(), day).0 == m
        );
        new().begin("/a", "1");
        let (m, told) = new().marks(m, day);
        assert!(m["/a"].1 == 2 && told == ["/a"]);
        // Not for ever, and not when somebody asks
        assert_eq!(
            [6 * day, 9 * day, 0].map(|t| new().marks(m.clone(), t).0["/a"].1),
            [2, 1, 1]
        );
        let r = new();
        r.try_all();
        assert_eq!(
            (
                r.marks(m.clone(), day).0["/a"].1,
                r.marks(m.clone(), day).0["/a"].1
            ),
            (1, 2)
        );
        // A file that has changed begins anew
        new().begin("/a", "2");
        assert_eq!(new().marks(m, day).0["/a"], ("2".into(), 1, day));
        // The device was off in between
        fs::write(d.join("reading"), "[\"/a\",\"1\",[\"another start\",1]]\n").unwrap();
        assert_eq!(new().marks(Marks::new(), 1).0.len(), 0);
        let s = |a: &str, n| (a.to_string(), n);
        assert!(
            same(&s("", 5), &s("", 9))
                && !same(&s("", 9), &s("", 5))
                && !same(&s("a", 1), &s("b", 5))
        );
        fs::remove_dir_all(d).unwrap();
    }
}
