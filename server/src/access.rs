//! Who may see which folders. Each request gets one library, made here for the person behind it, in
//! which the films and series of other folders do not exist. So every address answers for them as
//! it does for an id that nobody has.
use crate::{
    config::LibraryConfig,
    library::{Image, Library},
    platform,
    store::User,
    util::*,
    App,
};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    ops::Deref,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc, Mutex},
};

/// The library as one person sees it. Pictures are fetched without a sign-in, so their tags say for
/// whom they were given out.
#[derive(Clone)]
pub struct Seen {
    library: Arc<Library>,
    mark: String,
    /** Whether they may know where things are on this computer */
    pub places: bool,
}
impl Deref for Seen {
    type Target = Library;
    fn deref(&self) -> &Library {
        &self.library
    }
}
impl Seen {
    pub fn tag(&self, x: &Image) -> String {
        if self.mark.is_empty() {
            x.tag.clone()
        } else {
            format!("{}-{}", x.tag, self.mark)
        }
    }
}
/// Person -> the scan it was made from, their folders, and the result
#[derive(Default)]
pub struct Made(Mutex<HashMap<String, Kept>>);

/// The scan it was made from, the folders, and the result
type Kept = (Arc<Library>, Vec<String>, Arc<Library>);

/// What kind of file this is, by its name
fn sort(p: &Path) -> Option<u8> {
    Some(
        match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "ts" | "m2ts" | "mpg" | "mpeg"
            | "wmv" | "flv" | "ogv" | "3gp" | "mts" | "divx" | "asf" | "vob" | "m4s" | "cmfv"
            | "m4a" | "cmfa" | "aac" => 0,
            "jpg" | "jpeg" | "png" | "webp" => 1,
            "srt" | "vtt" => 2,
            "m3u8" | "mpd" => 3,
            _ => return None,
        },
    )
}
/// The id of a folder, from its kind and its place, so that a new name changes nothing
pub fn folder_id(l: &LibraryConfig) -> String {
    md5_hex(&format!("View:{}:{}", l.kind, l.path.display()))
}

