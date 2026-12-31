//! Making room. It is decided before a byte is written, and what has to go is deleted first: the
//! files on the disk never add up to more than the limits, not even for a moment.
//!
//! Whole groups go, the least recently used first. Those that have expired have not been used for
//! longer than all others, so they are the first. A group that somebody watches, or that is pinned,
//! never goes.
use super::{manager::Manager, Limits};
use std::path::{Path, PathBuf};

impl Manager {
    /// The bytes of all stored pieces, or of one kind's
    pub(super) fn stored(&self, kind: Option<&str>) -> u64 {
        self.groups
            .values()
            .filter(|g| kind.is_none_or(|k| g.kind == k))
            .map(|g| g.bytes)
            .sum()
    }

    /// In tests, before every write: the files and the new one together keep the limit, so that it
    /// is not exceeded even for a moment. The files themselves are added up, not what is remembered.
    #[cfg(test)]
    pub(super) fn check_before_write(&self, new: u64) {
        fn below(folder: &Path) -> u64 {
            let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
            entries
                .map(|e| match e.metadata() {
                    Ok(m) if m.is_dir() => below(&e.path()),
                    Ok(m) => m.len(),
                    Err(_) => 0,
                })
                .sum()
        }
        let there = below(&self.folder);
        assert!(
            there + new <= self.limits.total,
            "{there} bytes and {new} more would be over {}",
            self.limits.total
        );
    }

    /// What may be taken away to make room, in the order in which it goes
    fn spare_groups(&self) -> Vec<(String, String, u64)> {
        let mut spare: Vec<_> = self
            .groups
            .iter()
            .filter(|(_, g)| g.open.is_none() && !g.pinned && g.bytes > 0)
            .collect();
        spare.sort_by_key(|(id, g)| (g.used, *id));
        spare
            .into_iter()
            .map(|(id, g)| (id.clone(), g.kind.clone(), g.bytes))
            .collect()
    }

    /// Free space where the cache is
    pub(super) fn free(&self) -> u64 {
        (self.world.free)(&existing(&self.folder))
    }

    /// Makes room for `need` more bytes in the group `id`. False when that cannot be done: then
    /// nothing is deleted, and the bytes are not to be written.
    pub(super) fn make_room(&mut self, id: &str, need: u64) -> bool {
        self.count_first();
        if self.blind {
            return false;
        }
        let Some(kind) = self.groups.get(id).map(|g| g.kind.clone()) else {
            return false;
        };
        // How far beyond each limit the piece would take us, and how much too little would be free
        let mut over_all = (self.stored(None) + need).saturating_sub(self.limits.total);
        let mut over_kind = (self.stored(Some(&kind)) + need).saturating_sub(self.limits.of(&kind));
        let mut short = (self.limits.spare.saturating_add(need)).saturating_sub(self.free());
        // First only what would go, so that nothing is lost for a piece that would not fit anyway
        let mut go = vec![];
        for (other, its_kind, bytes) in self.spare_groups() {
            if over_all == 0 && over_kind == 0 && short == 0 {
                break;
            }
            // Another kind's groups do not help with a kind's own limit
            if other == id || over_all == 0 && short == 0 && its_kind != kind {
                continue;
            }
            over_all = over_all.saturating_sub(bytes);
            short = short.saturating_sub(bytes);
            if its_kind == kind {
                over_kind = over_kind.saturating_sub(bytes);
            }
            go.push(other);
        }
        if over_all > 0 || over_kind > 0 || short > 0 {
            return false;
        }
        go.iter().all(|other| self.remove_group(other))
    }

    /// Takes new limits. Lower ones make room at once, as far as that is possible.
    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
        self.enforce()
    }

    /// Deletes until the limits are kept, or nothing is left that may go
    pub(super) fn enforce(&mut self) {
        self.count_first();
        for (id, kind, _) in self.spare_groups() {
            let over_all = self.stored(None) > self.limits.total;
            let over_kind = self.stored(Some(&kind)) > self.limits.of(&kind);
            if over_all || over_kind {
                self.remove_group(&id);
            }
        }
    }
}

/// The folder, or the nearest one above it that is there: free space can only be asked of a folder
/// that exists, and the cache's is not made before something goes into it
fn existing(folder: &Path) -> PathBuf {
    folder
        .ancestors()
        .find(|f| f.exists())
        .unwrap_or(folder)
        .to_path_buf()
}
