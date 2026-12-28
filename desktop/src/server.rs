//! Runs the media server as a child: starts it, watches it, starts it again when it asks for that,
//! and stops it.
use crate::{system, Places, Running};
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket},
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

pub const PORT: u16 = 16192;
/// Servers up to 0.4.1 keep it. The media server decides the same way, see config.rs there.
pub const OLD_PORT: u16 = 8096;
/// What the media server says by the way it ends
const AGAIN: i32 = 10;
const PORT_IN_USE: i32 = 3;

fn random() -> [u8; 32] {
    let mut b = [0; 32];
    getrandom::getrandom(&mut b).expect("the system has no random numbers");
    b
}
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The media server's answer to "are you ready"
pub fn answers(port: u16) -> bool {
    let ask = || -> std::io::Result<bool> {
        let mut s = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Duration::from_secs(1),
        )?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        s.write_all(
            b"GET /_module/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )?;
        let mut t = String::new();
        s.take(4096).read_to_string(&mut t)?;
        Ok(t.starts_with("HTTP/1.1 200") && t.contains("\"ok\":true"))
    };
    ask().unwrap_or(false)
}
/// Where other devices at home reach this computer. Nothing is sent: the system only says which of
/// its addresses it would use.
pub fn elsewhere(port: u16) -> String {
    let own = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|s| {
            s.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
            s.local_addr()
        })
        .ok()
        .filter(|a| !a.ip().is_loopback() && !a.ip().is_unspecified());
    format!(
        "http://{}:{port}",
        own.map_or("<address of this computer>".into(), |a| a.ip().to_string())
    )
}
fn free(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(300),
    )
    .is_err()
        && TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).is_ok()
}
fn port(data: &Path) -> u16 {
    fs::read(data.join("config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| u16::try_from(v["port"].as_u64()?).ok())
        .unwrap_or(if used(data) { OLD_PORT } else { PORT })
}
fn used(data: &Path) -> bool {
    data.join("config.json").exists() || data.join("server.db").exists()
}
/// At the very first start another program may have the usual port. Then the next free one is taken
/// and written down.
fn first_port(data: &Path) -> std::io::Result<()> {
    let f = data.join("config.json");
    if used(data) || free(PORT) {
        return Ok(());
    }
    match (PORT + 1..PORT + 20).find(|p| free(*p)) {
        Some(p) => system::write_private(&f, format!("{{\"port\":{p}}}").as_bytes()),
        None => Ok(()),
    }
}

/// The way to the running media server: closing its input stops it
struct Line {
    stdin: Option<ChildStdin>,
    process: u32,
}
pub struct Server {
    line: Mutex<Option<Line>>,
    stopping: AtomicBool,
    wake: Condvar,
    key: String,
}
impl Server {
    pub fn new() -> Self {
        Self {
            line: Mutex::new(None),
            stopping: AtomicBool::new(false),
            wake: Condvar::new(),
            key: hex(&random()),
        }
    }
    /// The media server ends by itself when its input closes, after writing down where everybody
    /// was
    pub fn stop(self: &Arc<Self>) {
        let mut l = self.line.lock().unwrap();
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(l) = l.as_mut() {
            l.stdin = None
        }
        self.wake.notify_all();
        // One that hangs is ended after a while
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(8));
            if let Some(l) = me.line.lock().unwrap().as_ref() {
                system::kill(l.process)
            }
        });
    }
    fn stopped(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }
    fn begin(&self, p: &Places, loud: bool) -> Result<Child, String> {
        let mut c = Command::new(&p.server);
        c.arg("--data")
            .arg(&p.data)
            .arg("--web")
            .arg(&p.web)
            .args(["--restarts", "--stop-with-parent"])
            .env("SET_UP_KEY", &self.key)
            .env_remove("MODULE_TOKEN")
            .stdin(Stdio::piped());
        if let Some(s) = system::secret(&p.data, random) {
            c.env("MODULE_SECRET", hex(&s));
        }
        if !loud {
            let log = p.data.join("server.log");
            if fs::metadata(&log).is_ok_and(|m| m.len() > 1 << 20) {
                fs::rename(&log, p.data.join("server.old.log")).ok();
            }
            let f = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log)
                .map_err(|e| format!("The log cannot be written: {e}"))?;
            c.stdout(f.try_clone().map_err(|e| e.to_string())?)
                .stderr(f);
        }
        system::hide(&mut c);
        let mut l = self.line.lock().unwrap();
        let mut child = c.spawn().map_err(|e| {
            format!(
                "The media server cannot be started: {}\n{e}",
                p.server.display()
            )
        })?;
        *l = Some(Line {
            stdin: child.stdin.take().filter(|_| !self.stopped()),
            process: child.id(),
        });
        Ok(child)
    }
    /// Runs until it is stopped or cannot go on. `ready` is called each time the server answers,
    /// with its address.
    pub fn run(&self, p: &Places, loud: bool, ready: &dyn Fn(&Running)) -> Result<(), String> {
        first_port(&p.data).map_err(|e| format!("The settings cannot be saved: {e}"))?;
        let (mut worked, mut failed) = (false, 0);
        while !self.stopped() {
            let r = Running {
                process: std::process::id(),
                port: port(&p.data),
                key: self.key.clone(),
            };
            r.write(&p.data);
            // Another server on the port would answer in the place of ours, which will find the
            // port taken and end. `answers` cannot tell the two apart, so it is asked first.
            let taken = answers(r.port);
            let mut c = self.begin(p, loud)?;
            let from = Instant::now();
            while from.elapsed() < Duration::from_secs(60) && !self.stopped() {
                if c.try_wait().map_err(|e| e.to_string())?.is_some() {
                    break;
                }
                if !taken && answers(r.port) {
                    worked = true;
                    ready(&r);
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let code = c.wait().map_err(|e| e.to_string())?.code();
            *self.line.lock().unwrap() = None;
            if self.stopped() {
                break;
            }
            if from.elapsed() > Duration::from_secs(300) {
                failed = 0
            }
            if code == Some(AGAIN) {
                continue;
            }
            let last = || {
                fs::read_to_string(p.data.join("server.log"))
                    .ok()
                    .and_then(|t| t.lines().last().map(String::from))
                    .unwrap_or_default()
            };
            if code == Some(PORT_IN_USE) {
                return Err(format!(
                    "Another program already uses port {}.\n\nStop that program, or choose \
                    another port in this file:\n{}",
                    r.port,
                    p.data.join("config.json").display()
                ));
            }
            if !worked || failed >= 5 {
                return Err(format!(
                    "The media server stopped by itself.\n\n{}\n\nMore is in {}",
                    last(),
                    p.data.join("server.log").display()
                ));
            }
            // Something broke while it ran: again after a pause that grows
            let pause = Duration::from_secs([2, 5, 15, 60, 300][failed]);
            failed += 1;
            let _wait = self
                .wake
                .wait_timeout_while(self.line.lock().unwrap(), pause, |_| !self.stopped())
                .unwrap();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_taken_port_is_not_free() {
        let l = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let p = l.local_addr().unwrap().port();
        assert!(!free(p) && !answers(p));
        drop(l);
        assert!(free(p));
    }
    #[cfg(unix)]
    #[test]
    fn another_server_on_the_port_is_not_taken_for_ours() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("desktop-{}", hex(&random()[..4])));
        fs::create_dir_all(&d).unwrap();
        // The other server: it answers as ready for as long as the test runs
        let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = other.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut s in other.incoming().flatten() {
                let _ = s.read(&mut [0; 512]);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n{\"ok\":true}");
            }
        });
        // Ours: it takes a moment and then finds the port taken
        let program = d.join("server.sh");
        fs::write(
            &program,
            format!("#!/bin/sh\nsleep 1\nexit {PORT_IN_USE}\n"),
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(d.join("config.json"), format!(r#"{{"port":{port}}}"#)).unwrap();
        let places = Places {
            server: program,
            web: d.clone(),
            data: d.clone(),
        };
        let ready = std::cell::Cell::new(false);
        let end = Arc::new(Server::new()).run(&places, false, &|_| ready.set(true));
        assert!(!ready.get());
        assert!(end.unwrap_err().contains("already uses port"));
        fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn the_port_comes_from_the_settings() {
        let d = std::env::temp_dir().join(format!("desktop-{}", hex(&random()[..4])));
        fs::create_dir_all(&d).unwrap();
        assert_eq!(port(&d), PORT);
        fs::write(d.join("config.json"), "{}").unwrap();
        assert_eq!(port(&d), OLD_PORT);
        fs::write(d.join("config.json"), r#"{"port":8099,"libraries":[]}"#).unwrap();
        assert_eq!(port(&d), 8099);
        // Settings that are there are never replaced
        first_port(&d).unwrap();
        assert_eq!(port(&d), 8099);
        let r = Running {
            process: 7,
            port: 8099,
            key: "k".into(),
        };
        r.write(&d);
        let s = Running::read(&d).unwrap();
        assert_eq!(
            (s.process, s.address().as_str()),
            (7, "http://localhost:8099/Crabaret/Start/k")
        );
        fs::remove_dir_all(d).unwrap();
    }
}
