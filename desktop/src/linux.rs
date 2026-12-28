//! What a person sees on Linux: a small window while the server runs, made by the desktop's own
//! zenity or kdialog. In a terminal: text.
use crate::{
    server::{answers, elsewhere, Server, OLD_PORT, PORT},
    Places, Running, NAME,
};
use std::{
    fs,
    io::{IsTerminal, Write},
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc, Arc,
    },
};

/// The media server as a service of the whole computer, from the .deb and .rpm packages
const SERVICE: &str = "/run/crabaret-server";
const SERVICE_DATA: &str = "/var/lib/crabaret-server";
const SERVICE_USER: &str = "crabaret-server";

pub fn data() -> Option<PathBuf> {
    let set = |k| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    Some(
        set("XDG_DATA_HOME")
            .or_else(|| Some(set("HOME")?.join(".local/share")))?
            .join("crabaret"),
    )
}
pub fn make_folder(p: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(p)
}
pub fn write_private(p: &Path, b: &[u8]) -> std::io::Result<()> {
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(p)?
        .write_all(b)
}
/// On Linux the settings file is closed to other users, and nothing more is done
pub fn secret(_: &Path, _: fn() -> [u8; 32]) -> Option<[u8; 32]> {
    None
}
pub fn hide(_: &mut Command) {}
pub fn kill(process: u32) {
    // SAFETY: `kill` takes two numbers and touches no memory. A process that is gone only makes it
    // fail.
    unsafe {
        libc::kill(process as i32, libc::SIGKILL);
    }
}
/// Ending the first start closes the media server's input, which stops it
pub fn ask_to_stop(_: &Path, r: Option<&Running>) {
    if let Some(r) = r.filter(|r| r.process > 1) {
        // SAFETY: `kill` takes two numbers and touches no memory. A process that is gone only makes
        // it fail.
        unsafe {
            libc::kill(r.process as i32, libc::SIGTERM);
        }
    }
}
/// The address of the service, when that runs. Two servers on one computer would only confuse.
pub fn service() -> Option<String> {
    if !Path::new(SERVICE).is_dir() {
        return None;
    }
    [PORT, OLD_PORT]
        .into_iter()
        .find(|p| answers(*p))
        .map(|p| format!("http://localhost:{p}/"))
}

fn screen() -> bool {
    ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}
fn terminal() -> bool {
    std::io::stderr().is_terminal()
}
fn quiet(c: &mut Command) -> &mut Command {
    c.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}
