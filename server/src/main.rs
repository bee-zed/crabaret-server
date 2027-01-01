//! The start of the program: the command line, the `App` that everything shares, scanning, and
//! stopping.
#![recursion_limit = "256"]
mod access;
mod addon;
mod api;
mod avi;
mod blurhash;
mod blurring;
mod brand;
mod cache;
mod charsets;
mod config;
mod connections;
mod details;
mod disc;
mod discovery;
mod dto;
mod embedded;
mod ffmpeg;
mod guard;
mod headers;
mod http;
mod install;
mod joining;
mod keyframes;
mod length;
mod library;
mod live;
mod metrics;
mod mkv;
mod numbers;
mod pack;
mod picture;
mod platform;
mod playback;
mod portraits;
mod prepare;
mod probe;
mod query;
mod rows;
mod running;
mod seasons;
mod settings;
mod skipped;
mod socket;
mod speeds;
mod store;
mod subtitles;
mod tags;
#[cfg(test)]
mod testapi;
#[cfg(test)]
mod testfilms;
#[cfg(test)]
mod tests_of_kinds;
mod tracks;
mod tries;
mod ts;
mod update;
mod util;

use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::Ipv4Addr,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, RwLock, RwLockReadGuard,
    },
};
use util::*;

/// What is known about a signed-in app while the server runs
#[derive(Clone, Default)]
pub struct Live {
    pub capabilities: Option<Value>,
    pub address: String,
    pub reported: i64,
    pub saved: i64,
    pub playing: Option<Value>,
}
/// An app that says nothing for this long is no longer playing, as in Jellyfin
const IDLE: i64 = 5 * 60 * TICKS;
/// A film on pause may be quiet for longer: our own app says nothing while it is paused
pub const PAUSED: i64 = 15 * 60 * TICKS;
impl Live {
    /// What the app plays. An app that was closed or lost its connection never says that it
    /// stopped, so what it said last counts only for a while.
    pub fn now_playing(&self) -> Option<&Value> {
        let p = self.playing.as_ref()?;
        let most = if p["IsPaused"] == true { PAUSED } else { IDLE };
        (now() - self.reported < most).then_some(p)
    }
}
pub struct App {
    pub store: store::Store,
    pub dir: PathBuf,
    pub web: Option<PathBuf>,
    pub live: RwLock<HashMap<String, Live>>,
    pub news: tokio::sync::broadcast::Sender<(&'static str, Value)>,
    pub scanning: AtomicBool,
    /// a new list of films is there, whose pictures may need placeholders
    pub unblurred: tokio::sync::Notify,
    /// how the online search for posters and descriptions is going
    pub details: Mutex<Value>,
    looking: AtomicBool,
    look_again: AtomicBool,
    again: AtomicBool,
    /// start and end of the last scan
    pub scanned: Mutex<(i64, i64)>,
    pub control: Option<String>,
    pub stop: tokio::sync::Notify,
    pub started: i64,
    /// where folders may be chosen
    pub roots: Vec<PathBuf>,
    /// what the phone is converting: name, percent, why not
    pub converting: Mutex<Value>,
    /// the films that are converted while somebody watches them
    pub watching: Mutex<Vec<live::Live>>,
    /// the FFmpeg that converts films' sound, if there is one
    pub converter: addon::Converter,
    /// How fast pictures are converted here, by their size
    pub speeds: Arc<speeds::Speeds>,
    /// what was converted, kept for the next time
    pub cache: cache::Cache,
    /// films the phone has turned out not to manage
    pub unfit: Mutex<std::collections::HashMap<String, String>>,
    pub changing: Mutex<()>,
    /// libraries of people who may not see every folder
    pub made: access::Made,
    /// the start option --allow-set-up, until it is used
    pub set_up: AtomicBool,
    /// from the program that opens the browser on this computer: whoever has it here may create the
    /// first administrator
    pub set_up_key: Option<String>,
    /// whatever runs this program starts it again after code 10
    pub restarts: bool,
    pub joins: joining::Limits,
    pub tries: tries::Tries,
    pub updates: update::Updates,
    restart: AtomicBool,
    conf: RwLock<config::Config>,
    pub conf_path: PathBuf,
    lib: RwLock<Arc<library::Library>>,
}
impl App {
    /// A server that has read nothing yet. What the start options say is set by the caller.
    pub fn new(store: store::Store, dir: PathBuf, c: config::Config, conf_path: PathBuf) -> App {
        let converter = addon::Converter::new(&dir);
        let speeds = Arc::new(speeds::Speeds::new(&dir));
        let cache = cache::Cache::start(
            &dir.join("server.db"),
            cache::folder(&dir),
            cache::World::real(),
            cache::Limits::from_config(&c),
        );
        App {
            store,
            dir,
            web: None,
            live: Default::default(),
            news: tokio::sync::broadcast::channel(32).0,
            scanning: AtomicBool::new(false),
            unblurred: Default::default(),
            details: Mutex::new(Value::Null),
            looking: AtomicBool::new(false),
            look_again: AtomicBool::new(false),
            again: AtomicBool::new(false),
            scanned: Mutex::new((0, 0)),
            control: None,
            stop: tokio::sync::Notify::new(),
            started: now(),
            roots: settings::roots(),
            converting: Mutex::new(Value::Null),
            watching: Default::default(),
            converter,
            speeds,
            cache,
            unfit: Default::default(),
            changing: Mutex::new(()),
            made: Default::default(),
            set_up: AtomicBool::new(false),
            set_up_key: None,
            restarts: false,
            joins: Default::default(),
            tries: Default::default(),
            updates: Default::default(),
            restart: AtomicBool::new(false),
            conf: RwLock::new(c),
            conf_path,
            lib: Default::default(),
        }
    }
    pub fn config(&self) -> RwLockReadGuard<'_, config::Config> {
        self.conf.read().unwrap()
    }
    pub fn library(&self) -> Arc<library::Library> {
        self.lib.read().unwrap().clone()
    }
    pub fn tell(&self, kind: &'static str, data: Value) {
        let _ = self.news.send((kind, data));
    }
    pub fn task(&self) -> Value {
        let (a, b) = *self.scanned.lock().unwrap();
        let mut v = json!({
            "Name": "Scan Media Library",
            "State": if self.scanning.load(Ordering::Relaxed) { "Running" } else { "Idle" },
            "Id": api::SCAN_TASK,
            "Triggers": [],
            "Description": "Looks for new, changed and removed files.",
            "Category": "Library",
            "IsHidden": false,
            "Key": "RefreshLibrary",
        });
        if b > 0 {
            v["LastExecutionResult"] = json!({
                "StartTimeUtc": iso(a),
                "EndTimeUtc": iso(b),
                "Status": "Completed",
                "Name": "Scan Media Library",
                "Key": "RefreshLibrary",
                "Id": api::SCAN_TASK,
            })
        }
        v
    }
    /// Reads the settings again, then the folders. A new port needs a restart.
    pub fn reload(self: &Arc<Self>) -> Result<(), String> {
        let (port, address) = (self.config().port, self.config().address.clone());
        let new = config::Config {
            port,
            address,
            ..config::Config::load(&self.conf_path)?
        };
        self.cache.set_limits(cache::Limits::from_config(&new));
        *self.conf.write().unwrap() = new;
        self.forget_folders();
        self.scan();
        Ok(())
    }
    /// Ends with the code that asks for a new start. The answer to the present request goes out
    /// first.
    pub fn start_again(self: &Arc<Self>) {
        let app = self.clone();
        self.restart.store(true, Ordering::SeqCst);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            app.stop.notify_one()
        });
    }
    /// Somebody asks for a scan: also what was left alone gets another try
    pub fn scan_all(self: &Arc<Self>) {
        self.store.reading.try_all();
        self.scan()
    }
    /// Starts a scan. If one is running, another follows it.
    pub fn scan(self: &Arc<Self>) {
        if self.scanning.swap(true, Ordering::SeqCst) {
            self.again.store(true, Ordering::SeqCst);
            return;
        }
        let app = self.clone();
        tokio::task::spawn_blocking(move || loop {
            app.again.store(false, Ordering::SeqCst);
            let from = now();
            app.tell("ScheduledTasksInfo", json!([app.task()]));
            app.read_folders();
            *app.scanned.lock().unwrap() = (from, now());
            app.scanning.store(false, Ordering::SeqCst);
            app.tell("ScheduledTasksInfo", json!([app.task()]));
            if !app.again.load(Ordering::SeqCst) || app.scanning.swap(true, Ordering::SeqCst) {
                app.look_up();
                break;
            }
        });
    }
    pub fn read_folders(&self) {
        // One at a time, so that the last one to begin is the one that counts
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        // What the server may have died of is read at the end, when all the rest is there
        if self.read_once(false) {
            self.read_once(true);
        }
    }
    fn read_once(&self, last: bool) -> bool {
        let from = now();
        let libs = self.config().libraries.clone();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            library::scan(&libs, &self.store, last, &|| false)
        })) {
            Ok(Some(l)) => {
                for p in &l.problems {
                    log(format!("cannot read {p}"))
                }
                let old = self.library();
                let ids = |a: &library::Library, b: &library::Library| {
                    a.items()
                        .filter(|i| b.get(&i.id).is_none())
                        .map(|i| i.id.clone())
                        .collect::<Vec<_>>()
                };
                let (added, gone) = (ids(&l, &old), ids(&old, &l));
                let look = |i: &library::Item| {
                    (
                        i.name.clone(),
                        i.primary.as_ref().map(|p| p.tag.clone()),
                        i.overview.clone(),
                    )
                };
                let updated: Vec<_> = l
                    .items()
                    .filter(|i| old.get(&i.id).is_some_and(|o| look(o) != look(i)))
                    .map(|i| i.id.clone())
                    .collect();
                log(format!(
                    "scan finished: {} items, {} new, {} gone, {} changed, {} ms",
                    l.items().count(),
                    added.len(),
                    gone.len(),
                    updated.len(),
                    (now() - from) / 10_000
                ));
                if l.problems.is_empty() {
                    embedded::tidy(&self.dir, |id| l.get(id).is_some());
                    prepare::tidy(&self.dir, &l);
                    blurring::tidy(&self.store, &l);
                    self.tidy_cache(&old, &l)
                }
                let views: Vec<_> = l.views().map(|v| v.id.clone()).collect();
                // For whom each change is, as not everybody may see every folder. Taken out again
                // before it is sent.
                let homes: serde_json::Map<_, _> = added
                    .iter()
                    .chain(&gone)
                    .chain(&updated)
                    .map(|i| {
                        (
                            i.clone(),
                            json!(l
                                .homes(i)
                                .into_iter()
                                .chain(old.homes(i))
                                .collect::<Vec<_>>()),
                        )
                    })
                    .collect();
                let later = l.later;
                *self.lib.write().unwrap() = Arc::new(l);
                self.unblurred.notify_one();
                if !added.is_empty() || !gone.is_empty() || !updated.is_empty() {
                    self.tell(
                        "LibraryChanged",
                        json!({
                            "FoldersAddedTo": [],
                            "FoldersRemovedFrom": [],
                            "ItemsAdded": added,
                            "ItemsRemoved": gone,
                            "ItemsUpdated": updated,
                            "CollectionFolders": views,
                            "IsEmpty": false,
                            "Homes": homes,
                        }),
                    )
                }
                later
            }
            _ => {
                log(
                    "the scan stopped because of a mistake in this program; the earlier \
                    library stays",
                );
                false
            }
        }
    }
    /// Forgets what the cache has of films that are gone or have changed. Only after a scan that
    /// could read every folder.
    fn tidy_cache(&self, old: &library::Library, new: &library::Library) {
        // Of another size, so it is not the same file. A file of which only the time changed is
        // left to the cache, which looks into it when it is next watched.
        for i in new.items() {
            if old.get(&i.id).is_some_and(|o| o.size != i.size) {
                self.cache.forget_owner(&i.id)
            }
        }
        // While some files are still to be read, the list may not be whole
        if !new.later {
            let items = new.items().map(|i| i.id.clone()).collect();
            self.cache.keep_only(items)
        }
    }
    /// Looks online for what the folders do not say. One search at a time.
    pub fn look_up(self: &Arc<Self>) {
        let key = self.config().tmdb_key.trim().to_string();
        if key.is_empty() {
            *self.details.lock().unwrap() = Value::Null;
            return;
        }
        self.look_again.store(true, Ordering::SeqCst);
        if self.looking.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        tokio::task::spawn_blocking(move || loop {
            app.look_again.store(false, Ordering::SeqCst);
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                details::run(&app, &key, &|| app.read_folders())
            }));
            if r.is_err() {
                log("the online search stopped because of a mistake in this program")
            }
            app.looking.store(false, Ordering::SeqCst);
            // Somebody may have asked in the meantime
            if !app.look_again.load(Ordering::SeqCst) || app.looking.swap(true, Ordering::SeqCst) {
                break;
            }
        });
    }
    /// Positions that were only in memory go to disk
    fn flush(&self) {
        for (t, l) in self.live.read().unwrap().iter() {
            if let Some((s, i)) = self.store.session(t).zip(
                l.playing
                    .as_ref()
                    .and_then(|p| norm_id(p["ItemId"].as_str()?)),
            ) {
                self.store
                    .set_data(&s.user, &i, self.store.data(&s.user, &i), true)
            }
        }
    }
}

