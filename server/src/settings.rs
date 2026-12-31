//! What administrators can change from the web app, and from the phone app that shows the same
//! pages. The settings file is the only place where settings live: this program and the app that
//! runs it both change single values in it and leave the rest.
use crate::{
    config::{self, Config, LibraryConfig},
    platform, prepare,
    util::*,
    App,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc},
};

/// Places in which folders may be chosen, one per line in MODULE_ROOTS. Without it (on a computer)
/// that is every folder.
pub fn roots() -> Vec<PathBuf> {
    let given = std::env::var("MODULE_ROOTS").unwrap_or_default();
    let v: Vec<_> = given
        .lines()
        .filter(|l| !l.is_empty())
        .filter_map(|l| platform::real(Path::new(l)).ok())
        .collect();
    if given.trim().is_empty() {
        vec![platform::top()]
    } else {
        v
    }
}
/// The real folder behind a path, if it lies in one of the places and is not this program's own
fn allowed(app: &App, p: &str) -> Result<PathBuf, String> {
    let real = platform::real(Path::new(p)).map_err(|_| "This folder cannot be found or read.")?;
    let own = platform::real(&app.dir).unwrap_or_else(|_| app.dir.clone());
    if !real.is_dir() || !app.roots.iter().any(|r| real.starts_with(r)) || real.starts_with(own) {
        return Err("This folder cannot be used.".into());
    }
    Ok(real)
}
const VIDEO: [&str; 13] = [
    "mp4", "mkv", "webm", "m4v", "mov", "avi", "ts", "m3u8", "mpd", "mts", "divx", "asf", "vob",
];
/// The folders inside a folder; without a path, the places to start from
pub fn folders(app: &App, path: &str) -> Result<Value, String> {
    let entry = |p: &Path, name: String| json!({ "name": name, "path": p.to_string_lossy() });
    if path.is_empty() {
        let places = if app.roots == [PathBuf::new()] {
            platform::drives()
        } else {
            app.roots.clone()
        };
        if places.len() == 1 {
            return folders(app, &places[0].to_string_lossy());
        }
        return Ok(json!({
            "path": "",
            "parent": null,
            "videos": 0,
            "folders": places.iter().map(|r| entry(r, r.display().to_string())).collect::<Vec<_>>(),
        }));
    }
    let p = allowed(app, path)?;
    let (mut all, mut videos) = (vec![], 0);
    for e in std::fs::read_dir(&p)
        .map_err(|_| "This folder cannot be read.")?
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || e.metadata().is_ok_and(|m| platform::hidden(&m)) {
            continue;
        }
        if e.path().is_dir() {
            all.push((name.to_lowercase(), entry(&e.path(), name)))
        } else if e
            .path()
            .extension()
            .is_some_and(|x| VIDEO.contains(&x.to_string_lossy().to_lowercase().as_str()))
        {
            videos += 1
        }
    }
    all.sort_by(|a, b| a.0.cmp(&b.0));
    let top = app.roots.contains(&p);
    // Above C:\ are the other drives
    let above = if app.roots == [PathBuf::new()] {
        platform::drives().len() > 1
    } else {
        top && app.roots.len() > 1
    };
    let parent = p
        .parent()
        .filter(|_| !top)
        .map(|x| json!(x.to_string_lossy()))
        .or(above.then(|| json!("")));
    Ok(json!({
        "path": p.to_string_lossy(),
        "parent": parent,
        "videos": videos,
        "folders": all.into_iter().map(|f| f.1).collect::<Vec<_>>(),
    }))
}
pub fn show(app: &App) -> Value {
    let (c, l) = (app.config().clone(), app.library());
    let (made, _) = prepare::look(&app.dir, &l, &c);
    // The last scan may not know a new library yet
    let items_in = |id: &str| l.number_in(id);
    let libraries: Vec<_> = c
        .libraries
        .iter()
        .map(|x| {
            json!({
                "id": x.id,
                "name": x.name,
                "kind": x.kind,
                "path": x.path(),
                "paths": x.paths,
                "items": items_in(&x.id),
            })
        })
        .collect();
    json!({
        "values": {
            "serverName": c.server_name,
            "port": c.port,
            "discovery": c.discovery,
            "mediaSignIn": c.media_sign_in,
            "hasTmdbKey": !c.tmdb_key.is_empty(),
            "prepare": c.prepare,
            "prepareGb": c.prepare_gb,
            "convertLive": c.convert_live,
            "cacheGb": c.cache_gb,
            "cacheTranscodeGb": c.cache_transcode_gb,
            "cacheDays": c.cache_days,
            "cacheSpareGb": c.cache_spare_gb,
            "openSignUp": c.open_sign_up,
            "signUpApproval": c.sign_up_approval,
            "signUpAllFolders": c.sign_up_all_folders,
            "signUpFolders": c.sign_up_folders,
            "checkUpdates": c.check_updates,
            "libraries": libraries,
        },
        "waiting": app.store.waiting().len(),
        "prepared": made,
        "converting": app.converting.lock().unwrap().clone(),
        "details": app.details.lock().unwrap().clone(),
        "scan": {
            "running": app.scanning.load(Ordering::Relaxed),
            "finishedAt": app.scanned.lock().unwrap().1 / (TICKS / 1000),
            "problems": l.told(),
        },
        // Only the phone app has the chip for it, and only something that runs this program can
        // start it again
        "canPrepare": app.control.is_some(), "restartsItself": app.restarts,
        // By the phone or by FFmpeg, whether or not the owner has it switched on: the switch for
        // that is shown by this
        "canConvertLive": app.control.is_some() || app.converter.found().is_some(),
    })
}
/// One entry of the list of libraries, as it was sent
struct Sent {
    id: String,
    name: String,
    kind: String,
    folders: Vec<String>,
    /// Only `path` was sent, as scripts and older apps do, which know of one folder
    one: bool,
}
impl Sent {
    fn read(x: &Value) -> Result<Self, String> {
        let s = |k: &str| x[k].as_str().unwrap_or("").trim().to_string();
        let (id, name, kind) = (s("id"), s("name"), s("kind"));
        if name.is_empty() || name.chars().count() > 60 {
            return Err("Give each library a name of up to 60 characters.".into());
        }
        if !config::KINDS.contains(&kind.as_str()) {
            let all = config::KINDS.join(", ");
            return Err(format!("The kind of a library is one of these: {all}."));
        }
        // The full list counts where there is one, also when `path` says something else
        let (folders, one) = match &x["paths"] {
            Value::Null => (vec![s("path")], true),
            Value::Array(a) => {
                let folders = a.iter().map(|p| p.as_str().map(|p| p.trim().to_string()));
                let folders: Option<Vec<_>> = folders.collect();
                (folders.ok_or("The folders are not valid.")?, false)
            }
            _ => return Err("The folders are not valid.".into()),
        };
        if folders.is_empty() {
            return Err("A library needs a folder.".into());
        }
        Ok(Self {
            id,
            name,
            kind,
            folders,
            one,
        })
    }
}
/// The new list of libraries. `old`: the list until now. `check`: whether a folder that is new may
/// be used, and its real place.
fn libraries(
    old: &[LibraryConfig],
    v: &Value,
    check: &dyn Fn(&str) -> Result<PathBuf, String>,
) -> Result<Vec<LibraryConfig>, String> {
    let sent = v.as_array().ok_or("The folders are not valid.")?;
    let sent = sent.iter().map(Sent::read).collect::<Result<Vec<_>, _>>()?;
    // Which of the old libraries each one is: by its id, or else by its first folder
    let mut claimed = vec![false; old.len()];
    let mut was: Vec<Option<&LibraryConfig>> = vec![None; sent.len()];
    for by_id in [true, false] {
        for (n, x) in sent.iter().enumerate() {
            if was[n].is_some() {
                continue;
            }
            let found = (0..old.len()).find(|&i| {
                !claimed[i]
                    && if by_id {
                        old[i].id == x.id
                    } else {
                        old[i].path() == Path::new(&x.folders[0])
                    }
            });
            if let Some(i) = found {
                claimed[i] = true;
                was[n] = Some(&old[i]);
            }
        }
    }
    // A new library never gets the id of one that was there, or people who may see that one
    // would see this one
    let mut taken: HashSet<String> = old.iter().map(|l| l.id.clone()).collect();
    let mut new: Vec<LibraryConfig> = vec![];
    for (x, was) in sent.into_iter().zip(was) {
        let asked: Vec<PathBuf> = match was {
            // Whoever knows of one folder only does not take the others away
            Some(o) if x.one && o.path() == Path::new(&x.folders[0]) => o.paths.clone(),
            _ => x.folders.iter().map(PathBuf::from).collect(),
        };
        let mut paths: Vec<PathBuf> = vec![];
        for p in asked {
            // A folder that is there already may stay, also when its card is out of the phone
            // just now
            let path = match old.iter().flat_map(|l| &l.paths).find(|o| **o == p) {
                Some(o) => o.clone(),
                None => check(&p.to_string_lossy())?,
            };
            if paths.contains(&path) {
                return Err("This folder is already in this library.".into());
            }
            if new.iter().any(|l| l.paths.contains(&path)) {
                return Err("This folder is already in another library.".into());
            }
            paths.push(path);
        }
        let id = match was.filter(|o| o.kind == x.kind) {
            Some(o) => o.id.clone(),
            None => config::new_id(&x.kind, &paths[0], &taken),
        };
        taken.insert(id.clone());
        new.push(LibraryConfig {
            id,
            name: x.name,
            kind: x.kind,
            paths,
        });
    }
    Ok(new)
}
/// Changes only what is named. Says whether the program has to start again for it.
pub fn change(app: &Arc<App>, b: &Value) -> Result<Value, String> {
    let Some(b) = b.as_object() else {
        return Err("Nothing to change.".into());
    };
    let _one = app.changing.lock().unwrap();
    let running = app.config().clone();
    let mut c = Config::load(&app.conf_path)?;
    let mut restart = false;
    for (k, v) in b {
        let yes = || v.as_bool().ok_or_else(|| format!("{k} must be on or off."));
        let text = |most: usize| {
            v.as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| s.chars().count() <= most && !s.chars().any(char::is_control))
                .ok_or_else(|| format!("{k} is not valid."))
        };
        // Gigabytes, where nothing is a fine number: it turns the cache off
        let gb = |what: &str| {
            v.as_u64()
                .filter(|n| *n <= 2000)
                .ok_or_else(|| format!("{what} must be a whole number of GB, from 0 to 2000."))
        };
        match k.as_str() {
            "cacheGb" => c.cache_gb = gb("The most space for the cache")?,
            "cacheTranscodeGb" => {
                c.cache_transcode_gb = match v {
                    Value::Null => None,
                    _ => Some(gb("The most space for converted films")?),
                }
            }
            "cacheSpareGb" => c.cache_spare_gb = gb("The space left free")?,
            "cacheDays" => {
                c.cache_days = v
                    .as_u64()
                    .filter(|n| (1..=3650).contains(n))
                    .ok_or("The days must be a whole number from 1 to 3650.")?
            }
            "serverName" => {
                c.server_name = Some(text(60)?)
                    .filter(|s| !s.is_empty())
                    .ok_or("The name cannot be empty.")?
            }
            "tmdbKey" => {
                c.tmdb_key = text(500)?;
                c.locked = None
            }
            "mediaSignIn" => c.media_sign_in = yes()?,
            "prepare" => c.prepare = yes()?,
            "convertLive" => c.convert_live = yes()?,
            "openSignUp" => {
                let on = yes()?;
                // Each time it is turned on, people wait first, unless something else is said
                if on && !c.open_sign_up && !b.contains_key("signUpApproval") {
                    c.sign_up_approval = true
                }
                c.open_sign_up = on;
            }
            "checkUpdates" => c.check_updates = yes()?,
            "signUpApproval" => c.sign_up_approval = yes()?,
            "signUpAllFolders" => c.sign_up_all_folders = yes()?,
            "signUpFolders" => {
                c.sign_up_folders =
                    app.known_folders(v.as_array().ok_or("The folders are not valid.")?)?
            }
            "prepareGb" => {
                c.prepare_gb = v
                    .as_u64()
                    .filter(|n| (1..=2000).contains(n))
                    .ok_or("The space must be between 1 and 2000 GB.")?
            }
            "discovery" => {
                c.discovery = yes()?;
                restart |= c.discovery != running.discovery
            }
            "port" => {
                let n = v
                    .as_u64()
                    .filter(|n| (1024..=65535).contains(n))
                    .ok_or("The port must be between 1024 and 65535.")?
                    as u16;
                if n != running.port {
                    platform::listen(n, running.only().ok().flatten())
                        .map_err(|_| format!("Port {n} is used by another program."))?;
                    restart = true;
                }
                c.port = n;
            }
            "libraries" => {
                c.libraries = libraries(&c.libraries, v, &|p| allowed(app, p))?;
            }
            _ => return Err(format!("There is no setting {k}.")),
        }
    }
    c.save(&app.conf_path)?;
    app.reload()?;
    // For the program that runs this one. Everything else on this output begins with a time.
    if app.control.is_some() {
        signal("settings")
    }
    if restart && app.restarts {
        app.start_again()
    }
    Ok(json!({
        "restarting": restart && app.restarts,
        "needsRestart": restart && !app.restarts,
        "port": c.port,
    }))
}
#[cfg(test)]
mod tests {
    use super::*;