pub fn open(address: &str) {
    if !screen()
        || quiet(Command::new("xdg-open").arg(address))
            .status()
            .is_ok_and(|s| s.success())
    {
        return;
    }
    for b in ["gio", "firefox", "chromium", "google-chrome"] {
        let mut c = Command::new(b);
        if b == "gio" {
            c.arg("open");
        }
        if quiet(c.arg(address)).spawn().is_ok() {
            return;
        }
    }
}
pub fn show(_: &Path) {}
pub fn tell(text: &str) {
    if terminal() || !screen() {
        eprintln!("{text}");
        return;
    }
    let done = |r: std::io::Result<ExitStatus>| r.is_ok();
    let _ = done(
        quiet(Command::new("zenity").args([
            "--error",
            "--no-markup",
            "--title",
            NAME,
            "--text",
            text,
        ]))
        .status(),
    ) || done(
        quiet(Command::new("kdialog").args(["--title", NAME, "--error", text])).status(),
    ) || done(quiet(Command::new("notify-send").args([NAME, text])).status());
}
/// A window with two buttons. It goes away with this program.
fn window(text: &str) -> Option<std::process::Child> {
    let start = |c: &mut Command| {
        // SAFETY: The closure runs in the new process between fork and exec, where only very little
        // is allowed. `prctl` is a bare system call, which is allowed, and the closure does nothing
        // else: no memory is asked for and no lock is taken.
        unsafe {
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        quiet(c).spawn().ok()
    };
    start(Command::new("zenity").args([
        "--question",
        "--no-markup",
        "--title",
        NAME,
        "--ok-label",
        "Open in browser",
        "--cancel-label",
        "Stop server",
        "--text",
        text,
    ]))
    .or_else(|| {
        start(Command::new("kdialog").args([
            "--title",
            NAME,
            "--yes-label",
            "Open in browser",
            "--no-label",
            "Stop server",
            "--yesno",
            text,
        ]))
    })
}
pub fn run(p: &Places, silent: bool) -> Result<(), String> {
    let server = Arc::new(Server::new());
    if terminal() || silent || !screen() {
        let shown = std::cell::Cell::new(false);
        // Ctrl+C reaches the media server too, which then ends by itself
        return server.run(p, terminal(), &|r| {
            if shown.replace(true) || silent {
                return;
            }
            eprintln!(
                "\n{NAME} is running. Stop it with Ctrl+C.\nOn this computer:   {}\nOther \
                devices:      {}\n",
                r.address(),
                elsewhere(r.port)
            );
            if screen() {
                open(&r.address())
            } else {
                eprintln!(
                    "Without a screen, stop it and create the first user with: crabaret-server \
                --add-user <username>\n"
                )
            }
        });
    }
    // The window belongs to this thread and the server to another
    let (say, hear) = mpsc::channel();
    std::thread::scope(|s| {
        let (window_now, sv) = (Arc::new(AtomicU32::new(0)), server.clone());
        let w = window_now.clone();
        let end = s.spawn(move || {
            let r = sv.run(p, false, &|r| {
                say.send((r.address(), r.port)).ok();
            });
            drop(say);
            let n = w.swap(1, Ordering::SeqCst);
            if n > 1 {
                // SAFETY: `kill` takes two numbers and touches no memory. A process that is gone
                // only makes it fail.
                unsafe {
                    libc::kill(n as i32, libc::SIGTERM);
                }
            }
            r
        });
        if let Ok((mut address, port)) = hear.recv() {
            open(&address);
            loop {
                let text = format!(
                    "Crabaret Server is running while this window is open. You can minimise \
                    it.\n\nOther devices at home open {} in a browser.",
                    elsewhere(port)
                );
                let Some(mut c) = window(&text) else {
                    quiet(Command::new("notify-send").args([
                        NAME,
                        "The server is running. To stop it, right-click it in the list of \
                        apps, or run it with --stop.",
                    ]))
                    .status()
                    .ok();
                    break;
                };
                if window_now.swap(c.id(), Ordering::SeqCst) == 1 {
                    c.kill().ok();
                    c.wait().ok();
                    break;
                }
                let chosen = c.wait();
                if window_now.swap(0, Ordering::SeqCst) == 1 {
                    break;
                }
                if let Some((a, _)) = hear.try_iter().last() {
                    address = a
                }
                if !chosen.is_ok_and(|s| s.success()) {
                    server.stop();
                    break;
                }
                open(&address);
            }
        }
        end.join()
            .unwrap_or_else(|_| Err("Crabaret Server stopped because of a mistake in it.".into()))
    })
}
/// With root rights and an installed service: for the service. Otherwise for this person's own
/// server.
pub fn add_user(name: &str) -> Result<(), String> {
    let ask = || {
        if std::io::stdin().is_terminal() {
            eprint!("Password (it is shown while you type): ")
        }
    };
    // SAFETY: `geteuid` takes nothing, touches no memory and cannot fail.
    let mut c = if unsafe { libc::geteuid() } == 0 && Path::new(SERVICE_DATA).is_dir() {
        if Path::new(SERVICE).is_dir() {
            return Err("Stop the service first: systemctl stop crabaret-server".into());
        }
        let mut c = Command::new("runuser");
        c.args(["-u", SERVICE_USER, "--"])
            .arg(crate::program()?.1)
            .args(["--data", SERVICE_DATA]);
        c
    } else {
        let p = crate::places()?;
        if crate::only_one(&p.data)?.is_none() {
            return Err("Stop the server first.".into());
        }
        let mut c = Command::new(&p.server);
        c.arg("--data").arg(&p.data);
        c
    };
    ask();
    match c.args(["--add-user", name]).status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => std::process::exit(1),
        Err(e) => Err(e.to_string()),
    }
}
