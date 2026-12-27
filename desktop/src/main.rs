//! Crabaret Server on a computer, for people who do not use a terminal. This small program starts
//! the media server, opens the browser, and gives a way to stop. The media server is a separate
//! program and knows nothing of this one: see docs/modules.md.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod server;
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(unix, path = "linux.rs")]
mod system;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const NAME: &str = "Crabaret Server";
const HELP: &str = "\
crabaret-server             start, and open the browser
crabaret-server --quiet     start without opening anything
crabaret-server --stop      stop it
crabaret-server --add-user <username>    adds a user while it is stopped; \
the first one is the administrator
crabaret-server --version
Settings and users are kept in ~/.local/share/crabaret, or the folder named in CRABARET_DATA.";

pub struct Places {
    pub server: PathBuf,
    pub web: PathBuf,
    pub data: PathBuf,
}
/// The folder this program is in, the media server, and the web app
fn program() -> Result<(PathBuf, PathBuf, PathBuf), String> {
    // On Linux /usr/bin has a link to it. On Windows the real path would begin with \\?\, which
    // people and Notepad do not expect.
    let own = std::env::current_exe()
        .and_then(|p| {
            if cfg!(windows) {
                Ok(p)
            } else {
                fs::canonicalize(p)
            }
        })
        .map_err(|e| e.to_string())?;
    let home = own.parent().ok_or("no folder")?;
    let program = Some(home.join("program"))
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| home.into());
    let (server, web) = (
        program.join(if cfg!(windows) {
            "media-server.exe"
        } else {
            "media-server"
        }),
        program.join("web"),
    );
    if !server.is_file() || !web.is_dir() {
        return Err(format!(
            "Files are missing in {}. If you opened a zip file, unpack all of it first.",
            program.display()
        ));
    }
    Ok((home.into(), server, web))
}
fn places() -> Result<Places, String> {
    let (home, server, web) = program()?;
    let data = match std::env::var_os("CRABARET_DATA").filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None if home.join("portable.txt").is_file() => home.join("data"),
        None => system::data().ok_or("Your own folder cannot be found.")?,
    };
    system::make_folder(&data).map_err(|e| {
        format!(
            "The folder for settings cannot be made: {}\n{e}",
            data.display()
        )
    })?;
    Ok(Places { server, web, data })
}

/// What a second start has to know about the first: its process, port and key
pub struct Running {
    pub process: u32,
    pub port: u16,
    pub key: String,
}
impl Running {
    fn file(data: &Path) -> PathBuf {
        data.join("running")
    }
    pub fn read(data: &Path) -> Option<Self> {
        let t = fs::read_to_string(Self::file(data)).ok()?;
        let mut l = t.lines();
        Some(Self {
            process: l.next()?.parse().ok()?,
            port: l.next()?.parse().ok()?,
            key: l.next()?.into(),
        })
    }
    pub fn write(&self, data: &Path) {
        system::write_private(
            &Self::file(data),
            format!("{}\n{}\n{}\n", self.process, self.port, self.key).as_bytes(),
        )
        .ok();
    }
    pub fn address(&self) -> String {
        format!("http://localhost:{}/Crabaret/Start/{}", self.port, self.key)
    }
}
/// Held as long as this program runs. The system lets go of it however the program ends.
fn only_one(data: &Path) -> Result<Option<fs::File>, String> {
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data.join("lock"))
        .map_err(|e| {
            format!(
                "The folder for settings cannot be written: {}\n{e}",
                data.display()
            )
        })?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e.to_string()),
    }
}
fn stop(p: &Places) -> Result<(), String> {
    if only_one(&p.data)?.is_some() {
        return Ok(());
    }
    let r = Running::read(&p.data);
    system::ask_to_stop(&p.data, r.as_ref());
    let from = Instant::now();
    while from.elapsed() < Duration::from_secs(20) {
        if only_one(&p.data)?.is_some() && !r.as_ref().is_some_and(|r| server::answers(r.port)) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("Crabaret Server did not stop.".into())
}
fn start(quiet: bool) -> Result<(), String> {
    if let Some(a) = system::service() {
        if !quiet {
            system::open(&a)
        }
        return Ok(());
    }
    let p = places()?;
    let Some(_lock) = only_one(&p.data)? else {
        // It runs already
        if !quiet {
            if let Some(r) = Running::read(&p.data) {
                system::open(&r.address());
                system::show(&p.data)
            }
        }
        return Ok(());
    };
    let r = system::run(&p, quiet);
    fs::remove_file(Running::file(&p.data)).ok();
    r
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let r = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => start(false),
        ["--quiet"] => start(true),
        ["--stop"] => places().and_then(|p| stop(&p)),
        // For the installer, which has its own words
        ["--stop", "--quiet"] => {
            std::process::exit(places().and_then(|p| stop(&p)).is_err() as i32)
        }
        ["--version"] => {
            println!("{}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["--add-user", name] => system::add_user(name),
        _ => {
            println!("{HELP}");
            std::process::exit(if a == ["--help"] { 0 } else { 2 })
        }
    };
    if let Err(e) = r {
        system::tell(&e);
        std::process::exit(1)
    }
}
