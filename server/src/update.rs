//! Looks once a day whether there is a newer version, if that is on. It asks for one file of the
//! project on GitHub and sends nothing about this server. Nothing is ever installed from here:
//! people get told, and the phone app installs when somebody presses the button.
use crate::{platform, util::*, App};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use ureq::{http::Response, Body};

/// The one address. For tests, UPDATE_FILE names another.
const FILE: &str = "https://github.com/bee-zed/crabaret/releases/latest/download/latest.json";
/// Every address in that file has to begin like this
const OURS: &str = "https://github.com/bee-zed/crabaret/releases/";
const MOST_BYTES: u64 = 100_000;
const DAY: u64 = 86_400;

/// What was found last, kept in update.json so that a new start does not ask again
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Known {
    pub at: i64,
    pub next: i64,
    pub version: String,
    pub notes: String,
    pub files: Map<String, Value>,
}
#[derive(Default)]
pub struct Updates {
    known: Mutex<Known>,
    one: Mutex<()>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    Nothing,
    Offline,
    Refused,
    Strange,
}
impl Problem {
    pub fn text(self) -> &'static str {
        match self {
            Problem::Nothing => "No update information was found.",
            Problem::Offline => {
                "GitHub could not be reached. Check the server's internet connection."
            }
            Problem::Refused => "GitHub did not give the update information. Try again later.",
            Problem::Strange => "The update information is not valid, so it was ignored.",
        }
    }
}
/// The Play Store updates its apps itself, so the phone app from there turns this off
fn supported() -> bool {
    std::env::var("UPDATE_CHECK").map_or(true, |v| v != "off")
}
fn seconds() -> i64 {
    now() / TICKS
}
fn random(below: u64) -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::getrandom(&mut b);
    u64::from_le_bytes(b) % below
}

/// "1.10.0" as numbers. Anything else is no version.
pub fn numbers(v: &str) -> Option<[u32; 3]> {
    let mut p = v.split('.').map(|x| {
        x.parse::<u32>()
            .ok()
            .filter(|_| x.bytes().all(|b| b.is_ascii_digit()))
    });
    let n = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(n)
}
fn newer(there: &str, here: &str) -> bool {
    numbers(there)
        .zip(numbers(here))
        .is_some_and(|(a, b)| a > b)
}
/// An address of this project's releases, and nothing that a browser would read differently
fn ours(url: &str) -> bool {
    url.strip_prefix(OURS).is_some_and(|r| {
        !r.is_empty()
            && url.len() < 300
            && !r.contains("..")
            && r.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-+/".contains(&b))
    })
}
/// All or nothing: one wrong entry and the whole file is ignored
fn read(b: &[u8]) -> Option<Known> {
    let v: Value = serde_json::from_slice(b).ok()?;
    let (version, notes) = (v["version"].as_str()?, v["notes"].as_str()?);
    numbers(version)?;
    if !ours(notes) {
        return None;
    }
    let files = v["files"].as_object()?;
    let fits = |k: &str, f: &Value| {
        let name = f["name"].as_str().is_some_and(|n| {
            !n.is_empty()
                && n.len() < 200
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
        });
        name && f["url"].as_str().is_some_and(ours)
            && f["size"].as_u64().is_some_and(|n| n > 0 && n < 1 << 31)
            && f["sha256"]
                .as_str()
                .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
            && (!k.contains("android") || f["versionCode"].as_u64().is_some())
    };
    if !files.iter().all(|(k, f)| fits(k, f)) {
        return None;
    }
    Some(Known {
        version: version.into(),
        notes: notes.into(),
        files: files.clone(),
        ..Default::default()
    })
}
/// GitHub sends downloads on to its own download hosts, and nowhere else
fn may_ask(url: &str, test: bool) -> bool {
    let host = |s: &str| {
        url.strip_prefix(s)
            .and_then(|r| r.split(['/', '?', '#']).next())
            .unwrap_or("")
            .to_string()
    };
    let h = host("https://");
    h == "github.com"
        || h.ends_with(".githubusercontent.com") && !h.contains(['@', ':', '\\'])
        || test && host("http://").starts_with("127.0.0.1:")
}
/// The way to ask GitHub, or a test's own computer. It follows nothing by itself: see `follow`.
pub fn agent() -> ureq::Agent {
    #[allow(deprecated)] // see details.rs
    let _ = rustls::crypto::ring::default_provider().install_default();
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .max_redirects_will_error(false)
        .max_idle_connections(0)
        .user_agent("media-server")
        .build()
        .new_agent()
}
/// Asks for an address, and where that sends on to, five times at most. Every address has to be one
/// that may be asked: see `may_ask`; `test` also allows this computer itself. `get` sends the one
/// request.
pub fn follow(
    mut url: String,
    test: bool,
    mut get: impl FnMut(&str) -> Result<Response<Body>, Problem>,
) -> Result<Response<Body>, Problem> {
    for _ in 0..5 {
        if !may_ask(&url, test) {
            return Err(Problem::Strange);
        }
        let r = get(&url)?;
        match r.status().as_u16() {
            200 => return Ok(r),
            301 | 302 | 303 | 307 | 308 => {
                url = r
                    .headers()
                    .get("location")
                    .and_then(|l| l.to_str().ok())
                    .ok_or(Problem::Strange)?
                    .into()
            }
            404 => return Err(Problem::Nothing),
            _ => return Err(Problem::Refused),
        }
    }
    Err(Problem::Strange)
}
fn ask() -> Result<Known, Problem> {
    let other = std::env::var("UPDATE_FILE").ok();
    let url = other.clone().unwrap_or_else(|| FILE.into());
    let until = Instant::now() + Duration::from_secs(20);
    let http = agent();
    let mut r = follow(url, other.is_some(), |url| {
        let left = until
            .checked_duration_since(Instant::now())
            .ok_or(Problem::Offline)?;
        http.get(url)
            .config()
            .timeout_global(Some(left))
            .build()
            .call()
            .map_err(|_| Problem::Offline)
    })?;
    let mut b = vec![];
    r.body_mut()
        .as_reader()
        .take(MOST_BYTES + 1)
        .read_to_end(&mut b)
        .map_err(|_| Problem::Offline)?;
    if b.len() as u64 > MOST_BYTES {
        Err(Problem::Strange)
    } else {
        read(&b).ok_or(Problem::Strange)
    }
}
fn place(app: &App) -> PathBuf {
    app.dir.join("update.json")
}
fn load(p: &Path) -> Known {
    std::fs::read(p)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}
