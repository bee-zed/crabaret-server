//! The owner of the cache: its folder, its table and everything known about its groups. It runs on
//! one thread, see `cache.rs`, so nothing here waits for a lock that a request holds for long.
use super::{disk, source::Facts, Form, Limits, Opened, PieceName};
use crate::util::log;
use rusqlite::{params, Connection};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

/// Held in memory for the viewers of one group, at most: what could not be stored. Players ask about
/// 30 seconds ahead, ten pieces, and a piece is a few megabytes at most.
pub const HELD_MOST: usize = 48 << 20;
/// A held piece is dropped once every viewer is this many pieces beyond it
pub const PAST: usize = 5;
/// When a group was last used is written to the database at most this often, in seconds. Writes wear
/// the storage.
pub const WRITE_USED: i64 = 5 * 60;

/// The pieces of an open group. The manager changes this; viewers read it, to be answered at once.
/// The lock is only ever held for a moment, never while the disk is at work.
pub type Pieces = Arc<Mutex<HashMap<String, Slot>>>;

pub enum Slot {
    /// A file in the group's folder, with its size
    Stored(u64),
    Held(Held),
}
pub struct Held {
    pub at: Option<usize>,
    pub bytes: Arc<Vec<u8>>,
}

/// What is held only while somebody watches
pub(super) struct Open {
    /// Each viewer's handle, and the piece they asked for last
    viewers: HashMap<u64, Option<usize>>,
    pub(super) pieces: Pieces,
    /// The bytes of the stored start pieces, to compare new ones with
    starts: HashMap<String, Vec<u8>>,
    /// How many bytes are held in memory
    held: usize,
}

pub(super) struct Group {
    pub(super) kind: String,
    pub(super) owner: String,
    pub(super) key: String,
    /// About the file it was made from
    facts: Option<Facts>,
    /// Unix seconds
    made: i64,
    pub(super) used: i64,
    /// `used` as the table has it
    written: i64,
    /// Whether the table has a row for it. It gets one with its first stored piece.
    pub(super) row: bool,
    pub(super) pinned: bool,
    /// The stored pieces: their size together, and how many
    pub(super) bytes: u64,
    pub(super) count: usize,
    pub(super) open: Option<Open>,
    generation: u64,
}

pub struct Manager {
    pub(super) folder: PathBuf,
    db: Connection,
    pub(super) world: super::World,
    pub(super) limits: Limits,
    pub(super) groups: HashMap<String, Group>,
    generations: u64,
    /// What the present cleanup has still to look at, as kind and name (clean.rs)
    pub(super) to_clean: Vec<(String, String)>,
    /// When the last cleanup began
    pub(super) cleaned: i64,
    /// Whether the sizes of all groups have been counted since the start
    pub(super) counted: bool,
    /// The table could not be read. Nothing is then written or cleaned away, or every folder
    /// would pass for one without a row.
    pub(super) blind: bool,
}

/// The server's database, with the cache's table
fn database(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch(
        "pragma synchronous=normal;
        create table if not exists cache_groups(
            id text primary key, kind text not null, owner text not null, key text not null,
            facts text not null, made int not null, used int not null, pinned int not null)
            without rowid;",
    )?;
    Ok(db)
}