const HELP: &str = "\
media-server --data <folder> [--config <file>] [--web <folder>] [--port <number>] \
[--address <address>] [--allow-set-up] [--restarts] [--stop-with-parent]
  --data    where users, progress and settings are kept
  --config  settings file (default: config.json in the data folder)
  --web     the web app to serve at /web/
  --port    overrides the port in the settings
  --address overrides the address in the settings: the only one to listen on, for example 127.0.0.1
  --allow-set-up  while there is no administrator, let the first one be created \
in the web app or on another device
  --restarts  whatever runs this program starts it again when it ends with code 10
  --stop-with-parent  end when standard input closes
media-server --data <folder> --add-user <username>    \
adds a user; the password is read from standard input
The environment variable MODULE_TOKEN turns on the \
control addresses under /_module/ for this device.
SET_UP_KEY (32 characters or more) lets this computer \
create the first administrator at http://localhost:<port>/Crabaret/Start/<key>";
fn fail(code: i32, m: impl std::fmt::Display) -> ! {
    eprintln!("{} {m}", &iso(now())[..19]);
    std::process::exit(code)
}

fn main() {
    // For checking by hand: the subtitles of track n, through the film's index or, with "slow",
    // without it
    if let [_, what, film, n, how @ ..] = &std::env::args().collect::<Vec<_>>()[..] {
        if what == "--subtitles" {
            match n
                .parse()
                .ok()
                .and_then(|n| embedded::show(film.into(), n, how.is_empty()))
            {
                Some(t) => print!("{t}"),
                None => {
                    eprintln!("no text there");
                    std::process::exit(1)
                }
            }
            return;
        }
    }
    let mut a = std::env::args().skip(1);
    let (
        mut data,
        mut conf,
        mut web,
        mut port,
        mut address,
        mut parent,
        mut add,
        mut set_up,
        mut restarts,
    ) = (None, None, None, None, None, false, None, false, false);
    while let Some(k) = a.next() {
        let mut v = || {
            a.next()
                .unwrap_or_else(|| fail(2, format!("{k} needs a value\n{HELP}")))
        };
        match k.as_str() {
            "--data" => data = Some(PathBuf::from(v())),
            "--config" => conf = Some(PathBuf::from(v())),
            "--web" => web = Some(PathBuf::from(v())),
            "--port" => {
                port = Some(
                    v().parse::<u16>()
                        .unwrap_or_else(|_| fail(2, "the port must be a number up to 65535")),
                )
            }
            "--address" => address = Some(v()),
            "--add-user" => add = Some(v()),
            "--stop-with-parent" => parent = true,
            "--allow-set-up" => set_up = true,
            "--restarts" => restarts = true,
            "--version" => return println!("{}", env!("CARGO_PKG_VERSION")),
            _ => {
                println!("{HELP}");
                std::process::exit(if k == "--help" { 0 } else { 2 })
            }
        }
    }
    let Some(dir) = data else { fail(2, HELP) };
    let conf_path = conf.unwrap_or_else(|| dir.join("config.json"));
    // Before the store is opened: whether there is one tells a new server from an old one
    if port.is_none() {
        port = Some(config::settle_port(
            &conf_path,
            dir.join("server.db").exists(),
        ))
    }
    let mut c = config::Config::load(&conf_path).unwrap_or_else(|e| fail(4, e));
    c.protect(&conf_path);
    if c.locked.is_some() {
        log(
            "The saved key for posters and descriptions cannot be decrypted. Enter it again \
            under Libraries.",
        )
    }
    c.port = port.unwrap_or(c.port);
    if let Some(a) = address {
        c.address = a
    }
    let store = store::Store::open(&dir).unwrap_or_else(|e| fail(4, e));
    if let Some(n) = add {
        let mut p = String::new();
        std::io::stdin().read_line(&mut p).ok();
        let p = p.trim_end_matches(['\r', '\n']);
        if p.is_empty() {
            fail(2, "the password is empty")
        }
        let first = !store.has_administrator();
        match store.add_user(&n, "", "", p, first) {
            Ok(u) => {
                if c.set_up_from_other_devices {
                    c.set_up_from_other_devices = false;
                    if let Err(e) = c.save(&conf_path) {
                        log(e)
                    }
                }
                return println!(
                    "added {}{}",
                    u.username,
                    if u.admin { " as administrator" } else { "" }
                );
            }
            Err(e) => fail(1, e),
        }
    }
    let _ = std::fs::remove_dir_all(dir.join("watching"));
    let control = std::env::var("MODULE_TOKEN").ok().filter(|t| t.len() >= 16);
    let mut app = App::new(store, dir, c, conf_path);
    app.web = web;
    app.restarts = restarts || control.is_some();
    app.control = control;
    app.set_up = AtomicBool::new(set_up);
    app.set_up_key = std::env::var("SET_UP_KEY")
        .ok()
        .filter(|k| k.len() >= 32)
        .map(|k| k.to_lowercase());
    let app = Arc::new(app);
    // Two workers are enough: most of the time is spent waiting for the network
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(16)
        .thread_stack_size(1 << 20)
        .enable_all()
        .build()
        .unwrap_or_else(|e| fail(1, e));
    rt.block_on(run(app.clone(), parent));
    rt.shutdown_background();
    if app.restart.load(Ordering::SeqCst) {
        std::process::exit(10)
    }
}
async fn run(app: Arc<App>, parent: bool) {
    let port = app.config().port;
    let only = app.config().only().unwrap_or_else(|e| fail(4, e));
    // With one address chosen, the device itself still gets in: the program that runs this one asks
    // there
    let own = only
        .filter(|a| *a != Ipv4Addr::LOCALHOST && !a.is_unspecified())
        .map(|_| Ipv4Addr::LOCALHOST.into());
    for a in std::iter::once(only).chain(own.map(Some)) {
        match platform::listen(port, a).and_then(tokio::net::TcpListener::from_std) {
            Ok(l) => {
                tokio::spawn(connections::serve(l, app.clone()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                fail(3, format!("port {port} is already used by another program"))
            }
            Err(e) => fail(
                1,
                format!(
                    "cannot use port {port}{}: {e}",
                    a.map_or(String::new(), |a| format!(" of the address {a}"))
                ),
            ),
        }
    }
    log(format!(
        "{} {} is ready on port {port}",
        brand::NAME,
        env!("CARGO_PKG_VERSION")
    ));
    if !app.store.has_administrator()
        && (app.set_up.load(Ordering::SeqCst) || app.config().set_up_from_other_devices)
    {
        log("the first administrator can be created from another device until there is one")
    }
    app.forget_folders();
    tokio::spawn(blurring::run(app.clone()));
    app.scan();
    if app.config().discovery {
        tokio::spawn(discovery::run(app.clone()));
    }
    tokio::spawn(update::run(app.clone()));
    // It runs other programs and waits for them, so it has a thread of its own
    let a = app.clone();
    if let Ok(claim) = app.converter.claim(addon::Job::Testing) {
        std::thread::spawn(move || addon::look_for_one(&a, claim));
    }
    if parent {
        let a = app.clone();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            a.stop.notify_one()
        });
    }
    tokio::select! {
        _ = platform::asked_to_stop() => log("asked to stop"),
        _ = app.stop.notified() => log("asked to stop"),
        _ = tokio::signal::ctrl_c() => log("asked to stop"),
    }
    // FFmpeg, if it is at work, ends with the server
    live::close(&app, |_| true);
    app.store.reading.stop();
    app.flush();
    // Waited for, so that what the cache keeps in memory is written before the program ends
    app.cache.stop().await;
}