fn save(p: &Path, k: &Known) {
    let t = p.with_extension("json.part");
    let _ = serde_json::to_vec(k)
        .map_err(std::io::Error::from)
        .and_then(|b| std::fs::write(&t, b))
        .and_then(|_| platform::replace(&t, p));
}
/// Asks now. What was found before stays when this fails.
pub fn check(app: &App) -> Result<(), Problem> {
    let _one = app.updates.one.lock().unwrap_or_else(|e| e.into_inner());
    let r = ask();
    let mut k = app.updates.known.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(new) = &r {
        *k = Known {
            at: seconds(),
            ..new.clone()
        }
    }
    k.next = seconds() + (DAY + random(2 * 3600)) as i64;
    save(&place(app), &k);
    r.map(|_| ())
}
fn processor() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("android", "aarch64") => Some("server-android-arm64"),
        ("android", "arm") => Some("server-android-arm32"),
        _ => None,
    }
}
/// For administrators
pub fn show(app: &App, problem: Option<Problem>) -> Value {
    let (here, k) = (
        env!("CARGO_PKG_VERSION"),
        app.updates
            .known
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone(),
    );
    let is = newer(&k.version, here);
    json!({
        "Supported": supported(),
        "On": app.config().check_updates,
        "Version": here,
        "Platform": crate::brand::platform(),
        "CheckedAt": (k.at > 0).then(|| k.at * 1000),
        "IsNewer": is,
        "Newest": is.then_some(&k.version),
        "Notes": is.then_some(&k.notes),
        "File": processor().filter(|_| is).and_then(|p| k.files.get(p)),
        "Problem": problem.map(Problem::text),
    })
}
pub fn check_by_hand(app: &App) -> Result<Value, String> {
    if !supported() {
        return Err("Updates of this app come from the store.".into());
    }
    Ok(show(app, check(app).err()))
}
/// Nobody is told when an automatic check fails
pub async fn run(app: Arc<App>) {
    if !supported() {
        return;
    }
    *app.updates.known.lock().unwrap() = load(&place(&app));
    // For tests
    let wait = std::env::var("UPDATE_WAIT")
        .ok()
        .and_then(|s| s.parse().ok());
    tokio::time::sleep(Duration::from_secs(wait.unwrap_or(300 + random(600)))).await;
    loop {
        let next = app.updates.known.lock().unwrap().next;
        // Not when the last check was a moment ago, and also when the clock was set back
        let due = !(seconds()..=seconds() + 2 * DAY as i64).contains(&next);
        if due && app.config().check_updates {
            let a = app.clone();
            let _ = tokio::task::spawn_blocking(move || check(&a)).await;
        }
        tokio::time::sleep(Duration::from_secs(wait.unwrap_or(600))).await;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn file(change: impl Fn(&mut Value)) -> Option<Known> {
        let mut v = json!({
            "version": "0.4.0",
            "notes": format!("{OURS}tag/v0.4.0"),
            "files": {
                "server-android-arm64": {
                    "name": "crabaret-server-0.4.0-arm64.apk",
                    "url": format!("{OURS}download/v0.4.0/crabaret-server-0.4.0-arm64.apk"),
                    "size": 1000,
                    "sha256": "a".repeat(64),
                    "versionCode": 4,
                },
                "server-linux-deb-x86_64": {
                    "name": "c.deb",
                    "url": format!("{OURS}download/v0.4.0/c.deb"),
                    "size": 1000,
                    "sha256": "b".repeat(64),
                },
            },
        });
        change(&mut v);
        read(v.to_string().as_bytes())
    }
    #[test]
    fn versions_are_numbers() {
        for (a, b, yes) in [
            ("0.10.0", "0.9.9", true),
            ("0.3.0", "0.3.0", false),
            ("0.2.9", "0.3.0", false),
            ("1.0.0", "0.99.99", true),
            ("0.3.1", "0.3.0", true),
            ("", "0.3.0", false),
            ("9", "0.3.0", false),
            ("9.0.0-beta", "0.3.0", false),
            ("+9.0.0", "0.3.0", false),
            ("9.0.0.0", "0.3.0", false),
        ] {
            assert_eq!(newer(a, b), yes, "{a} {b}")
        }
        assert!(numbers(env!("CARGO_PKG_VERSION")).is_some());
    }
    #[test]
    fn only_this_projects_releases_count() {
        assert_eq!(file(|_| ()).unwrap().version, "0.4.0");
        let evil = [
            "http://github.com/bee-zed/crabaret/releases/a",
            "https://github.com/other/crabaret/releases/a",
            "https://github.com/bee-zed/crabaret/releases/../../../evil/a",
            "https://github.com/bee-zed/crabaret/releases/%2e%2e/a",
            "https://github.com/bee-zed/crabaret/releases/",
            "https://github.com.evil.org/bee-zed/crabaret/releases/a",
            "https://github.com/bee-zed/crabaret/releases/a?b",
            "https://github.com/bee-zed/crabaret/releases/a\\b",
            "",
        ];
        for u in evil {
            assert!(file(|v| v["notes"] = u.into()).is_none(), "{u}");
            assert!(
                file(|v| v["files"]["server-linux-deb-x86_64"]["url"] = u.into()).is_none(),
                "{u}"
            );
        }
        let wrong: [(&str, Value); 8] = [
            ("name", "../a.apk".into()),
            ("name", json!(1)),
            ("size", 0.into()),
            ("size", json!("9")),
            ("size", json!(1u64 << 40)),
            ("sha256", "a".into()),
            ("sha256", "g".repeat(64).into()),
            ("versionCode", Value::Null),
        ];
        for (k, x) in wrong {
            assert!(
                file(|v| v["files"]["server-android-arm64"][k] = x.clone()).is_none(),
                "{k}"
            )
        }
        for k in ["version", "notes", "files"] {
            assert!(file(|v| v[k] = Value::Null).is_none())
        }
        for b in ["", "[]", "<html>", "{\"version\":"] {
            assert!(read(b.as_bytes()).is_none())
        }
    }
    #[test]
    fn only_github_is_asked() {
        for u in [
            FILE,
            "https://release-assets.githubusercontent.com/x?y=1",
            "https://objects.githubusercontent.com/x",
        ] {
            assert!(may_ask(u, false), "{u}")
        }
        for u in [
            "http://github.com/x",
            "https://evil.org/github.com",
            "https://github.com.evil.org/",
            "https://evilgithubusercontent.com/",
            "https://github.com@evil.org/",
            "https://a@evil.org#.githubusercontent.com",
            "https://evil.org:1@x.githubusercontent.com/",
            "http://127.0.0.1:9/",
            "file:///etc/passwd",
        ] {
            assert!(!may_ask(u, false), "{u}")
        }
        assert!(
            may_ask("http://127.0.0.1:9/x", true) && !may_ask("http://127.0.0.1.evil.org/", true)
        );
    }
}