    /// What a script or the web app sends, applied to `old`. Every folder that is new is allowed.
    fn change(old: &[LibraryConfig], v: Value) -> Result<Vec<LibraryConfig>, String> {
        libraries(old, &v, &|p| Ok(PathBuf::from(p)))
    }
    fn folders(l: &LibraryConfig) -> Vec<&str> {
        l.paths.iter().map(|p| p.to_str().unwrap()).collect()
    }

    #[test]
    fn folders_come_and_go_and_the_library_stays() {
        let films = |path: &str| json!({ "name": "Films", "kind": "movies", "path": path });
        let one = change(&[], json!([films("/a")])).unwrap();
        let id = one[0].id.clone();
        assert_eq!(id, md5_hex("View:movies:/a"));
        let with = |paths: Value| json!([{ "id": id, "name": "Films", "kind": "movies", "path": "/a", "paths": paths }]);
        let two = change(&one, with(json!(["/a", "/b"]))).unwrap();
        assert_eq!((&two[0].id, folders(&two[0])), (&id, vec!["/a", "/b"]));
        // A script or an older app knows the first folder only: the others stay
        let same = change(&two, json!([films("/a")])).unwrap();
        assert_eq!(same, two);
        // The first folder goes, while `path` still names it
        let moved = change(&two, with(json!(["/b"]))).unwrap();
        assert_eq!((&moved[0].id, folders(&moved[0])), (&id, vec!["/b"]));
        // A new library in the folder it began with is another one
        let both = change(
            &moved,
            json!([moved[0], { "name": "Old", "kind": "movies", "path": "/a" }]),
        )
        .unwrap();
        assert_eq!(both[0].id, id);
        assert_ne!(both[1].id, id);
        // Also when the first one is taken away in the same step
        let other = change(&moved, json!([films("/a")])).unwrap();
        assert_ne!(other[0].id, id);
        // Series instead of films is another library
        let kind = json!([{ "id": id, "name": "Films", "kind": "tvshows", "paths": ["/b"] }]);
        assert_ne!(change(&moved, kind).unwrap()[0].id, id);
    }

