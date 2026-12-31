//! Settings, written by whatever runs this module (the phone app, or you by hand). See
//! docs/modules.md.
use crate::{platform, util::md5_hex};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
};

/// How an encrypted value begins in the settings file
const SEALED: &str = "sealed:";
/// 32 bytes from the program that runs this one. The phone app keeps them behind a key that never
/// leaves the phone's Keystore.
fn secret() -> Option<[u8; 32]> {
    unhex(&std::env::var("MODULE_SECRET").ok()?)?
        .try_into()
        .ok()
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.is_ascii() || !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}
fn lock(secret: &[u8; 32]) -> LessSafeKey {
    LessSafeKey::new(UnboundKey::new(&AES_256_GCM, secret).expect("32 bytes"))
}
fn seal(secret: &[u8; 32], text: &str) -> Option<String> {
    let mut n = [0u8; 12];
    getrandom::getrandom(&mut n).ok()?;
    let mut b = text.as_bytes().to_vec();
    lock(secret)
        .seal_in_place_append_tag(Nonce::assume_unique_for_key(n), Aad::from(SEALED), &mut b)
        .ok()?;
    Some(
        SEALED
            .chars()
            .chain(
                n.iter()
                    .chain(&b)
                    .flat_map(|x| format!("{x:02x}").chars().collect::<Vec<_>>()),
            )
            .collect(),
    )
}
fn unseal(secret: &[u8; 32], sealed: &str) -> Option<String> {
    let b = unhex(sealed.strip_prefix(SEALED)?)?;
    let (n, text) = b.split_at_checked(12)?;
    let mut text = text.to_vec();
    let t = lock(secret)
        .open_in_place(
            Nonce::try_assume_unique_for_key(n).ok()?,
            Aad::from(SEALED),
            &mut text,
        )
        .ok()?;
    String::from_utf8(t.to_vec()).ok()
}