impl App {
    /// For the program itself and for what only administrators may ask
    pub fn everything(&self) -> Seen {
        Seen {
            library: self.library(),
            mark: String::new(),
            places: true,
        }
    }
    pub fn library_of(&self, u: &User) -> Seen {
        let mark = self.mark(&u.id);
        Seen {
            library: u
                .limits()
                .map_or_else(|| self.library(), |f| self.only(&u.id, f)),
            mark,
            places: u.admin,
        }
    }
    /// `who`: a user's id, or nothing for somebody who has not signed in. None: there is no such
    /// user (any more).
    pub fn library_for(&self, who: &str) -> Option<Seen> {
        if !who.is_empty() {
            return self.store.user(who).map(|u| self.library_of(&u));
        }
        // Without a sign-in nobody can tell who asks, so only what everybody may see
        let all = self.store.users();
        let mut limits = all.iter().filter_map(User::limits);
        let Some(first) = limits.next() else {
            return Some(Seen {
                places: false,
                ..self.everything()
            });
        };
        let mut common = first.to_vec();
        for l in limits {
            common.retain(|f| l.contains(f))
        }
        Some(Seen {
            library: self.only("", &common),
            mark: String::new(),
            places: false,
        })
    }
    /// The person for whom a picture's address was made
    pub fn from_tag(&self, tag: &str) -> Option<User> {
        let (_, mark) = tag.rsplit_once('-')?;
        self.store
            .users()
            .into_iter()
            .find(|u| self.mark(&u.id) == mark)
    }
    fn mark(&self, user: &str) -> String {
        seal(&self.store.picture_key, user)
    }
    fn only(&self, who: &str, folders: &[String]) -> Arc<Library> {
        let base = self.library();
        let mut m = self.made.0.lock().unwrap();
        // What was made from an earlier scan is not kept in memory
        m.retain(|_, x| Arc::ptr_eq(&x.0, &base));
        if let Some(x) = m.get(who).filter(|x| x.1 == folders) {
            return x.2.clone();
        }
        let l = Arc::new(base.only(folders));
        m.insert(who.into(), (base, folders.to_vec(), l.clone()));
        l
    }
    /// Asked again and again while a film is being sent: whether this person may still have it, and
    /// is still signed in.
    /// `token`: empty when the door for media is open to all.
    pub fn still(self: &Arc<Self>, who: &str, token: &str, film: &str) -> crate::http::Still {
        let (app, who, token, film, mut seen) = (
            self.clone(),
            who.to_string(),
            token.to_string(),
            film.to_string(),
            0,
        );
        Box::new(move || {
            let now = app.store.rights.load(Ordering::SeqCst);
            if now != seen {
                if !token.is_empty() && app.store.session(&token).is_none()
                    || app.library_for(&who).is_none_or(|l| l.get(&film).is_none())
                {
                    return false;
                }
                seen = now
            }
            true
        })
    }
    /// Opens a file of the library, or nothing when it may not be sent. Looked at after it is open,
    /// so that nobody can put a link in its place in between.
    pub fn open(&self, p: &Path) -> Option<File> {
        // A file that is being replaced just now has no place for a moment
        for _ in 0..3 {
            let f = platform::open(p).ok()?;
            if let Ok(real) = platform::place(&f, p) {
                return self.may(p, &real).then_some(f);
            }
        }
        None
    }
    /// The real file behind a path of the library, for what has to open it by its name
    pub fn real(&self, p: &Path) -> Option<PathBuf> {
        platform::real(p).ok().filter(|r| self.may(p, r))
    }
    /// Whether the file `real`, asked for as `p`, may be sent. Links are followed: people link
    /// films, and whole drives. But a link out of the folders of this server counts only when it
    /// leads to a file of the same sort, a film to a film and a picture to a picture. So whoever
    /// can write into one folder cannot use a link to read the rest of the computer.
    fn may(&self, p: &Path, real: &Path) -> bool {
        // Pictures this server has fetched itself
        if p.starts_with(&self.store.pictures) {
            return true;
        }
        // Taken out of the settings first: to look at a drive that does not answer must not hold up
        // whoever changes them
        let libraries: Vec<_> = self
            .config()
            .libraries
            .iter()
            .map(|l| l.path.clone())
            .collect();
        let data = platform::real(&self.dir).ok();
        let own = data.as_ref().is_some_and(|d| real.starts_with(d));
        let within = |l: &Path| {
            real.starts_with(l) && (!own || data.as_ref().is_some_and(|d| l.starts_with(d)))
        };
        let inside = libraries.iter().any(|l| within(l))
            || libraries
                .iter()
                .any(|l| platform::real(l).is_ok_and(|r| within(&r)));
        // Some keep their films inside the folder of the server's own files. Those stay out of
        // reach all the same.
        let fits = if own {
            inside && p.extension() == real.extension()
        } else {
            inside || sort(p).is_some_and(|s| sort(real) == Some(s))
        };
        if !fits {
            log(format!(
                "not sent, because it is a link to something else outside the folders: {}",
                p.display()
            ))
        }
        fits
    }
    /// Forgets folders that are gone from the settings, so that one that comes later in the same
    /// place is a new one
    pub fn forget_folders(&self) {
        let known: Vec<_> = self.config().libraries.iter().map(folder_id).collect();
        self.store.keep_folders(&known);
        let old = |c: &crate::config::Config| c.sign_up_folders.iter().any(|f| !known.contains(f));
        if !old(&self.config()) {
            return;
        }
        self.conf
            .write()
            .unwrap()
            .sign_up_folders
            .retain(|f| known.contains(f));
        if let Ok(mut c) = crate::config::Config::load(&self.conf_path) {
            c.sign_up_folders.retain(|f| known.contains(f));
            if let Err(e) = c.save(&self.conf_path) {
                log(e)
            }
        }
    }
    /// What a request says about folders, in the names Jellyfin uses. None = all. `now`: what holds
    /// when it says nothing.
    pub fn folders_in(
        &self,
        p: &Value,
        now: Option<Vec<String>>,
    ) -> Result<Option<Vec<String>>, String> {
        let list = match &p["EnabledFolders"] {
            Value::Null => None,
            Value::Array(a) => Some(self.known_folders(a)?),
            _ => return Err("The folders are not valid.".into()),
        };
        match &p["EnableAllFolders"] {
            Value::Bool(true) => Ok(None),
            Value::Bool(false) => Ok(Some(list.or(now).unwrap_or_default())),
            Value::Null => Ok(now.map(|n| list.unwrap_or(n))),
            _ => Err("The folders are not valid.".into()),
        }
    }
    pub fn known_folders(&self, a: &[Value]) -> Result<Vec<String>, String> {
        let known: Vec<_> = self.config().libraries.iter().map(folder_id).collect();
        let mut v = vec![];
        for x in a {
            let id = x
                .as_str()
                .and_then(norm_id)
                .filter(|i| known.contains(i))
                .ok_or("There is no such folder.")?;
            if !v.contains(&id) {
                v.push(id)
            }
        }
        Ok(v)
    }
}
