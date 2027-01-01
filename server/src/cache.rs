//! The cache that lasts: what was once converted is kept, so that it need not be converted again.
//! See docs/modules.md, "The cache".
//!
//! One manager owns the cache folder and its table in the database. It runs on a thread of its own
//! and is told what to do through a channel, one message after another, so that no two changes ever
//! run at the same time. This file is what the rest of the program sees of it: cheap handles. The
//! manager itself is in cache/manager.rs.
//!
//! What is cached comes in groups: everything for one thing in one form (one film in one quality).
//! A group is a folder of pieces, and may have holes.

mod admin;
#[cfg(test)]
mod api_tests;
mod clean;
mod disk;
mod manager;
mod room;
mod source;
#[cfg(test)]
mod tests;
pub mod transcode;

pub use admin::{Filter, Report};

use crate::config::Config;
use manager::{Manager, Pieces, Slot};
use source::Facts;
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    time::Duration,
};
use tokio::sync::oneshot;

/// The kinds of cache there are. A group's folder is `<cache folder>/<kind>/<group id>`.
pub const KINDS: [&str; 1] = [transcode::KIND];

/// Bytes handed over that the manager has not looked at yet, at most. A piece that would go beyond
/// is dropped: it is then missing, and made again.
const QUEUE_MOST: usize = 128 << 20;

/// Where the cache is. One place only, so that a setting can move it later.
pub fn folder(data: &Path) -> PathBuf {
    data.join("cache")
}

/// How large the cache may be, in bytes, and how long it keeps what nobody uses
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The whole cache
    pub total: u64,
    /// The transcode kind, when it has a limit of its own
    pub transcode: Option<u64>,
    /// Days without a read or a write after which a group goes
    pub days: u64,
    /// Free space that the cache leaves on the storage
    pub spare: u64,
}
impl Limits {
    /// The limits that the settings ask for
    pub fn from_config(c: &Config) -> Limits {
        let bytes = |gb: u64| gb.saturating_mul(1 << 30);
        Limits {
            total: bytes(c.cache_gb),
            transcode: c.cache_transcode_gb.map(bytes),
            days: c.cache_days,
            spare: bytes(c.cache_spare_gb),
        }
    }
    /// What a kind may use: its own limit, but never more than the whole cache's
    pub fn of(&self, kind: &str) -> u64 {
        let own = match kind {
            transcode::KIND => self.transcode,
            _ => None,
        };
        own.map_or(self.total, |own| own.min(self.total))
    }
}

/// What one group holds: which kind of cache, whose it is, and in which form
#[derive(Clone, Debug)]
pub struct Form {
    pub kind: &'static str,
    /// The item's id
    pub owner: String,
    /// Readable text that says what form it is. Everything that changes the bytes is in it.
    pub key: String,
}
impl Form {
    /// The group's name, and its folder's: the same form always gives the same one
    pub fn id(&self) -> String {
        crate::util::md5_hex(&format!("{}\n{}\n{}", self.kind, self.owner, self.key))
    }
}

/// The name of a piece in its group. Only the kind modules make these, so that no name from outside
/// ever becomes a path.
#[derive(Clone, Debug)]
pub struct PieceName {
    file: String,
    /// Which piece of the film it is. None for a start piece, which all others need.
    at: Option<usize>,
}

/// A piece that was asked for and is there
#[derive(Debug)]
pub enum Piece {
    /// Stored: the file. An administrator may empty the cache at any time, so a file that cannot be
    /// opened counts as not there.
    File(PathBuf),
    /// Not stored, because there was no room: held in memory for those who watch
    Held(Arc<Vec<u8>>),
}