impl Manager {
    pub fn new(
        database_path: &Path,
        folder: PathBuf,
        world: super::World,
        limits: Limits,
    ) -> Manager {
        // The server's database was opened before, so this fails only if something is badly wrong
        let mut blind = false;
        let db = database(database_path).unwrap_or_else(|e| {
            log(format!("the cache cannot use the database: {e}"));
            blind = true;
            database(Path::new(":memory:")).expect("a database in memory")
        });
        let mut manager = Manager {
            folder,
            db,
            world,
            limits,
            groups: HashMap::new(),
            generations: 0,
            to_clean: vec![],
            cleaned: 0,
            counted: false,
            blind,
        };
        if let Err(e) = manager.load() {
            log(format!("the cache cannot read its table: {e}"));
            manager.blind = true;
            // Also those that were read before it failed
            manager.groups.clear()
        }
        manager
    }
    /// Takes in the groups of the table. Their pieces are counted by the first cleanup.
    fn load(&mut self) -> rusqlite::Result<()> {
        let mut all = self
            .db
            .prepare("select id,kind,owner,key,made,used,pinned,facts from cache_groups")?;
        let rows = all.query_map([], |r| {
            let used = r.get(5)?;
            Ok((
                r.get::<_, String>(0)?,
                Group {
                    kind: r.get(1)?,
                    owner: r.get(2)?,
                    key: r.get(3)?,
                    facts: serde_json::from_str(&r.get::<_, String>(7)?).ok(),
                    made: r.get(4)?,
                    used,
                    written: used,
                    row: true,
                    pinned: r.get(6)?,
                    bytes: 0,
                    count: 0,
                    open: None,
                    generation: 0,
                },
            ))
        })?;
        for row in rows {
            let (id, mut group) = row?;
            self.generations += 1;
            group.generation = self.generations;
            self.groups.insert(id, group);
        }
        Ok(())
    }
    pub(super) fn now(&self) -> i64 {
        (self.world.now)()
    }
    fn path(&self, id: &str) -> PathBuf {
        let kind = self.groups.get(id).map_or("", |g| &g.kind);
        self.folder.join(kind).join(id)
    }
    /// Deletes a group's folder. Not when the table could not be read: what is there is then
    /// unknown, and is left alone.
    fn delete_folder(&self, folder: &Path) -> bool {
        !self.blind && disk::remove(folder)
    }
    /// Writes a group's row
    pub(super) fn save(&mut self, id: &str) -> bool {
        let Some(g) = self.groups.get_mut(id) else {
            return false;
        };
        let facts = serde_json::to_string(&g.facts).unwrap_or_default();
        let done = self.db.execute(
            "insert or replace into cache_groups(id,kind,owner,key,facts,made,used,pinned)
            values(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![id, g.kind, g.owner, g.key, facts, g.made, g.used, g.pinned],
        );
        match done {
            Ok(_) => {
                g.row = true;
                g.written = g.used;
                true
            }
            Err(e) => {
                log(format!("the cache could not save: {e}"));
                false
            }
        }
    }
    fn delete_row(&mut self, id: &str) {
        if self.blind || self.groups.get(id).is_some_and(|g| !g.row) {
            return;
        }
        if let Err(e) = self
            .db
            .execute("delete from cache_groups where id=?1", [id])
        {
            log(format!("the cache could not save: {e}"))
        }
        if let Some(g) = self.groups.get_mut(id) {
            g.row = false
        }
    }

    /// What is noted about the source of a group
    pub fn facts(&self, id: &str) -> Option<Facts> {
        self.groups.get(id)?.facts.clone()
    }

    /// A group's source may have changed since its pieces were made
    fn check_source(&mut self, id: &str, now: Facts) -> Result<(), String> {
        let Some(g) = self.groups.get_mut(id) else {
            return Ok(());
        };
        match &g.facts {
            Some(old) if now.same_file(old) => {
                // Only the time may differ: noted, so that the parts need not be read again
                let newer = *old != now;
                g.facts = Some(now);
                if newer && g.row {
                    self.save(id);
                }
            }
            _ => {
                if !self.empty_group(id) {
                    return Err("The old pieces of this film cannot be deleted.".into());
                }
                self.generations += 1;
                if let Some(g) = self.groups.get_mut(id) {
                    g.facts = Some(now);
                    // A maker that still works on the old file is not listened to
                    g.generation = self.generations;
                }
            }
        }
        Ok(())
    }

    pub fn open(&mut self, form: &Form, facts: Facts, viewer: u64) -> Result<Opened, String> {
        let id = form.id();
        if self.groups.contains_key(&id) {
            self.check_source(&id, facts)?;
        } else {
            let now = self.now();
            self.generations += 1;
            // A folder without a row is what a power cut left: nothing is known about it
            self.delete_folder(&self.folder.join(form.kind).join(&id));
            self.groups.insert(
                id.clone(),
                Group {
                    kind: form.kind.to_string(),
                    owner: form.owner.clone(),
                    key: form.key.clone(),
                    facts: Some(facts),
                    made: now,
                    used: now,
                    written: now,
                    row: false,
                    pinned: false,
                    bytes: 0,
                    count: 0,
                    open: None,
                    generation: self.generations,
                },
            );
        }
        let folder = self.path(&id);
        let group = self.groups.get_mut(&id).ok_or("The group is gone.")?;
        if group.open.is_none() {
            // The list of pieces is read once, now. Without the table nothing is known about what
            // is there, so none of it is served.
            let listed = match self.blind {
                true => vec![],
                false => disk::list(&folder),
            };
            group.bytes = listed.iter().map(|p| p.1).sum();
            group.count = listed.len();
            let starts = listed
                .iter()
                .filter(|p| p.0.ends_with("-start.mp4"))
                .filter_map(|p| Some((p.0.clone(), std::fs::read(folder.join(&p.0)).ok()?)))
                .collect();
            let pieces = listed
                .into_iter()
                .map(|(name, size)| (name, Slot::Stored(size)))
                .collect();
            group.open = Some(Open {
                viewers: HashMap::new(),
                pieces: Arc::new(Mutex::new(pieces)),
                starts,
                held: 0,
            });
        }
        let generation = group.generation;
        let open = group.open.as_mut().ok_or("The group is gone.")?;
        open.viewers.insert(viewer, None);
        Ok(Opened {
            pieces: open.pieces.clone(),
            id,
            generation,
            folder,
        })
    }

    /// Sets the whole group's last use to now, so that all its pieces expire together
    fn touch(&mut self, id: &str) {
        let now = self.now();
        let Some(g) = self.groups.get_mut(id) else {
            return;
        };
        g.used = now;
        // Either way: the clock of the device may be set back
        if g.row && (now - g.written).abs() >= WRITE_USED {
            self.save(id);
        }
    }

    /// A viewer asked for a piece
    pub fn asked(&mut self, id: &str, viewer: u64, at: Option<usize>, found: bool) {
        if found {
            self.touch(id)
        }
        let Some(open) = self.groups.get_mut(id).and_then(|g| g.open.as_mut()) else {
            return;
        };
        if at.is_some() {
            if let Some(position) = open.viewers.get_mut(&viewer) {
                *position = at
            }
            trim(open)
        }
    }

    pub fn close(&mut self, id: &str, viewer: u64) {
        let Some(g) = self.groups.get_mut(id) else {
            return;
        };
        let Some(open) = g.open.as_mut() else { return };
        open.viewers.remove(&viewer);
        if !open.viewers.is_empty() {
            return;
        }
        open.pieces.lock().unwrap().clear();
        g.open = None;
        if g.count == 0 {
            self.forget_if_empty(id)
        } else if g.row && g.used != g.written {
            self.save(id);
        }
    }

    /// A viewer could not open a stored piece's file. When it is not there, it is counted no more.
    /// An open group only: nobody else is told of files.
    pub fn lost(&mut self, id: &str, name: &PieceName) {
        let file = self.path(id).join(&name.file);
        let Some(g) = self.groups.get_mut(id) else {
            return;
        };
        let Some(open) = g.open.as_mut() else { return };
        let mut pieces = open.pieces.lock().unwrap();
        let Some(Slot::Stored(size)) = pieces.get(&name.file) else {
            return;
        };
        if file.is_file() {
            return;
        }
        g.bytes -= size;
        g.count -= 1;
        pieces.remove(&name.file);
        open.starts.remove(&name.file);
    }

    /// Deletes a group and its pieces. Only for groups that nobody has open.
    pub(super) fn remove_group(&mut self, id: &str) -> bool {
        let gone = self.empty_group(id);
        if gone {
            self.groups.remove(id);
        }
        gone
    }

    /// A group with nothing stored that nobody watches is nothing at all
    pub(super) fn forget_if_empty(&mut self, id: &str) {
        if self
            .groups
            .get(id)
            .is_some_and(|g| g.count == 0 && g.open.is_none())
        {
            self.delete_folder(&self.path(id));
            self.delete_row(id);
            self.groups.remove(id);
        }
    }

    /// Takes away every piece of a group, stored and held. Somebody who watches it keeps watching.
    /// False when the files could not be deleted.
    pub(super) fn empty_group(&mut self, id: &str) -> bool {
        let folder = self.path(id);
        let blind = self.blind;
        let Some(g) = self.groups.get_mut(id) else {
            return true;
        };
        // Viewers stop seeing the pieces before the files go
        if let Some(open) = g.open.as_mut() {
            open.pieces.lock().unwrap().clear();
            open.starts.clear();
            open.held = 0;
        }
        // Without the table only what is in memory goes
        let gone = blind || disk::remove(&folder);
        // What could not be deleted still takes its space
        let left = if gone { vec![] } else { disk::list(&folder) };
        g.bytes = left.iter().map(|p| p.1).sum();
        g.count = left.len();
        if let Some(open) = g.open.as_mut() {
            let mut pieces = open.pieces.lock().unwrap();
            pieces.extend(left.into_iter().map(|(n, size)| (n, Slot::Stored(size))));
        }
        if gone {
            self.delete_row(id)
        }
        gone
    }

    /// Deletes the groups of the owners that `which` names, also pinned ones: their pieces are of
    /// no use any more. A group that somebody watches is emptied; it keeps what was noted about the
    /// old file, so that what its maker still hands over is dropped the next time it is opened.
    pub fn forget(&mut self, which: impl Fn(&str) -> bool) {
        let named: Vec<(String, bool)> = self
            .groups
            .iter()
            .filter(|(_, g)| which(&g.owner))
            .map(|(id, g)| (id.clone(), g.open.is_some()))
            .collect();
        for (id, watched) in named {
            if watched {
                self.empty_group(&id);
            } else {
                self.remove_group(&id);
            }
        }
    }

    /// Takes a finished piece: stores it, holds it in memory, or drops it
    pub fn put(&mut self, id: &str, generation: u64, name: PieceName, bytes: Vec<u8>) {
        self.count_first();
        let known = self
            .groups
            .get(id)
            .is_some_and(|g| g.generation == generation);
        if !known || bytes.is_empty() {
            return;
        }
        self.touch(id);
        if name.at.is_none() {
            // Pieces made with another start piece would not play with this one
            match self.start_piece(id, &name.file) {
                Some(old) if old != bytes => {
                    if !self.empty_group(id) {
                        return;
                    }
                }
                Some(_) if self.is_stored(id, &name.file) => return,
                _ => {}
            }
        } else if self.is_stored(id, &name.file) {
            // Made twice, for two viewers perhaps. Writing it again would only wear the storage.
            return;
        }
        if !self.store(id, &name, &bytes) {
            self.hold(id, name, bytes)
        }
        self.forget_if_empty(id);
    }

    fn is_stored(&self, id: &str, name: &str) -> bool {
        let Some(g) = self.groups.get(id) else {
            return false;
        };
        match &g.open {
            Some(open) => matches!(open.pieces.lock().unwrap().get(name), Some(Slot::Stored(_))),
            None => self.path(id).join(name).is_file(),
        }
    }

    /// The start piece the group has, stored or held
    fn start_piece(&self, id: &str, name: &str) -> Option<Vec<u8>> {
        match &self.groups.get(id)?.open {
            Some(open) => match open.pieces.lock().unwrap().get(name) {
                Some(Slot::Held(held)) => Some(held.bytes.to_vec()),
                _ => open.starts.get(name).cloned(),
            },
            None => std::fs::read(self.path(id).join(name)).ok(),
        }
    }

    /// Writes a piece to the disk if there is room, and with it any start piece that is only held
    /// in memory: stored pieces are of no use without it
    fn store(&mut self, id: &str, name: &PieceName, bytes: &[u8]) -> bool {
        let mut starts: Vec<(String, Arc<Vec<u8>>)> = vec![];
        if let Some(open) = self.groups.get(id).and_then(|g| g.open.as_ref()) {
            for (file, slot) in open.pieces.lock().unwrap().iter() {
                if let Slot::Held(held) = slot {
                    if held.at.is_none() && *file != name.file {
                        starts.push((file.clone(), held.bytes.clone()))
                    }
                }
            }
        }
        let need = bytes.len() + starts.iter().map(|s| s.1.len()).sum::<usize>();
        if !self.make_room(id, need as u64) {
            return false;
        }
        // The row comes first: a power cut then leaves a row without a folder, which is tidied away
        if !self.groups.get(id).is_some_and(|g| g.row) && !self.save(id) {
            return false;
        }
        starts
            .iter()
            .all(|(file, start)| self.write(id, file, true, start))
            && self.write(id, &name.file, name.at.is_none(), bytes)
    }

    /// Writes one file and counts it
    fn write(&mut self, id: &str, name: &str, is_start: bool, bytes: &[u8]) -> bool {
        let folder = self.path(id);
        #[cfg(test)]
        self.check_before_write(bytes.len() as u64);
        if let Err(e) = disk::write(&folder, name, bytes) {
            log(format!("the cache could not write a piece: {e}"));
            return false;
        }
        let Some(g) = self.groups.get_mut(id) else {
            return false;
        };
        let size = bytes.len() as u64;
        g.bytes += size;
        g.count += 1;
        if let Some(open) = g.open.as_mut() {
            if is_start {
                open.starts.insert(name.to_string(), bytes.to_vec());
            }
            let before = open
                .pieces
                .lock()
                .unwrap()
                .insert(name.to_string(), Slot::Stored(size));
            if let Some(Slot::Held(held)) = before {
                open.held -= held.bytes.len();
            }
        }
        true
    }

    /// Keeps a piece that is not stored, for those who watch now
    fn hold(&mut self, id: &str, name: PieceName, bytes: Vec<u8>) {
        let Some(open) = self.groups.get_mut(id).and_then(|g| g.open.as_mut()) else {
            return;
        };
        let size = bytes.len();
        let slot = Slot::Held(Held {
            at: name.at,
            bytes: Arc::new(bytes),
        });
        let before = open.pieces.lock().unwrap().insert(name.file, slot);
        if let Some(Slot::Held(old)) = before {
            open.held -= old.bytes.len();
        }
        open.held += size;
        trim(open)
    }

    /// Writes down when groups were last used, where the table is behind
    pub fn flush(&mut self) {
        self.write_used(0)
    }
    /// The same for what has waited long enough
    pub fn tick(&mut self) {
        self.write_used(WRITE_USED);
        self.start_cleanup_when_due()
    }
    fn write_used(&mut self, behind: i64) {
        let waiting: Vec<String> = self
            .groups
            .iter()
            .filter(|(_, g)| g.row && g.used != g.written && (g.used - g.written).abs() >= behind)
            .map(|(id, _)| id.clone())
            .collect();
        for id in waiting {
            self.save(&id);
        }
    }
}

/// Drops held pieces that nobody will ask for: first those all viewers have passed, then, while too
/// much is held, the one furthest behind the viewers, or else furthest ahead of them
fn trim(open: &mut Open) {
    let positions: Vec<usize> = open.viewers.values().flatten().copied().collect();
    let rearmost = positions.iter().copied().min();
    let mut pieces = open.pieces.lock().unwrap();
    let mut gone = vec![];
    // Numbered pieces only: a start piece is held for as long as the group is open
    let numbered: Vec<(String, usize)> = pieces
        .iter()
        .filter_map(|(name, slot)| match slot {
            Slot::Held(Held { at: Some(n), .. }) => Some((name.clone(), *n)),
            _ => None,
        })
        .collect();
    let mut kept = vec![];
    for (name, n) in numbered {
        if rearmost.is_some_and(|r| n + PAST < r) {
            gone.push(name)
        } else {
            // How far the piece is from being wanted. Behind every viewer counts as further than
            // any distance ahead of one.
            let ahead = positions.iter().filter(|p| **p <= n).map(|p| n - p).min();
            let far = match ahead {
                Some(ahead) => (false, ahead),
                None => (true, positions.iter().map(|p| p - n).min().unwrap_or(n)),
            };
            kept.push((far, n, name))
        }
    }
    let mut discard = |pieces: &mut HashMap<String, Slot>, name: &str| {
        if let Some(Slot::Held(held)) = pieces.remove(name) {
            open.held -= held.bytes.len();
        }
    };
    for name in gone {
        discard(&mut pieces, &name)
    }
    // The most wanted last, so that they are popped last
    kept.sort();
    // One piece is always kept, however large
    while kept.len() > 1 {
        let held: usize = pieces
            .values()
            .map(|s| match s {
                Slot::Held(h) => h.bytes.len(),
                Slot::Stored(_) => 0,
            })
            .sum();
        if held <= HELD_MOST {
            break;
        }
        let Some((_, _, name)) = kept.pop() else {
            break;
        };
        discard(&mut pieces, &name)
    }
}
