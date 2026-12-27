//! What administrators can change from the web app, and from the phone app that shows the same
//! pages. The settings file is the only place where settings live: this program and the app that
//! runs it both change single values in it and leave the rest.
use crate::{
    config::{Config, LibraryConfig},
    platform, prepare,
    util::*,
    App,
};
use serde_json::{json, Value};
use std::{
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
    let items_in = |path: &Path| {
        let view = l.views().find(|v| v.path == path);
        view.map_or(0, |v| l.children(&v.id).count())
    };
    let libraries: Vec<_> = c
        .libraries
        .iter()
        .map(|x| {
            json!({
                "id": crate::access::folder_id(x),
                "name": x.name,
                "kind": x.kind,
                "path": x.path,
                "items": items_in(&x.path),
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
    })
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
        match k.as_str() {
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
                let mut new: Vec<LibraryConfig> = vec![];
                for x in v.as_array().ok_or("The folders are not valid.")? {
                    let s = |k: &str| x[k].as_str().unwrap_or("").trim().to_string();
                    let (name, kind, path) = (s("name"), s("kind"), s("path"));
                    if name.is_empty() || name.chars().count() > 60 {
                        return Err("Give each folder a name of up to 60 characters.".into());
                    }
                    if kind != "movies" && kind != "tvshows" {
                        return Err("Folders hold films or series.".into());
                    }
                    // A folder that is there already may stay, also when its card is out of the
                    // phone just now
                    let path = if c.libraries.iter().any(|o| o.path == Path::new(&path)) {
                        PathBuf::from(&path)
                    } else {
                        allowed(app, &path)?
                    };
                    if new.iter().any(|o| o.path == path) {
                        return Err("This folder is already in the list.".into());
                    }
                    new.push(LibraryConfig { name, kind, path });
                }
                c.libraries = new;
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