/// What the manager is told
enum Message {
    /// What is noted about the source of a group, asked before the group is opened
    Facts {
        group: String,
        reply: mpsc::Sender<Option<Facts>>,
    },
    Open {
        form: Form,
        facts: Facts,
        viewer: u64,
        reply: mpsc::Sender<Result<Opened, String>>,
    },
    Put {
        group: String,
        generation: u64,
        name: PieceName,
        bytes: Vec<u8>,
    },
    /// A viewer asked for a piece
    Asked {
        group: String,
        viewer: u64,
        at: Option<usize>,
        found: bool,
    },
    Close {
        group: String,
        viewer: u64,
    },
    /// A stored piece's file could not be opened
    Lost {
        group: String,
        name: PieceName,
    },
    Limits(Limits),
    ForgetOwner(String),
    KeepOnly(HashSet<String>),
    Report(oneshot::Sender<Report>),
    Empty(Filter, oneshot::Sender<Result<(), String>>),
    Pin {
        group: String,
        pinned: bool,
        reply: oneshot::Sender<Result<(), String>>,
    },
    /// Writes down what is only in memory, and ends the manager
    Stop(oneshot::Sender<()>),
    /// Answered when everything sent before has been done
    #[cfg(test)]
    Settle(oneshot::Sender<()>),
}

/// What a viewer gets when a group is opened
struct Opened {
    id: String,
    generation: u64,
    folder: PathBuf,
    pieces: Pieces,
}

/// The handle on the manager. Cheap to clone; all clones talk to the same manager.
#[derive(Clone)]
pub struct Cache {
    to: mpsc::Sender<Message>,
    queued: Arc<AtomicUsize>,
    viewers: Arc<AtomicU64>,
}
impl Cache {
    /// Starts the manager. `database` is the server's own database, `folder` where the pieces go.
    pub fn start(database: &Path, folder: PathBuf, world: World, limits: Limits) -> Cache {
        let (to, from) = mpsc::channel();
        let queued = Arc::new(AtomicUsize::new(0));
        let database = database.to_path_buf();
        let waiting = queued.clone();
        // The manager reads its folder on its own thread, so that nobody waits for that
        std::thread::spawn(move || {
            let manager = Manager::new(&database, folder, world, limits);
            run(manager, from, waiting)
        });
        Cache {
            to,
            queued,
            viewers: Arc::new(AtomicU64::new(1)),
        }
    }
    fn send(&self, m: Message) {
        // Fails only when the manager has stopped, and then there is nothing left to do
        let _ = self.to.send(m);
    }
    /// Somebody begins to watch. While the handle lives, the group is open: none of its pieces is
    /// taken away to make room. `source` is the file that is converted: if it is another than the
    /// pieces were made from, they are deleted.
    ///
    /// Reads that file and waits for the manager, so it is called from a thread that may wait, not
    /// from a request handler.
    pub fn open(&self, form: &Form, source: &Path) -> Result<Viewer, String> {
        let gone = |_| "The cache is not there.".to_string();
        let (reply, answer) = mpsc::channel();
        self.send(Message::Facts {
            group: form.id(),
            reply,
        });
        // Read here and not by the manager, which others wait for
        let facts = Facts::read(source, answer.recv().map_err(gone)?.as_ref())
            .map_err(|e| format!("The film cannot be read: {e}"))?;
        let viewer = self.viewers.fetch_add(1, Ordering::Relaxed);
        let (reply, answer) = mpsc::channel();
        self.send(Message::Open {
            form: form.clone(),
            facts,
            viewer,
            reply,
        });
        let opened = answer.recv().map_err(gone)??;
        Ok(Viewer {
            cache: self.clone(),
            viewer,
            opened,
        })
    }
    /// Takes new limits. They count from the next piece on, and lower ones make room at once.
    pub fn set_limits(&self, limits: Limits) {
        self.send(Message::Limits(limits))
    }
    /// Forgets everything of this owner: its file has changed, or it is gone
    pub fn forget_owner(&self, owner: &str) {
        self.send(Message::ForgetOwner(owner.to_string()))
    }
    /// Forgets everything of all owners but these: the items there are now. Also finds what was
    /// deleted while the server was not running.
    pub fn keep_only(&self, owners: HashSet<String>) {
        self.send(Message::KeepOnly(owners))
    }
    /// Sends a question and waits for the answer. None when the manager has stopped.
    async fn ask<T>(&self, question: impl FnOnce(oneshot::Sender<T>) -> Message) -> Option<T> {
        let (reply, answer) = oneshot::channel();
        self.send(question(reply));
        answer.await.ok()
    }
    /// What the cache holds
    pub async fn report(&self) -> Option<Report> {
        self.ask(Message::Report).await
    }
    /// Deletes the groups that the filter names
    pub async fn empty(&self, filter: Filter) -> Result<(), String> {
        let asked = self.ask(|reply| Message::Empty(filter, reply)).await;
        asked.ok_or("The cache is not there.")?
    }
    pub async fn pin(&self, group: &str, pinned: bool) -> Result<(), String> {
        let group = group.to_string();
        let asked = self.ask(|reply| Message::Pin {
            group,
            pinned,
            reply,
        });
        asked.await.ok_or("The cache is not there.")?
    }
    /// Waits until the manager has done all it was told
    #[cfg(test)]
    pub fn settle(&self) {
        let (reply, done) = oneshot::channel();
        self.send(Message::Settle(reply));
        // Also from a test that runs in the async runtime, where a plain wait is not allowed
        std::thread::scope(|s| s.spawn(|| done.blocking_recv().unwrap()).join().unwrap())
    }
    /// Writes down what is only in memory and ends the manager
    pub async fn stop(&self) {
        self.ask(Message::Stop).await;
    }
}

