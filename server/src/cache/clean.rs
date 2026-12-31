//! Cleaning up, at the start of the server and then once a day: what a power cut left is deleted,
//! expired groups go, and the sizes are counted again from the files.
//!
//! It goes one group at a time. The manager looks for messages in between, so that thousands of
//! files hold nobody up.
use super::{
    disk,
    manager::{Manager, Slot},
    KINDS,
};

/// Seconds between two cleanups
const EVERY: i64 = 24 * 3600;

impl Manager {
    /// Lists what there is to look at: the groups of the table and the folders
    pub fn start_cleanup(&mut self) {
        self.cleaned = self.now();
        if self.blind {
            self.counted = true;
            return;
        }
        self.to_clean = self
            .groups
            .iter()
            .map(|(id, g)| (g.kind.clone(), id.clone()))
            .collect();
        for kind in KINDS {
            let folders = std::fs::read_dir(self.folder.join(kind));
            for entry in folders.into_iter().flatten().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !self.groups.contains_key(&name) {
                    self.to_clean.push((kind.to_string(), name))
                }
            }
        }
    }
    /// Whether a cleanup has steps left
    pub fn cleaning(&self) -> bool {
        !self.to_clean.is_empty()
    }
    pub fn start_cleanup_when_due(&mut self) {
        if !self.cleaning() && self.now() - self.cleaned >= EVERY {
            self.start_cleanup()
        }
    }
    /// Looks at one group or folder
    pub fn cleanup_step(&mut self) {
        if let Some((kind, id)) = self.to_clean.pop() {
            self.clean(&kind, &id)
        }
        if !self.cleaning() {
            // All sizes are known now
            self.counted = true;
            self.enforce()
        }
    }
    /// Sizes must be known before anything is written. Finishes the first count if it still runs.
    pub(super) fn count_first(&mut self) {
        while !self.counted {
            self.cleanup_step()
        }
    }
    #[cfg(test)]
    pub fn finish_cleanup(&mut self) {
        while self.cleaning() {
            self.cleanup_step()
        }
    }
    fn expired(&self, used: i64) -> bool {
        let days = i64::try_from(self.limits.days).unwrap_or(i64::MAX);
        self.now() - used > days.saturating_mul(24 * 3600)
    }
    fn clean(&mut self, kind: &str, id: &str) {
        let folder = self.folder.join(kind).join(id);
        // A folder without a row. A group that somebody has open may not have its row yet, but the
        // manager knows it.
        if !self.groups.get(id).is_some_and(|g| g.kind == kind) {
            if folder.is_file() {
                let _ = std::fs::remove_file(folder);
            } else {
                disk::remove(&folder);
            }
            return;
        }
        let pieces = disk::list(&folder);
        let Some(g) = self.groups.get_mut(id) else {
            return;
        };
        g.bytes = pieces.iter().map(|p| p.1).sum();
        g.count = pieces.len();
        match &g.open {
            Some(open) => {
                let mut known = open.pieces.lock().unwrap();
                known.retain(|_, slot| matches!(slot, Slot::Held(_)));
                known.extend(pieces.into_iter().map(|(n, size)| (n, Slot::Stored(size))));
            }
            None => {
                let (used, pinned) = (g.used, g.pinned);
                if g.count == 0 {
                    // A row without a folder, or an empty one
                    self.forget_if_empty(id)
                } else if !pinned && self.expired(used) {
                    self.remove_group(id);
                }
            }
        }
    }
}