/// The kinds of library, by Jellyfin's names
pub const KINDS: [&str; 5] = ["movies", "tvshows", "homevideos", "musicvideos", "mixed"];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(try_from = "Written", into = "Written")]
pub struct LibraryConfig {
    /// What users' limits and apps know the library by. Stays when folders come and go.
    pub id: String,
    pub name: String,
    /// One of `KINDS`; a file written by hand may say something else
    pub kind: String,
    /// The folders, never none. What is added later goes to the end.
    pub paths: Vec<PathBuf>,
}
impl LibraryConfig {
    /// The first folder: the one that older versions of the server and older apps know
    pub fn path(&self) -> &Path {
        &self.paths[0]
    }
}
/// A library as it stands in the settings file. `path` is the first folder, so that an older version
/// can still read the file. `paths` has all folders, and is left out when there is only one.
#[derive(Serialize, Deserialize)]
struct Written {
    #[serde(default)]
    id: String,
    name: String,
    kind: String,
    #[serde(default)]
    path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    paths: Vec<PathBuf>,
}
impl TryFrom<Written> for LibraryConfig {
    type Error = String;
    fn try_from(w: Written) -> Result<Self, String> {
        let mut paths = w.paths;
        if paths.is_empty() {
            paths.extend(w.path)
        }
        if paths.is_empty() {
            return Err(format!("the library {} has no folder", w.name));
        }
        Ok(Self {
            id: w.id,
            name: w.name,
            kind: w.kind,
            paths,
        })
    }
}
impl From<LibraryConfig> for Written {
    fn from(l: LibraryConfig) -> Self {
        Self {
            id: l.id,
            name: l.name,
            kind: l.kind,
            path: l.paths.first().cloned(),
            paths: if l.paths.len() > 1 { l.paths } else { vec![] },
        }
    }
}
/// The id a new library gets: from its kind and first folder, as ids were always made, so that an
/// old settings file gives the ids it gave before. If another library has that one already (it
/// began with this folder and has others now), a number is added.
pub fn new_id(kind: &str, first: &Path, taken: &HashSet<String>) -> String {
    let plain = format!("View:{kind}:{}", first.display());
    let mut id = md5_hex(&plain);
    let mut n = 1;
    while taken.contains(&id) {
        n += 1;
        id = md5_hex(&format!("{plain}:{n}"));
    }
    id
}
/// Gives an id to each library that has none, as in a file from before libraries kept one. An id
/// that an earlier library has already counts as none: in a file written by hand an entry may have
/// been copied, and whoever may see one of the two would see both.
pub fn give_ids(libraries: &mut [LibraryConfig]) {
    let good =
        |id: &str| id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let mut taken = HashSet::new();
    let mut without = vec![];
    for (n, l) in libraries.iter().enumerate() {
        if !good(&l.id) || !taken.insert(l.id.clone()) {
            without.push(n)
        }
    }
    // Only now, so that a new id is none that a later library has
    for n in without {
        let l = &mut libraries[n];
        l.id = new_id(&l.kind, l.path(), &taken);
        taken.insert(l.id.clone());
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub server_name: String,
    pub port: u16,
    /// The one address of this computer to listen on. Empty = every address it has. See
    /// docs/modules.md, "Network".
    pub address: String,
    /// Reverse proxies whose word about the visitor's address (X-Forwarded-For) counts: addresses,
    /// or networks such as 172.18.0.0/16
    pub trusted_proxies: Vec<String>,
    /// Websites that may use this server from a browser: "https://films.example.org", or "*" for
    /// all, as Jellyfin does
    pub allowed_origins: Vec<String>,
    pub libraries: Vec<LibraryConfig>,
    /// Video and audio files need a signed-in user. Turn off only for players that cannot send a
    /// token.
    pub media_sign_in: bool,
    /// Answer apps that look for servers on the home network.
    pub discovery: bool,
    /// The owner's own key for The Movie Database. Empty = nothing is looked up online.
    pub tmdb_key: String,
    /// The same key as it is in the file, when it could not be decrypted. It is kept, for when that
    /// works again.
    #[serde(skip)]
    pub locked: Option<String>,
    /// Make smaller versions of films that many players or slow connections cannot manage, and the
    /// most space they may take
    pub prepare: bool,
    pub prepare_gb: u64,
    /// Convert a film while it is watched, when the player cannot play it as it is
    pub convert_live: bool,
    /// Where the FFmpeg to convert with is, for an owner who does not want the one that would be
    /// found by itself. Set by hand in this file only: the settings pages do not take it, or a
    /// stolen administrator sign-in could run any program.
    pub ffmpeg_path: String,
    /// The most the cache of converted pieces may take. 0 turns it off.
    pub cache_gb: u64,
    /// The most converted films may take of it, when they have a limit of their own. Never more
    /// than `cache_gb`.
    pub cache_transcode_gb: Option<u64>,
    /// What nobody used for this many days goes from the cache
    pub cache_days: u64,
    /// Free space the cache leaves on the storage
    pub cache_spare_gb: u64,
    /// The first administrator may be created from the web app or another device. Turns itself off
    /// once there is one.
    pub set_up_from_other_devices: bool,
    /// People may make an account of their own, never as administrators
    pub open_sign_up: bool,
    /// They wait until an administrator lets them in
    pub sign_up_approval: bool,
    /// What people see who need not wait: every folder, or those with these ids. Nothing until an
    /// administrator has chosen.
    pub sign_up_all_folders: bool,
    pub sign_up_folders: Vec<String>,
    /// Look once a day whether there is a newer version. Asks GitHub, see update.rs.
    pub check_updates: bool,
    /// What only the program that runs this one knows about
    #[serde(flatten)]
    pub other: serde_json::Map<String, serde_json::Value>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            server_name: crate::brand::NAME.into(),
            port: PORT,
            address: String::new(),
            trusted_proxies: vec![],
            allowed_origins: vec!["*".into()],
            libraries: vec![],
            media_sign_in: true,
            discovery: true,
            tmdb_key: String::new(),
            locked: None,
            prepare: false,
            prepare_gb: 10,
            convert_live: true,
            ffmpeg_path: String::new(),
            cache_gb: 5,
            cache_transcode_gb: None,
            cache_days: 30,
            cache_spare_gb: 2,
            set_up_from_other_devices: false,
            open_sign_up: false,
            sign_up_approval: true,
            sign_up_all_folders: false,
            sign_up_folders: vec![],
            check_updates: true,
            other: Default::default(),
        }
    }
}
/// A port of our own, so that Crabaret and Jellyfin can run side by side
pub const PORT: u16 = 16192;
/// What servers used up to 0.4.1. They keep it, or every address people have saved would stop
/// working.
const OLD_PORT: u16 = 8096;
/// Writes the port down if the settings do not say it yet. `used`: this server has run before.
pub fn settle_port(p: &Path, used: bool) -> u16 {
    let file = std::fs::read(p);
    if file
        .as_ref()
        .is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
    {
        return PORT;
    }
    let port = if used || file.is_ok() { OLD_PORT } else { PORT };
    let mut o = match file.map(|b| serde_json::from_slice(&b)) {
        Ok(Ok(serde_json::Value::Object(o))) => o,
        // Loading it will say what is wrong
        Ok(_) => return port,
        Err(_) => Default::default(),
    };
    if let Some(n) = o.get("port") {
        return n.as_u64().and_then(|n| n.try_into().ok()).unwrap_or(port);
    }
    o.insert("port".into(), port.into());
    let t = p.with_extension("json.part");
    std::fs::remove_file(&t).ok();
    let write = || {
        let mut f = platform::create_private(&t)?;
        std::io::Write::write_all(&mut f, &serde_json::to_vec(&o)?)?;
        f.sync_all()?;
        drop(f);
        platform::replace(&t, p)
    };
    if let Err(e) = write() {
        crate::util::log(format!("The port cannot be written down: {e}"))
    }
    port
}
impl Config {
    /// All or nothing: a power cut leaves the old file or the new one
    pub fn save(&self, p: &Path) -> Result<(), String> {
        self.save_with(p, secret().as_ref())
    }
    fn save_with(&self, p: &Path, secret: Option<&[u8; 32]>) -> Result<(), String> {
        let t = p.with_extension("json.part");
        let mut c = self.clone();
        if let Some(l) = c.locked.take() {
            c.tmdb_key = l
        } else if let Some(s) = secret.filter(|_| !c.tmdb_key.is_empty()) {
            c.tmdb_key = seal(s, &c.tmdb_key).ok_or("The key cannot be encrypted.")?
        }
        std::fs::remove_file(&t).ok();
        let write = || {
            let mut f = platform::create_private(&t)?;
            std::io::Write::write_all(&mut f, &serde_json::to_vec(&c)?)?;
            f.sync_all()?;
            drop(f);
            platform::replace(&t, p)
        };
        write().map_err(|e: std::io::Error| format!("The settings cannot be saved: {e}"))
    }
    /// Files from before: closed to the computer's other users, and the key in them encrypted
    pub fn protect(&self, p: &Path) {
        self.protect_with(p, secret().as_ref())
    }
    fn protect_with(&self, p: &Path, secret: Option<&[u8; 32]>) {
        platform::make_private(p);
        let plain = std::fs::read(p)
            .ok()
            .and_then(|b| serde_json::from_slice::<Self>(&b).ok())
            .is_some_and(|c| !c.tmdb_key.is_empty() && !c.tmdb_key.starts_with(SEALED));
        if plain && secret.is_some() {
            if let Err(e) = self.save_with(p, secret) {
                crate::util::log(e)
            }
        }
    }
    /// The one address to listen on, if there is one
    pub fn only(&self) -> Result<Option<IpAddr>, String> {
        let a = self.address.trim();
        if a.is_empty() || a == "::" {
            Ok(None)
        } else {
            a.parse().map(Some).map_err(|_| {
                format!("the address in the settings is not one like 192.168.1.10: {a}")
            })
        }
    }
    pub fn load(p: &Path) -> Result<Self, String> {
        Self::load_with(p, secret().as_ref())
    }
    fn load_with(p: &Path, secret: Option<&[u8; 32]>) -> Result<Self, String> {
        match std::fs::read(p) {
            Ok(b) => {
                let mut c: Self = serde_json::from_slice(&b)
                    .map_err(|e| format!("{} is not valid: {e}", p.display()))?;
                for p in c.libraries.iter_mut().flat_map(|l| &mut l.paths) {
                    *p = platform::plain(std::mem::take(p))
                }
                give_ids(&mut c.libraries);
                if c.tmdb_key.starts_with(SEALED) {
                    match secret.and_then(|s| unseal(s, &c.tmdb_key)) {
                        Some(k) => c.tmdb_key = k,
                        None => c.locked = Some(std::mem::take(&mut c.tmdb_key)),
                    }
                }
                Ok(c)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("cannot read {}: {e}", p.display())),
        }
    }
}
/// Whether an address is `one`, or lies in it when that is a network such as 172.18.0.0/16
fn within(a: IpAddr, one: &str) -> bool {
    let bits = |a: IpAddr| match a.to_canonical() {
        IpAddr::V4(a) => (32, (u32::from(a) as u128) << 96),
        IpAddr::V6(a) => (128, u128::from(a)),
    };
    let (net, size) = one
        .trim()
        .split_once('/')
        .map_or((one.trim(), None), |(n, s)| (n, Some(s)));
    let Ok(net) = net.parse::<IpAddr>() else {
        return false;
    };
    let ((full, a), (same, net)) = (bits(a), bits(net));
    let Some(size) = size
        .map_or(Some(full), |s| s.parse::<u32>().ok())
        .filter(|s| *s <= full && full == same)
    else {
        return false;
    };
    size == 0 || (a ^ net) >> (128 - size) == 0
}
impl crate::App {
    pub fn trusts(&self, a: IpAddr) -> bool {
        self.config().trusted_proxies.iter().any(|p| within(a, p))
    }
    /// Who is really asking. Only proxies the owner has named are believed, and of what they pass
    /// on, only what the first of them has seen itself.
    pub fn visitor(&self, peer: SocketAddr, h: &axum::http::HeaderMap) -> SocketAddr {
        let trusted = self.config().trusted_proxies.clone();
        if trusted.is_empty() {
            return peer;
        }
        behind(
            &trusted,
            peer,
            &h.get_all("x-forwarded-for")
                .iter()
                .filter_map(|v| v.to_str().ok())
                .collect::<Vec<_>>()
                .join(","),
        )
    }
    /// What to tell a browser that asks from the page of another website
    pub fn origin(&self, o: Option<&axum::http::HeaderValue>) -> Option<axum::http::HeaderValue> {
        let c = self.config();
        if c.allowed_origins.iter().any(|a| a == "*") {
            return Some(axum::http::HeaderValue::from_static("*"));
        }
        let o = o?;
        c.allowed_origins
            .iter()
            .any(|a| {
                a.trim_end_matches('/')
                    .eq_ignore_ascii_case(o.to_str().unwrap_or("?"))
            })
            .then(|| o.clone())
    }
}
fn behind(trusted: &[String], peer: SocketAddr, said: &str) -> SocketAddr {
    let known = |a: IpAddr| trusted.iter().any(|p| within(a, p));
    let mut at = peer;
    // From the last one back: each trusted proxy has added the address it was asked from
    for a in said.rsplit(',') {
        if !known(at.ip()) {
            break;
        }
        let a = a.trim();
        let Some(a) = a
            .parse::<IpAddr>()
            .ok()
            .or_else(|| Some(a.parse::<SocketAddr>().ok()?.ip()))
        else {
            break;
        };
        at = SocketAddr::new(a, 0);
    }
    at
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_address_or_all() {
        let of = |a: &str| {
            Config {
                address: a.into(),
                ..Default::default()
            }
            .only()
        };
        assert_eq!(
            (
                of(""),
                of(" :: "),
                of("::1"),
                of("192.168.1.10").unwrap().map(|a| a.is_ipv4()),
                of("here").is_err()
            ),
            (
                Ok(None),
                Ok(None),
                Ok(Some(std::net::Ipv6Addr::LOCALHOST.into())),
                Some(true),
                true
            )
        );
    }
    #[test]
    fn only_named_proxies_are_believed() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(
            within(ip("172.18.3.4"), "172.18.0.0/16")
                && within(ip("::ffff:10.0.0.1"), "10.0.0.1")
                && within(ip("fd00::5"), "fd00::/8")
                && within(ip("1.2.3.4"), "0.0.0.0/0")
        );
        for bad in [
            "172.19.0.0/16",
            "172.18.0.0/33",
            "fd00::/8",
            "",
            "x",
            "172.18.3.5",
        ] {
            assert!(!within(ip("172.18.3.4"), bad), "{bad}")
        }
        let t = ["10.0.0.1".to_string(), "10.0.0.2".into()];
        let of = |peer: &str, said: &str| {
            behind(&t, SocketAddr::new(ip(peer), 9), said)
                .ip()
                .to_string()
        };
        assert_eq!(of("9.9.9.9", "1.1.1.1"), "9.9.9.9");
        assert_eq!(of("10.0.0.1", "6.6.6.6, 1.1.1.1"), "1.1.1.1");
        assert_eq!(of("10.0.0.1", "6.6.6.6, 1.1.1.1, 10.0.0.2"), "1.1.1.1");
        assert_eq!(
            (of("10.0.0.1", ""), of("10.0.0.1", "nonsense")),
            ("10.0.0.1".into(), "10.0.0.1".into())
        );
    }
    #[test]
    fn an_old_file_keeps_its_ids() {
        let d = std::env::temp_dir().join(format!("ids-{}", crate::util::random_hex(4)));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("config.json");
        let text = r#"{"libraries":[{"name":"Films","kind":"movies","path":"/films"},
            {"name":"Series","kind":"tvshows","path":"/tv"}]}"#;
        std::fs::write(&p, text).unwrap();
        // A path as this system writes it (Windows turns the strokes), and as the file holds it
        let plain = |p: &str| platform::plain(p.into());
        let json = |p: &str| serde_json::to_string(&plain(p)).unwrap();
        let (films, more) = (json("/films"), json("/more"));
        // As versions up to 0.4.2 made them
        let old = |kind: &str, p: &str| md5_hex(&format!("View:{kind}:{}", plain(p).display()));
        let before = [old("movies", "/films"), old("tvshows", "/tv")];
        let mut c = Config::load_with(&p, None).unwrap();
        assert_eq!(
            [&c.libraries[0].id, &c.libraries[1].id],
            [&before[0], &before[1]]
        );
        // Written down with the next save. One folder: the file says `path` alone, as before.
        c.save_with(&p, None).unwrap();
        let written = std::fs::read_to_string(&p).unwrap();
        assert!(written.contains(&before[0]) && written.contains(&format!(r#""path":{films}"#)));
        assert!(!written.contains("paths"));
        // With two folders the first is still in `path`, and neither changes the id
        c.libraries[0].paths.push(plain("/more"));
        c.save_with(&p, None).unwrap();
        let written = std::fs::read_to_string(&p).unwrap();
        assert!(
            written.contains(&format!(r#""path":{films},"paths":[{films},{more}]"#)),
            "{written}"
        );
        let mut again = Config::load_with(&p, None).unwrap();
        assert_eq!(again.libraries, c.libraries);
        // The first folder goes: the library stays the same one
        again.libraries[0].paths.remove(0);
        again.save_with(&p, None).unwrap();
        let c = Config::load_with(&p, None).unwrap();
        assert_eq!(
            (&c.libraries[0].id, c.libraries[0].path()),
            (&before[0], Path::new("/more"))
        );
        std::fs::remove_dir_all(d).ok();
    }
    #[test]
    fn no_two_libraries_get_one_id() {
        let first = md5_hex("View:movies:/films");
        let mut l = [
            LibraryConfig {
                id: first.clone(),
                name: "Moved on".into(),
                kind: "movies".into(),
                paths: vec!["/more".into()],
            },
            LibraryConfig {
                id: String::new(),
                name: "New".into(),
                kind: "movies".into(),
                paths: vec!["/films".into()],
            },
        ];
        give_ids(&mut l);
        assert_eq!(l[0].id, first);
        assert!(l[1].id != first && l[1].id.len() == 32);
        // An entry copied by hand, with its id: the first keeps it
        l[1].id = first.clone();
        give_ids(&mut l);
        assert_eq!(l[0].id, first);
        assert!(l[1].id != first && l[1].id.len() == 32);
    }
    #[test]
    fn only_new_servers_get_the_new_port() {
        let d = std::env::temp_dir().join(format!("port-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("config.json");
        let said = || Config::load_with(&p, None).unwrap();
        assert_eq!((settle_port(&p, false), said().port), (PORT, PORT));
        // It has run since then, and its port stays
        assert_eq!((settle_port(&p, true), said().port), (PORT, PORT));
        std::fs::remove_file(&p).unwrap();
        assert_eq!((settle_port(&p, true), said().port), (OLD_PORT, OLD_PORT));
        std::fs::write(&p, r#"{"serverName":"Attic","hubThing":1}"#).unwrap();
        assert_eq!(
            (
                settle_port(&p, false),
                said().port,
                said().server_name.as_str()
            ),
            (OLD_PORT, OLD_PORT, "Attic")
        );
        assert!(std::fs::read_to_string(&p).unwrap().contains("hubThing"));
        std::fs::write(&p, r#"{"port":8123}"#).unwrap();
        assert_eq!((settle_port(&p, true), said().port), (8123, 8123));
        std::fs::remove_dir_all(d).ok();
    }
    #[test]
    fn the_key_is_encrypted_and_never_lost() {
        let d = std::env::temp_dir().join(format!("config-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("config.json");
        let (a, b) = ([1u8; 32], [2u8; 32]);
        let text = || std::fs::read_to_string(&p).unwrap();
        // A file from before, open to all and with a plain key
        std::fs::write(&p, r#"{"tmdbKey":"my-key","port":8099,"hubThing":1}"#).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        Config::load_with(&p, Some(&a))
            .unwrap()
            .protect_with(&p, Some(&a));
        assert!(
            !text().contains("my-key") && text().contains("sealed:") && text().contains("hubThing")
        );
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&p).unwrap().permissions())
                & 0o777,
            0o600
        );
        assert_eq!(Config::load_with(&p, Some(&a)).unwrap().tmdb_key, "my-key");
        // Without the right secret it stays as it is, also when something else is saved
        for wrong in [Some(&b), None] {
            let mut c = Config::load_with(&p, wrong).unwrap();
            assert!(c.tmdb_key.is_empty() && c.locked.is_some());
            c.port = 8100;
            c.save_with(&p, wrong).unwrap();
        }
        let c = Config::load_with(&p, Some(&a)).unwrap();
        assert_eq!((c.tmdb_key.as_str(), c.port), ("my-key", 8100));
        std::fs::remove_dir_all(d).ok();
    }
}