/// One person watching one group. Dropping it says that they left.
pub struct Viewer {
    cache: Cache,
    viewer: u64,
    opened: Opened,
}
impl Viewer {
    /// The piece, if it is there. Also tells the manager where this viewer is. Answered from memory:
    /// it never waits for the disk, or for the manager.
    pub fn get(&self, name: &PieceName) -> Option<Piece> {
        let found = match self.opened.pieces.lock().unwrap().get(&name.file) {
            Some(Slot::Stored(_)) => Some(Piece::File(self.opened.folder.join(&name.file))),
            Some(Slot::Held(held)) => Some(Piece::Held(held.bytes.clone())),
            None => None,
        };
        self.cache.send(Message::Asked {
            group: self.opened.id.clone(),
            viewer: self.viewer,
            at: name.at,
            found: found.is_some(),
        });
        found
    }
    /// Whether the piece is there, without saying where this viewer is: for the program's own
    /// questions, which may be about any piece. What the player asks for goes through `get`.
    pub fn has(&self, name: &PieceName) -> bool {
        self.opened.pieces.lock().unwrap().contains_key(&name.file)
    }
    /// Whether pieces that were handed over still wait for the manager: they are not seen by `has`
    /// yet, but they are not gone either. To be certain, ask this before `has`.
    pub fn behind(&self) -> bool {
        self.cache.queued.load(Ordering::SeqCst) > 0
    }
    /// Says that a stored piece's file could not be opened. When it is indeed gone, the piece
    /// counts as not there, and may be handed over again.
    pub fn lost(&self, name: &PieceName) {
        self.cache.send(Message::Lost {
            group: self.opened.id.clone(),
            name: name.clone(),
        });
    }
    /// For whoever makes the pieces of this group
    pub fn writer(&self) -> Writer {
        Writer {
            cache: self.cache.clone(),
            group: self.opened.id.clone(),
            generation: self.opened.generation,
            pieces: self.opened.pieces.clone(),
        }
    }
}
impl Drop for Viewer {
    fn drop(&mut self) {
        self.cache.send(Message::Close {
            group: self.opened.id.clone(),
            viewer: self.viewer,
        });
    }
}

