//! For administrators: what the cache holds, emptying it, and pinning a group
use super::{manager::Manager, KINDS};
use serde::Serialize;

/// Which groups to empty: those that fit everything that is named. Nothing named: all of them.
#[derive(Debug, Default)]
pub struct Filter {
    pub kind: Option<String>,
    pub owner: Option<String>,
    pub group: Option<String>,
}

/// The state of the cache, as the API gives it
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct Report {
    pub limits: LimitsNow,
    /// Used by all stored pieces together
    pub bytes: u64,
    /// Free on the storage that the cache is on
    pub free_bytes: u64,
    pub kinds: Vec<KindNow>,
    /// The most recently used first
    pub groups: Vec<GroupNow>,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct LimitsNow {
    pub total_bytes: u64,
    pub days: u64,
    /// Free space that is left on the storage
    pub spare_bytes: u64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct KindNow {
    pub kind: String,
    pub bytes: u64,
    /// Its own limit, or the whole cache's where that is less or it has none
    pub limit_bytes: u64,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct GroupNow {
    pub id: String,
    pub kind: String,
    pub owner: String,
    pub key: String,
    pub bytes: u64,
    /// Stored pieces, start pieces included
    pub pieces: usize,
    /// Unix seconds of the last read or write
    pub last_used: i64,
    pub pinned: bool,
    /// Somebody watches it
    pub open: bool,
}

impl Manager {
    pub fn report(&mut self) -> Report {
        self.count_first();
        let mut groups: Vec<GroupNow> = self
            .groups
            .iter()
            .map(|(id, g)| GroupNow {
                id: id.clone(),
                kind: g.kind.clone(),
                owner: g.owner.clone(),
                key: g.key.clone(),
                bytes: g.bytes,
                pieces: g.count,
                last_used: g.used,
                pinned: g.pinned,
                open: g.open.is_some(),
            })
            .collect();
        groups.sort_by(|a, b| (b.last_used, &a.id).cmp(&(a.last_used, &b.id)));
        Report {
            limits: LimitsNow {
                total_bytes: self.limits.total,
                days: self.limits.days,
                spare_bytes: self.limits.spare,
            },
            bytes: self.stored(None),
            free_bytes: self.free(),
            kinds: KINDS
                .iter()
                .map(|kind| KindNow {
                    kind: kind.to_string(),
                    bytes: self.stored(Some(kind)),
                    limit_bytes: self.limits.of(kind),
                })
                .collect(),
            groups,
        }
    }

    /// Deletes what the filter names, pinned and watched groups too: the administrator asked for
    /// it. Who watches goes on, and the pieces are made again.
    pub fn empty(&mut self, filter: &Filter) -> Result<(), String> {
        if self.blind {
            return Err("The cache's table cannot be read, so nothing is deleted.".into());
        }
        if let Some(group) = &filter.group {
            if !self.groups.contains_key(group) {
                return Err("There is no such group in the cache.".into());
            }
        }
        self.count_first();
        let fits = |named: &Option<String>, is: &str| named.as_ref().is_none_or(|n| n == is);
        let named: Vec<(String, bool)> = self
            .groups
            .iter()
            .filter(|(id, g)| {
                fits(&filter.group, id)
                    && fits(&filter.kind, &g.kind)
                    && fits(&filter.owner, &g.owner)
            })
            .map(|(id, g)| (id.clone(), g.open.is_some()))
            .collect();
        let mut all = true;
        for (id, watched) in named {
            all &= match watched {
                true => self.empty_group(&id),
                false => self.remove_group(&id),
            };
        }
        match all {
            true => Ok(()),
            false => Err("Some files of the cache could not be deleted.".into()),
        }
    }

    /// A pinned group does not expire and is never taken away to make room
    pub fn pin(&mut self, id: &str, pinned: bool) -> Result<(), String> {
        let g = self
            .groups
            .get_mut(id)
            .ok_or("There is no such group in the cache.")?;
        g.pinned = pinned;
        // Without a row it is written with the first stored piece
        if g.row && !self.save(id) {
            return Err("This could not be saved.".into());
        }
        // Without the pin it may be more than the limits allow
        if !pinned {
            self.enforce()
        }
        Ok(())
    }
}