    #[test]
    fn the_five_kinds_are_taken_and_no_other() {
        let of = |kind: &str| change(&[], json!([{ "name": "A", "kind": kind, "path": "/a" }]));
        for kind in ["movies", "tvshows", "homevideos", "musicvideos", "mixed"] {
            assert_eq!(of(kind).unwrap()[0].kind, kind);
        }
        for kind in ["books", "", "Movies"] {
            assert_eq!(
                of(kind).unwrap_err(),
                "The kind of a library is one of these: movies, tvshows, homevideos, \
                 musicvideos, mixed."
            );
        }
    }

    #[test]
    fn a_folder_is_in_one_library_once() {
        let twice = json!([{ "name": "Films", "kind": "movies", "paths": ["/a", "/a/"] }]);
        assert_eq!(
            change(&[], twice).unwrap_err(),
            "This folder is already in this library."
        );
        let two = json!([
            { "name": "Films", "kind": "movies", "paths": ["/a", "/b"] },
            { "name": "More", "kind": "movies", "path": "/b" },
        ]);
        assert_eq!(
            change(&[], two).unwrap_err(),
            "This folder is already in another library."
        );
        let none = json!([{ "name": "Films", "kind": "movies", "paths": [] }]);
        assert_eq!(change(&[], none).unwrap_err(), "A library needs a folder.");
        // A folder inside another one is allowed, as between two libraries
        let inside = json!([{ "name": "Films", "kind": "movies", "paths": ["/a", "/a/b"] }]);
        assert!(change(&[], inside).is_ok());
    }
}