/// Where a maker puts its finished pieces
#[derive(Clone)]
pub struct Writer {
    cache: Cache,
    group: String,
    /// Which state of the group this maker works for. Pieces made for an earlier one are dropped.
    generation: u64,
    pieces: Pieces,
}
impl Writer {
    /// Whether the group has the piece now, so that a maker need not make it. A piece just handed
    /// over may not be seen yet.
    pub fn has(&self, name: &PieceName) -> bool {
        self.pieces.lock().unwrap().contains_key(&name.file)
    }
    /// Hands a finished piece over and forgets it: never waits, and there is no answer. Whether it
    /// is stored, held in memory or dropped is the manager's business.
    pub fn put(&self, name: PieceName, bytes: Vec<u8>) {
        let size = bytes.len();
        let queued = &self.cache.queued;
        if queued.fetch_add(size, Ordering::SeqCst) + size > QUEUE_MOST {
            queued.fetch_sub(size, Ordering::SeqCst);
            crate::util::log("the cache is behind, so a piece was dropped");
            return;
        }
        self.cache.send(Message::Put {
            group: self.group.clone(),
            generation: self.generation,
            name,
            bytes,
        });
    }
}

/// What the manager asks of the world around it. Tests give their own, so that no test has to wait
/// or to fill a disk.
pub struct World {
    /// Unix time in seconds
    pub now: Box<dyn Fn() -> i64 + Send>,
    /// Free bytes on the storage that a folder is on
    pub free: Box<dyn Fn(&Path) -> u64 + Send>,
}
impl World {
    pub fn real() -> World {
        World {
            now: Box::new(|| {
                std::time::UNIX_EPOCH
                    .elapsed()
                    .map_or(0, |d| d.as_secs() as i64)
            }),
            free: Box::new(crate::prepare::free),
        }
    }
}

/// The manager's thread
fn run(mut manager: Manager, from: mpsc::Receiver<Message>, queued: Arc<AtomicUsize>) {
    manager.start_cleanup();
    loop {
        // While a cleanup runs, it goes on whenever no message waits
        let wait = match manager.cleaning() {
            true => Duration::ZERO,
            false => Duration::from_secs(60),
        };
        let message = match from.recv_timeout(wait) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            // Every handle is gone
            Err(RecvTimeoutError::Disconnected) => break,
        };
        if message.is_none() && manager.cleaning() {
            manager.cleanup_step()
        }
        match message {
            Some(Message::Facts { group, reply }) => {
                let _ = reply.send(manager.facts(&group));
            }
            Some(Message::Open {
                form,
                facts,
                viewer,
                reply,
            }) => {
                let _ = reply.send(manager.open(&form, facts, viewer));
            }
            Some(Message::Put {
                group,
                generation,
                name,
                bytes,
            }) => {
                let size = bytes.len();
                manager.put(&group, generation, name, bytes);
                // Only now, so that a piece is always seen as waiting or as there (`behind`)
                queued.fetch_sub(size, Ordering::SeqCst);
            }
            Some(Message::Asked {
                group,
                viewer,
                at,
                found,
            }) => manager.asked(&group, viewer, at, found),
            Some(Message::Close { group, viewer }) => manager.close(&group, viewer),
            Some(Message::Lost { group, name }) => manager.lost(&group, &name),
            Some(Message::Limits(limits)) => manager.set_limits(limits),
            Some(Message::ForgetOwner(owner)) => manager.forget(|o| o == owner),
            Some(Message::KeepOnly(owners)) => manager.forget(|o| !owners.contains(o)),
            Some(Message::Report(reply)) => {
                let _ = reply.send(manager.report());
            }
            Some(Message::Empty(filter, reply)) => {
                let _ = reply.send(manager.empty(&filter));
            }
            Some(Message::Pin {
                group,
                pinned,
                reply,
            }) => {
                let _ = reply.send(manager.pin(&group, pinned));
            }
            Some(Message::Stop(reply)) => {
                manager.flush();
                let _ = reply.send(());
                return;
            }
            #[cfg(test)]
            Some(Message::Settle(reply)) => {
                manager.tick();
                manager.finish_cleanup();
                let _ = reply.send(());
            }
            None => {}
        }
        manager.tick();
    }
    manager.flush();
}
