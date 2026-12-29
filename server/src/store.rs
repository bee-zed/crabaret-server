//! What must survive a restart: people, sign-ins, progress, preferences, and what the last scan
//! learned about each file.
use crate::{
    http::auth_part,
    probe::Probe,
    tracks::{Choice, SOUND, WORDS},
    util::*,
};
use argon2::{
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, RwLock,
    },
};

#[derive(Clone, Debug)]
pub struct User {
    pub id: String,
    /// Who somebody is: used to sign in, one of a kind, upper and lower case are the same
    pub username: String,
    /// What others see. Not one of a kind, and never good for signing in.
    pub name: String,
    pub email: String,
    pub hash: String,
    pub admin: bool,
    pub config: Value,
    pub last_login: i64,
    /// The ids of the only folders this person may see. None: every folder.
    pub folders: Option<Vec<String>>,
    /// Since when the account waits for an administrator to let it in; 0 when it does not
    pub waiting: i64,
}
impl User {
    /// None: no limits. Administrators have none, whatever is stored.
    pub fn limits(&self) -> Option<&[String]> {
        if self.admin {
            None
        } else {
            self.folders.as_deref()
        }
    }
}
/// The device id of the phone app's own sign-in
pub const OWN_APP: &str = "crabaret-app";

#[derive(Clone, Debug)]
pub struct Session {
    pub token: String,
    pub user: String,
    pub device: String,
    pub device_id: String,
    pub client: String,
    pub version: String,
    pub created: i64,
    pub seen: i64,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserData {
    pub position: i64,
    pub played: bool,
    pub count: i64,
    pub favorite: bool,
    pub last_played: i64,
    /// Chosen by the person. Until 0.3.1 "audio" and "subtitle" held whatever played last: that was
    /// no choice, so it is not read.
    pub sound: Option<Choice>,
    pub words: Option<Choice>,
}
pub struct Activity {
    pub id: i64,
    pub at: i64,
    pub kind: String,
    pub name: String,
    pub detail: String,
    pub user: String,
    pub severity: String,
}

pub struct Store {
    /// one new user at a time
    adding: Mutex<()>,
    db: Mutex<Connection>,
    pub server_id: String,
    /// signs the addresses of pictures
    pub picture_key: String,
    /// goes up when anybody's rights change, or a sign-in ends
    pub rights: AtomicU64,
    /// tells live connections about the same
    pub ended: tokio::sync::watch::Sender<()>,
    /// goes up when somebody chooses a title by hand
    pub choices: AtomicU64,
    pub pictures: std::path::PathBuf,
    /// the pictures people give themselves (`portraits.rs`)
    pub portraits: std::path::PathBuf,
    /// one change of such a picture at a time
    pub portrait_change: Mutex<()>,
    pub reading: crate::guard::Reading,
    users: RwLock<HashMap<String, User>>,
    sessions: RwLock<HashMap<String, Session>>,
    /// user id -> item id -> data
    data: RwLock<HashMap<String, HashMap<String, UserData>>>,
    /// picture tag -> its blurred placeholder, empty if none can be made of it
    blurs: RwLock<HashMap<String, String>>,
}
/// Goes up when placeholders are made in another way, so that all are made again
const BLUR: &str = "1:";
/// Devices one person can be signed in on, and what apps can keep for them: single settings, how
/// many, and all together
const DEVICES: usize = 100;
pub const PREF: usize = 128 << 10;
const PREFS: usize = 2000;
const PREFS_BYTES: usize = 4 << 20;
/// Every way to set a password goes through here. Shorter ones from before still work.
pub fn good_password(p: &str) -> Res<()> {
    if p.chars().count() < 4 {
        return Err("Use a password of at least 4 characters.".into());
    }
    if p.len() > 1000 {
        return Err("This password is too long.".into());
    }
    Ok(())
}
type Res<T> = Result<T, String>;
fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

fn written(folders: &Option<Vec<String>>) -> Option<String> {
    folders.as_ref().map(|f| serde_json::json!(f).to_string())
}
fn refused(x: rusqlite::Error) -> String {
    if x.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) {
        "That username is taken.".into()
    } else {
        format!("The user could not be saved: {x}")
    }
}
pub fn shown_name(s: &str) -> Res<String> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 60 || s.chars().any(char::is_control) {
        return Err("Enter a display name of up to 60 characters.".into());
    }
    Ok(s.into())
}
/// May be empty. Only looked at roughly: whether it works shows when something is sent there.
pub fn email_address(s: &str) -> Res<String> {
    let s = s.trim();
    let fine = s.is_empty()
        || s.len() <= 254
            && !s.chars().any(|c| c.is_whitespace() || c.is_control())
            && s.split_once('@').is_some_and(|(a, b)| {
                !a.is_empty()
                    && !b.contains('@')
                    && b.contains('.')
                    && !b.starts_with('.')
                    && !b.ends_with('.')
            });
    if fine {
        Ok(s.into())
    } else {
        Err("That is not an email address.".into())
    }
}
impl Store {
    pub fn open(dir: &Path) -> Res<Self> {
        std::fs::create_dir_all(dir).map_err(e)?;
        let db = Connection::open(dir.join("server.db"))
            .map_err(|x| format!("cannot open the database in {}: {x}", dir.display()))?;
        crate::platform::make_private(&dir.join("server.db"));
        db.execute_batch(
            "pragma journal_mode=wal; pragma synchronous=normal; pragma cache_size=-1024;
            create table if not exists meta(key text primary key, value text not null);
            create table if not exists users(
                id text primary key, name text not null collate nocase unique, hash text not null,
                admin int not null, config text not null, last_login int not null);
            create table if not exists sessions(
                token text primary key, user text not null references users(id), device text,
                device_id text, client text, version text, created int, seen int);
            create table if not exists known(
                user text not null, device text not null, at int not null,
                primary key(user, device)) without rowid;
            create table if not exists user_data(
                user text not null, item text not null, data text not null,
                primary key(user, item)) without rowid;
            create table if not exists prefs(
                key text primary key, value text not null) without rowid;
            create table if not exists probes(
                path text primary key, stamp text not null, probe text not null) without rowid;
            create table if not exists details(
                item text primary key, at int not null, found text) without rowid;
            create table if not exists blurs(
                path text primary key, stamp text not null, hash text not null) without rowid;
            create table if not exists activity(
                id integer primary key, at int, kind text, name text, detail text, user text,
                severity text);",
        )
        .map_err(e)?;
        // Until 0.1.0 the one name was both. That column stays the username; the shown name begins
        // as the same.
        for c in ["display", "email"] {
            if db.prepare(&format!("select {c} from users")).is_err() {
                db.execute(&format!("alter table users add column {c} text"), [])
                    .map_err(e)?;
            }
        }
        // Empty for everybody from before: they see every folder and wait for nothing
        for c in ["folders text", "waiting int"] {
            if db
                .prepare(&format!(
                    "select {} from users",
                    c.split(' ').next().unwrap()
                ))
                .is_err()
            {
                db.execute(&format!("alter table users add column {c}"), [])
                    .map_err(e)?;
            }
        }
        let own = |k: &str| -> Res<String> {
            if let Some(v) = db
                .query_row("select value from meta where key=?1", [k], |r| r.get(0))
                .optional()
                .map_err(e)?
            {
                return Ok(v);
            }
            let v = random_hex(16);
            db.execute("insert into meta values(?1, ?2)", [k, &v])
                .map_err(e)?;
            Ok(v)
        };
        let (server_id, picture_key) = (own("server_id")?, own("picture_key")?);
        let users = db
            .prepare(
                "select id,name,hash,admin,config,last_login,display,email,folders,waiting from \
            users",
            )
            .map_err(e)?
            .query_map([], |r| {
                Ok(User {
                    id: r.get(0)?,
                    username: r.get(1)?,
                    name: r
                        .get::<_, Option<String>>(6)?
                        .map_or_else(|| r.get(1), Ok)?,
                    email: r.get::<_, Option<String>>(7)?.unwrap_or_default(),
                    hash: r.get(2)?,
                    admin: r.get(3)?,
                    config: serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or_default(),
                    last_login: r.get(5)?,
                    // Something unreadable means no folder, never all
                    folders: r
                        .get::<_, Option<String>>(8)?
                        .map(|t| serde_json::from_str(&t).unwrap_or_default()),
                    waiting: r.get::<_, Option<i64>>(9)?.unwrap_or(0),
                })
            })
            .map_err(e)?
            .filter_map(Result::ok)
            .map(|u| (u.id.clone(), u))
            .collect();
        let sessions = db
            .prepare("select token,user,device,device_id,client,version,created,seen from sessions")
            .map_err(e)?
            .query_map([], |r| {
                Ok(Session {
                    token: r.get(0)?,
                    user: r.get(1)?,
                    device: r.get(2)?,
                    device_id: r.get(3)?,
                    client: r.get(4)?,
                    version: r.get(5)?,
                    created: r.get(6)?,
                    seen: r.get(7)?,
                })
            })
            .map_err(e)?
            .filter_map(Result::ok)
            .map(|s| (s.token.clone(), s))
            .collect();
        let mut data: HashMap<String, HashMap<String, UserData>> = HashMap::new();
        for (u, i, d) in db
            .prepare("select user,item,data from user_data")
            .map_err(e)?
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(e)?
            .flatten()
        {
            data.entry(u)
                .or_default()
                .insert(i, serde_json::from_str(&d).unwrap_or_default());
        }
        let blurs = db
            .prepare("select stamp,hash from blurs")
            .map_err(e)?
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))
            .map_err(e)?
            .flatten()
            .filter_map(|(s, h)| Some((s.strip_prefix(BLUR)?.to_string(), h)))
            .collect();
        Ok(Self {
            adding: Mutex::new(()),
            db: Mutex::new(db),
            server_id,
            picture_key,
            rights: AtomicU64::new(1),
            ended: tokio::sync::watch::channel(()).0,
            choices: AtomicU64::new(1),
            pictures: dir.join("pictures"),
            portraits: dir.join("people"),
            portrait_change: Mutex::new(()),
            reading: crate::guard::Reading::new(dir),
            users: RwLock::new(users),
            sessions: RwLock::new(sessions),
            data: RwLock::new(data),
            blurs: RwLock::new(blurs),
        })
    }
    fn rights_changed(&self) {
        self.rights.fetch_add(1, Ordering::SeqCst);
        self.ended.send_replace(());
    }
    fn run(&self, sql: &str, p: impl rusqlite::Params) {
        if let Err(x) = self.db.lock().unwrap().execute(sql, p) {
            log(format!("could not save: {x}"));
        }
    }

    // people. Those who wait are nobody to everything else: only `waiting`, `check` and the choice
    // of a username know them.
    pub fn users(&self) -> Vec<User> {
        self.sorted(|u| u.waiting == 0)
    }
    pub fn waiting(&self) -> Vec<User> {
        let mut v = self.sorted(|u| u.waiting != 0);
        v.sort_by_key(|u| u.waiting);
        v
    }
    fn sorted(&self, which: impl Fn(&User) -> bool) -> Vec<User> {
        let mut v: Vec<_> = self
            .users
            .read()
            .unwrap()
            .values()
            .filter(|u| which(u))
            .cloned()
            .collect();
        v.sort_by_key(|u| u.name.to_lowercase());
        v
    }
    pub fn user(&self, id: &str) -> Option<User> {
        self.users
            .read()
            .unwrap()
            .get(id)
            .filter(|u| u.waiting == 0)
            .cloned()
    }
    /// Changes somebody as they are now, not as they were when a request began. `f` also gets the
    /// number of administrators.
    pub fn edit(&self, id: &str, f: impl FnOnce(&mut User, usize) -> Res<()>) -> Res<User> {
        self.alter(id, false, f)
    }
    /// Lets somebody in who waits
    pub fn approve(&self, id: &str, folders: Option<Vec<String>>) -> Res<User> {
        self.alter(id, true, |u, _| {
            u.waiting = 0;
            u.folders = folders;
            Ok(())
        })
    }
    fn alter(
        &self,
        id: &str,
        waiting: bool,
        f: impl FnOnce(&mut User, usize) -> Res<()>,
    ) -> Res<User> {
        let mut m = self.users.write().unwrap();
        let old = m
            .get(id)
            .filter(|u| (u.waiting != 0) == waiting)
            .ok_or("There is no such user.")?;
        let mut u = old.clone();
        f(&mut u, m.values().filter(|u| u.admin).count())?;
        self.db
            .lock()
            .unwrap()
            .execute(
                "update users set name=?2,hash=?3,admin=?4,config=?5,last_login=?6,display=?7,\
                email=?8,folders=?9,waiting=?10 where id=?1",
                params![
                    u.id,
                    u.username,
                    u.hash,
                    u.admin,
                    u.config.to_string(),
                    u.last_login,
                    u.name,
                    u.email,
                    written(&u.folders),
                    u.waiting
                ],
            )
            .map_err(refused)?;
        let new = (u.admin, &u.folders) != (old.admin, &old.folders);
        m.insert(u.id.clone(), u.clone());
        if new {
            self.rights_changed()
        }
        Ok(u)
    }
    /// Takes folders that no longer exist out of everybody's list. The list stays a list: an empty
    /// one means no folder.
    pub fn keep_folders(&self, known: &[String]) {
        let gone = |u: &User| u.folders.iter().flatten().any(|f| !known.contains(f));
        for u in self.sorted(gone) {
            if let Err(x) = self.alter(&u.id, u.waiting != 0, |u, _| {
                if let Some(f) = &mut u.folders {
                    f.retain(|f| known.contains(f))
                }
                Ok(())
            }) {
                log(x)
            }
        }
    }
    /// `name`: what others see; the username when it is empty
    pub fn add_user(
        &self,
        username: &str,
        name: &str,
        email: &str,
        password: &str,
        admin: bool,
    ) -> Res<User> {
        self.add([username, name, email, password], admin, None, None, false)?
            .ok_or_else(|| "The user could not be saved.".into())
    }
    /// The first administrator, or nobody when there is one already
    pub fn add_first(
        &self,
        username: &str,
        name: &str,
        email: &str,
        password: &str,
    ) -> Res<Option<User>> {
        self.add([username, name, email, password], true, None, None, true)
    }
    /// Somebody who is no administrator, with these folders
    pub fn add_person(&self, who: [&str; 4], folders: Option<Vec<String>>) -> Res<User> {
        self.add(who, false, folders, None, false)?
            .ok_or_else(|| "The user could not be saved.".into())
    }
    /// Somebody who has to wait, without any folder. Nobody when `most` wait already.
    pub fn add_waiting(&self, who: [&str; 4], most: usize) -> Res<Option<User>> {
        self.add(who, false, Some(vec![]), Some(most), false)
    }
    fn add(
        &self,
        [username, name, email, password]: [&str; 4],
        admin: bool,
        folders: Option<Vec<String>>,
        most_waiting: Option<usize>,
        first: bool,
    ) -> Res<Option<User>> {
        self.free_username(username, None)?;
        good_password(password)?;
        let name = if name.trim().is_empty() {
            username.trim().to_string()
        } else {
            shown_name(name)?
        };
        let (email, hash) = (email_address(email)?, hash(password)?);
        let _one = self.adding.lock().unwrap();
        if most_waiting.is_some_and(|n| self.waiting().len() >= n) {
            return Ok(None);
        }
        // Again, because the password took a while
        let u = User {
            id: random_hex(16),
            username: self.free_username(username, None)?,
            name,
            email,
            hash,
            admin,
            config: Value::Null,
            last_login: 0,
            folders,
            waiting: if most_waiting.is_some() { now() } else { 0 },
        };
        // The database decides, as another program (--add-user) may be writing to it too
        let n = self
            .db
            .lock()
            .unwrap()
            .execute(
                "insert into \
            users(id,name,hash,admin,config,last_login,display,email,folders,waiting) select \
            ?1,?2,?3,?4,?5,0,?6,?7,?9,?10 where not ?8 or not exists(select 1 from users \
            where admin<>0)",
                params![
                    u.id,
                    u.username,
                    u.hash,
                    u.admin,
                    u.config.to_string(),
                    u.name,
                    u.email,
                    first,
                    written(&u.folders),
                    u.waiting
                ],
            )
            .map_err(refused)?;
        if n == 0 {
            return Ok(None);
        }
        self.users.write().unwrap().insert(u.id.clone(), u.clone());
        self.rights_changed();
        Ok(Some(u))
    }
    /// Also one that another program has added since this one started
    pub fn has_administrator(&self) -> bool {
        self.users.read().unwrap().values().any(|u| u.admin)
            || self
                .db
                .lock()
                .unwrap()
                .query_row(
                    "select exists(select 1 from users where admin<>0)",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(true)
    }
    pub fn delete_user(&self, id: &str) -> Res<()> {
        self.remove(id, false)
    }
    /// Turns away somebody who waits
    pub fn refuse(&self, id: &str) -> Res<()> {
        self.remove(id, true)
    }
    fn remove(&self, id: &str, waiting: bool) -> Res<()> {
        let mut m = self.users.write().unwrap();
        let u = m
            .get(id)
            .filter(|u| (u.waiting != 0) == waiting)
            .ok_or("There is no such user.")?;
        if u.admin && m.values().filter(|u| u.admin).count() == 1 {
            return Err("The last administrator cannot be removed.".into());
        }
        self.run("delete from sessions where user=?1", [id]);
        self.run("delete from user_data where user=?1", [id]);
        self.run("delete from known where user=?1", [id]);
        self.run("delete from prefs where key>=?1||':' and key<?1||';'", [id]);
        self.run("delete from users where id=?1", [id]);
        m.remove(id);
        drop(m);
        if let Err(x) = self.remove_portrait(id) {
            log(format!(
                "could not delete the picture of a removed user: {x}"
            ));
        }
        self.end_sessions(id, None);
        self.data.write().unwrap().remove(id);
        self.rights_changed();
        Ok(())
    }
    /// A username that can be given to `whose`, or to somebody new
    pub fn free_username(&self, username: &str, whose: Option<&str>) -> Res<String> {
        let n = username.trim();
        if n.is_empty()
            || n.chars().count() > 40
            || !n.chars().all(|c| c.is_alphanumeric() || "._-".contains(c))
        {
            return Err(
                "A username has up to 40 letters, digits, dots, dashes or underscores, \
                without spaces."
                    .into(),
            );
        }
        if self
            .sorted(|_| true)
            .iter()
            .any(|u| Some(u.id.as_str()) != whose && u.username.to_lowercase() == n.to_lowercase())
        {
            return Err("That username is taken.".into());
        }
        Ok(n.into())
    }
    /// Also finds somebody who waits; the caller has to look. Only the username counts. Takes about
    /// as long for an unknown one as for a wrong password.
    pub fn check(&self, username: &str, password: &str) -> Option<User> {
        const NOBODY: &str = concat!(
            "$argon2id$v=19$m=19456,t=2,p=1$bm90YXJlYWxzYWx0$",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        );
        let u = self
            .sorted(|_| true)
            .into_iter()
            .find(|u| u.username.to_lowercase() == username.trim().to_lowercase());
        let ok = PasswordHash::new(u.as_ref().map_or(NOBODY, |u| &u.hash)).is_ok_and(|h| {
            Argon2::default()
                .verify_password(password.as_bytes(), &h)
                .is_ok()
        });
        u.filter(|_| ok)
    }

    // sign-ins
    pub fn session(&self, token: &str) -> Option<Session> {
        self.sessions.read().unwrap().get(token).cloned()
    }
    pub fn sessions(&self) -> Vec<Session> {
        self.sessions.read().unwrap().values().cloned().collect()
    }
    /// One sign-in per device and user: signing in again replaces the old one.
    pub fn sign_in(
        &self,
        user: &mut User,
        device: &str,
        device_id: &str,
        client: &str,
        version: &str,
    ) -> Session {
        let old: Vec<_> = self
            .sessions()
            .into_iter()
            .filter(|s| s.user == user.id && s.device_id == device_id)
            .collect();
        old.iter().for_each(|s| self.sign_out(&s.token));
        let t = now();
        let s = Session {
            token: random_hex(16),
            user: user.id.clone(),
            device: device.into(),
            device_id: device_id.into(),
            client: client.into(),
            version: version.into(),
            created: t,
            seen: t,
        };
        self.run(
            "insert into sessions values(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                s.token,
                s.user,
                s.device,
                s.device_id,
                s.client,
                s.version,
                s.created,
                s.seen
            ],
        );
        self.run(
            "insert or replace into known values(?1,?2,?3)",
            params![s.user, md5_hex(device_id), t],
        );
        self.run(
            "delete from known where user=?1 and device not in (select device from known \
            where user=?1 order by at desc limit 50)",
            [&s.user],
        );
        self.sessions
            .write()
            .unwrap()
            .insert(s.token.clone(), s.clone());
        // The devices that were quiet longest make room, only ever this person's own
        let mut mine: Vec<_> = self
            .sessions()
            .into_iter()
            .filter(|x| x.user == user.id)
            .collect();
        mine.sort_by_key(|x| std::cmp::Reverse(x.seen.max(x.created)));
        for x in mine.iter().filter(|x| x.token != s.token).skip(DEVICES - 1) {
            self.sign_out(&x.token)
        }
        if let Ok(u) = self.edit(&user.id, |u, _| {
            u.last_login = t;
            Ok(())
        }) {
            *user = u
        }
        s
    }
    /// Whether this person has signed in on this device before. Takes the same way for a name that
    /// nobody has.
    pub fn knows(&self, username: &str, device_id: &str) -> bool {
        let old = self.sessions().iter().any(|s| {
            s.device_id == device_id
                && self
                    .user(&s.user)
                    .is_some_and(|u| u.username.to_lowercase() == username.trim().to_lowercase())
        });
        self.db
            .lock()
            .unwrap()
            .query_row(
                "select exists(select 1 from known k join users u on u.id=k.user where \
            k.device=?1 and u.name=?2)",
                [&md5_hex(device_id), username.trim()],
                |r| r.get(0),
            )
            .unwrap_or(false)
            || old
    }
    /// Everything that hangs on it ends too: tickets, films that are being sent, live connections
    pub fn sign_out(&self, token: &str) {
        self.run("delete from sessions where token=?1", [token]);
        if self.sessions.write().unwrap().remove(token).is_some() {
            self.rights_changed()
        }
    }
    pub fn end_sessions(&self, user: &str, except: Option<&str>) {
        for s in self
            .sessions()
            .iter()
            .filter(|s| s.user == user && Some(s.token.as_str()) != except)
        {
            self.sign_out(&s.token);
        }
    }
    /// Remembers activity in memory, and on disk at most every ten minutes, to leave the storage
    /// asleep.
    pub fn touch(&self, token: &str) {
        let t = now();
        let mut m = self.sessions.write().unwrap();
        if let Some(s) = m.get_mut(token) {
            let old = std::mem::replace(&mut s.seen, t);
            drop(m);
            if t / (600 * TICKS) != old / (600 * TICKS) {
                self.run(
                    "update sessions set seen=?2 where token=?1",
                    params![token, t],
                );
            }
        }
    }
    /// An app that was updated keeps its sign-in and names its new version with each request, and
    /// a device may be given another name. Written only when one differs, letter case aside. The
    /// name of the app stays as at sign-in. Not for a cast receiver, which borrows the sign-in of
    /// another app, nor for the phone app's own sign-in, which the web app uses under names of its
    /// own.
    pub fn refresh(&self, token: &str, auth: &HashMap<String, String>) {
        let version = auth_part(auth, "version");
        let device = auth_part(auth, "device");
        // What differs from the sign-in, of the version and the device's name
        let changes = |s: &Session| {
            let client = auth_part(auth, "client").unwrap_or_else(|| s.client.clone());
            if s.device_id == OWN_APP || client.to_lowercase().contains("chromecast") {
                return (None, None);
            }
            let differs = |new: &&String, old: &str| {
                !new.trim().is_empty()
                    && new.as_str() != old
                    && new.to_lowercase() != old.to_lowercase()
            };
            (
                version.as_ref().filter(|v| differs(v, &s.version)),
                device.as_ref().filter(|v| differs(v, &s.device)),
            )
        };
        // Nearly every request ends here, having only read
        let same = |s: &Session| changes(s) == (None, None);
        if self.sessions.read().unwrap().get(token).is_none_or(same) {
            return;
        }
        let (version, device) = {
            let mut m = self.sessions.write().unwrap();
            let Some(s) = m.get_mut(token) else {
                return;
            };
            let (version, device) = changes(s);
            if let Some(v) = version {
                s.version.clone_from(v)
            }
            if let Some(d) = device {
                s.device.clone_from(d)
            }
            (s.version.clone(), s.device.clone())
        };
        self.run(
            "update sessions set version=?2, device=?3 where token=?1",
            params![token, version, device],
        );
    }

    // progress and favourites
    pub fn data(&self, user: &str, item: &str) -> UserData {
        self.data
            .read()
            .unwrap()
            .get(user)
            .and_then(|m| m.get(item))
            .cloned()
            .unwrap_or_default()
    }
    /// For showing and playing: without the tracks that the person does not want to be remembered
    pub fn all_data(&self, user: &str) -> HashMap<String, UserData> {
        let mut all = self
            .data
            .read()
            .unwrap()
            .get(user)
            .cloned()
            .unwrap_or_default();
        let who = self.users.read().unwrap().get(user).cloned();
        for k in [SOUND, WORDS] {
            if who.as_ref().is_some_and(|u| !u.remembers(k)) {
                for d in all.values_mut() {
                    *d.choice(k) = None
                }
            }
        }
        all
    }
    /// `disk` = false keeps it in memory only (progress reports arrive every few seconds).
    pub fn set_data(&self, user: &str, item: &str, d: UserData, disk: bool) {
        if disk {
            self.run(
                "insert or replace into user_data values(?1,?2,?3)",
                params![user, item, serde_json::to_string(&d).unwrap()],
            );
        }
        self.data
            .write()
            .unwrap()
            .entry(user.into())
            .or_default()
            .insert(item.into(), d);
    }

    pub fn pref(&self, key: &str) -> Option<Value> {
        self.db
            .lock()
            .unwrap()
            .query_row("select value from prefs where key=?1", [key], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
    }
    /// False: too large, or this person has too many already
    pub fn set_pref(&self, user: &str, key: &str, v: &Value) -> bool {
        let v = v.to_string();
        if v.len() > PREF {
            return false;
        }
        let others = self.db.lock().unwrap().query_row(
            "select count(*), coalesce(sum(length(cast(value as blob))), 0) from prefs where \
            key>=?1||':' and key<?1||';' and key<>?2",
            [user, key],
            |r| Ok((r.get::<_, usize>(0)?, r.get::<_, usize>(1)?)),
        );
        if !others.is_ok_and(|(n, bytes)| n < PREFS && bytes + v.len() <= PREFS_BYTES) {
            return false;
        }
        self.run(
            "insert or replace into prefs values(?1,?2)",
            params![key, v],
        );
        true
    }

    pub fn meta(&self, k: &str) -> Option<String> {
        self.db
            .lock()
            .unwrap()
            .query_row("select value from meta where key=?1", [k], |r| r.get(0))
            .ok()
    }
    pub fn set_meta(&self, k: &str, v: Option<&str>) {
        match v {
            Some(v) => self.run("insert or replace into meta values(?1,?2)", [k, v]),
            None => self.run("delete from meta where key=?1", [k]),
        }
    }

    // file headers read by earlier scans
    pub fn probes(&self) -> HashMap<String, (String, Probe)> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db.prepare("select path,stamp,probe from probes") else {
            return HashMap::new();
        };
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        });
        rows.map(|r| {
            r.flatten()
                .filter_map(|(p, s, j)| Some((p, (s, serde_json::from_str(&j).ok()?))))
                .collect()
        })
        .unwrap_or_default()
    }
    pub fn save_probes(&self, new: &[(String, String, Probe)], gone: &[String]) {
        if new.is_empty() && gone.is_empty() {
            return;
        }
        let mut db = self.db.lock().unwrap();
        let done = (|| -> rusqlite::Result<()> {
            let t = db.transaction()?;
            for (p, s, x) in new {
                t.execute(
                    "insert or replace into probes values(?1,?2,?3)",
                    params![p, s, serde_json::to_string(x).unwrap()],
                )?;
            }
            for p in gone {
                t.execute("delete from probes where path=?1", [p])?;
            }
            t.commit()
        })();
        if let Err(x) = done {
            log(format!("could not save the scan: {x}"));
        }
    }

    // blurred placeholders, by the tag of the picture: it changes with the file
    pub fn blur(&self, tag: &str) -> Option<String> {
        let all = self.blurs.read().unwrap();
        all.get(tag).filter(|h| !h.is_empty()).cloned()
    }
    /// Whether this picture has been looked at, whether or not something came of it
    pub fn blurred(&self, tag: &str) -> bool {
        self.blurs.read().unwrap().contains_key(tag)
    }
    /// (path, tag, placeholder)
    pub fn save_blurs(&self, new: &[(String, String, String)]) {
        if new.is_empty() {
            return;
        }
        let mut db = self.db.lock().unwrap();
        let done = (|| -> rusqlite::Result<()> {
            let t = db.transaction()?;
            for (path, tag, hash) in new {
                t.execute(
                    "insert or replace into blurs values(?1,?2,?3)",
                    params![path, format!("{BLUR}{tag}"), hash],
                )?;
            }
            t.commit()
        })();
        drop(db);
        if let Err(x) = done {
            log(format!("could not save the placeholders of pictures: {x}"));
        }
        let mut all = self.blurs.write().unwrap();
        all.extend(new.iter().map(|(_, t, h)| (t.clone(), h.clone())));
    }
    /// Forgets the pictures that are gone
    pub fn tidy_blurs(&self, there: impl Fn(&str) -> bool) {
        let mut db = self.db.lock().unwrap();
        let done = (|| -> rusqlite::Result<Vec<String>> {
            let gone: Vec<(String, String)> = db
                .prepare("select path,stamp from blurs")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .flatten()
                .filter(|(p, _): &(String, _)| !there(p))
                .collect();
            let t = db.transaction()?;
            for (path, _) in &gone {
                t.execute("delete from blurs where path=?1", [path])?;
            }
            t.commit()?;
            Ok(gone
                .into_iter()
                .filter_map(|(_, s)| Some(s.strip_prefix(BLUR)?.to_string()))
                .collect())
        })();
        drop(db);
        match done {
            Ok(gone) => {
                let mut all = self.blurs.write().unwrap();
                gone.iter().for_each(|t| {
                    all.remove(t);
                })
            }
            Err(x) => log(format!("could not tidy the placeholders of pictures: {x}")),
        }
    }

    // what was found online: item id -> (when, details or nothing)
    pub fn details(&self) -> HashMap<String, (i64, Option<crate::details::Found>)> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db.prepare("select item,at,found from details") else {
            return HashMap::new();
        };
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        });
        rows.map(|r| {
            r.flatten()
                .map(|(i, at, f)| (i, (at, f.and_then(|f| serde_json::from_str(&f).ok()))))
                .collect()
        })
        .unwrap_or_default()
    }
    pub fn detail(&self, item: &str) -> Option<crate::details::Found> {
        let db = self.db.lock().unwrap();
        db.query_row("select found from details where item=?1", [item], |r| {
            r.get::<_, Option<String>>(0)
        })
        .ok()
        .flatten()
        .and_then(|f| serde_json::from_str(&f).ok())
    }
    /// Saves what the automatic search found. Not when somebody has chosen something since `seen`,
    /// as it may be about the wrong title.
    pub fn save_details(&self, item: &str, f: Option<&crate::details::Found>, seen: u64) -> bool {
        let db = self.db.lock().unwrap();
        if self.choices.load(Ordering::SeqCst) != seen {
            return false;
        }
        if let Err(e) = db.execute(
            "insert or replace into details values(?1,?2,?3)",
            params![item, now(), f.map(|f| serde_json::to_string(f).unwrap())],
        ) {
            log(format!("could not save: {e}"))
        }
        true
    }
    /// Saves a title that an administrator has chosen, and what becomes of its seasons and
    /// episodes, all or nothing
    pub fn choose(
        &self,
        item: &str,
        f: &crate::details::Found,
        below: &[(String, Option<crate::details::Found>)],
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let t = db.transaction()?;
        t.execute(
            "insert or replace into details values(?1,?2,?3)",
            params![item, now(), serde_json::to_string(f).unwrap()],
        )?;
        for (i, f) in below {
            match f {
                Some(f) => t.execute(
                    "insert or replace into details values(?1,?2,?3)",
                    params![i, now(), serde_json::to_string(f).unwrap()],
                )?,
                None => t.execute("delete from details where item=?1", [i])?,
            };
        }
        t.commit()?;
        self.choices.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    pub fn forget_details(&self, item: &str) {
        self.run("delete from details where item=?1", [item]);
    }

    pub fn password_changed(&self, u: &User) {
        self.note(
            "UserPasswordChanged",
            &format!("Password was changed for user {}", u.username),
            "",
            &u.id,
            "Information",
        )
    }
    pub fn note(&self, kind: &str, name: &str, detail: &str, user: &str, severity: &str) {
        let [name, detail] = [name, detail].map(one_line);
        self.run(
            "insert into activity(at,kind,name,detail,user,severity) values(?1,?2,?3,?4,?5,?6)",
            params![now(), kind, name, detail, user, severity],
        );
        self.run(
            "delete from activity where id < (select max(id) from activity) - 1000",
            [],
        );
    }
    pub fn activity(&self) -> Vec<Activity> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) = db
            .prepare("select id,at,kind,name,detail,user,severity from activity order by id desc")
        else {
            return vec![];
        };
        let rows = q.query_map([], |r| {
            Ok(Activity {
                id: r.get(0)?,
                at: r.get(1)?,
                kind: r.get(2)?,
                name: r.get(3)?,
                detail: r.get(4)?,
                user: r.get(5)?,
                severity: r.get(6)?,
            })
        });
        rows.map(|r| r.flatten().collect()).unwrap_or_default()
    }
}
pub fn hash(password: &str) -> Res<String> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).map_err(e)?;
    let salt = SaltString::encode_b64(&b).map_err(e)?;
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(e)?
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_apps_may_keep_is_counted_in_bytes() {
        let d = std::env::temp_dir().join(format!("prefs-{}", random_hex(8)));
        let s = Store::open(&d).unwrap();
        // Four bytes a letter: 120 KB each, 4 MB together
        let v = Value::from("\u{1F600}".repeat(30_000));
        assert_eq!(
            (
                (0..60)
                    .filter(|n| s.set_pref("ana", &format!("ana:{n}"), &v))
                    .count(),
                s.set_pref("ana", "ana:0", &v),
                s.set_pref("bo", "bo:0", &v)
            ),
            (34, true, true)
        );
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn placeholders_survive_a_restart_and_go_with_their_picture() {
        let d = std::env::temp_dir().join(format!("blurs-{}", random_hex(8)));
        let s = Store::open(&d).unwrap();
        let of = |p: &str, t: &str, h: &str| (p.to_string(), t.to_string(), h.to_string());
        s.save_blurs(&[
            of("/a.jpg", "a1", "001La6"),
            of("/b.gif", "b1", ""),
            of("/c.jpg", "c1", "001La6"),
        ]);
        // The file has changed: its new tag replaces the old one
        s.save_blurs(&[of("/a.jpg", "a2", "000000")]);
        drop(s);
        let s = Store::open(&d).unwrap();
        assert_eq!(s.blur("a2").as_deref(), Some("000000"));
        assert!(s.blur("a1").is_none() && !s.blurred("a1"));
        assert!(s.blur("b1").is_none() && s.blurred("b1"));
        s.tidy_blurs(|p| p != "/c.jpg");
        assert!(!s.blurred("c1") && s.blurred("a2"));
        drop(s);
        assert!(!Store::open(&d).unwrap().blurred("c1"));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_choice_is_not_replaced_by_an_older_search() {
        use crate::details::Found;
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        std::fs::create_dir_all(&d).unwrap();
        let titled = |t: &str, chosen| Found {
            title: Some(t.into()),
            chosen,
            ..Default::default()
        };
        let now = |s: &Store| {
            s.details()
                .get("a")
                .and_then(|x| x.1.clone())
                .map(|f| (f.title.unwrap(), f.chosen))
        };
        let s = Store::open(&d).unwrap();
        let seen = s.choices.load(Ordering::SeqCst);
        assert!(s.save_details("a", Some(&titled("Wrong", false)), seen));
        s.choose("a", &titled("Right", true), &[]).unwrap();
        assert!(!s.save_details("a", Some(&titled("Wrong", false)), seen));
        assert_eq!(now(&s), Some(("Right".into(), true)));
        drop(s);
        assert_eq!(now(&Store::open(&d).unwrap()), Some(("Right".into(), true)));
        std::fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn users_from_before_keep_their_sign_in() {
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        std::fs::create_dir_all(&d).unwrap();
        let db = Connection::open(d.join("server.db")).unwrap();
        db.execute_batch(
            "create table users(id text primary key, name text not null collate nocase \
            unique, hash text not null, admin int not null, config text not null, last_login \
            int not null);",
        )
        .unwrap();
        db.execute(
            "insert into users values('1','Old Name',?1,1,'null',7)",
            [hash("pw").unwrap()],
        )
        .unwrap();
        drop(db);
        for _ in 0..2 {
            let s = Store::open(&d).unwrap();
            let mut u = s.check("old name", "pw").unwrap();
            assert_eq!(
                (u.username.as_str(), u.name.is_empty(), u.last_login),
                ("Old Name", false, 7)
            );
            assert!(u.limits().is_none() && u.folders.is_none() && u.waiting == 0);
            u.name = "New".into();
            s.edit(&u.id, |x, _| {
                *x = u.clone();
                Ok(())
            })
            .unwrap();
        }
        assert_eq!(Store::open(&d).unwrap().user("1").unwrap().name, "New");
        std::fs::remove_dir_all(d).ok();
    }
    #[test]
    fn people_and_progress_survive_a_restart() {
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        let (id, token);
        {
            let s = Store::open(&d).unwrap();
            let mut u = s.add_user("Ana", "Mum", "", "right", true).unwrap();
            assert!(
                s.add_user("ana", "", "", "xxxx", false).is_err()
                    && s.add_user("two words", "", "", "xxxx", false).is_err()
                    && s.add_user("bo", "", "no address", "xxxx", false).is_err()
            );
            // Two people may show the same name, and it opens nothing
            assert_eq!(
                s.add_user("bo", "Mum", "bo@example.org", "right", false)
                    .unwrap()
                    .name,
                "Mum"
            );
            assert!(s.check("Mum", "right").is_none());
            assert!(s.check("ANA", "right").is_some());
            assert!(s.check("Ana", "wrong").is_none() && s.check("nobody", "right").is_none());
            assert!(s.delete_user(&u.id).is_err());
            token = s.sign_in(&mut u, "tv", "1", "web", "1").token;
            s.set_data(
                &u.id,
                "x",
                UserData {
                    position: 5,
                    ..Default::default()
                },
                true,
            );
            id = u.id;
        }
        let s = Store::open(&d).unwrap();
        assert_eq!(s.session(&token).unwrap().user, id);
        assert_eq!(s.data(&id, "x").position, 5);
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
    /// What a request with these values in its Authorization header brings
    fn named(values: &str) -> HashMap<String, String> {
        let mut h = axum::http::HeaderMap::new();
        h.insert(
            "authorization",
            format!("MediaBrowser {values}").parse().unwrap(),
        );
        crate::http::auth_parts(&h)
    }
    #[test]
    fn a_sign_in_takes_the_version_of_an_updated_app() {
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        let s = Store::open(&d).unwrap();
        let mut u = s.add_user("ana", "", "", "secret", true).unwrap();
        let t = s.sign_in(&mut u, "tv", "1", "web", "0.5.3-rc").token;
        let held = |s: &Store| s.session(&t).unwrap().version;
        // Nothing, nothing but space, or other letter case only
        for v in [
            "",
            "Version=\"\"",
            "Version=\"%20\"",
            "Version=\"0.5.3-RC\"",
        ] {
            s.refresh(&t, &named(v));
            assert_eq!(held(&s), "0.5.3-rc", "{v}");
        }
        s.refresh(&t, &named("Client=\"Chromecast\", Version=\"9\""));
        assert_eq!(held(&s), "0.5.3-rc");
        s.refresh(&t, &named("Client=\"web\", Version=\"0.5.4\""));
        assert_eq!(held(&s), "0.5.4");
        drop(s);
        let s = Store::open(&d).unwrap();
        assert_eq!(held(&s), "0.5.4");
        // The same version again writes nothing: what was put there by hand stays
        s.run("update sessions set version='by hand'", []);
        s.refresh(&t, &named("Version=\"0.5.4\""));
        drop(s);
        let s = Store::open(&d).unwrap();
        assert_eq!(held(&s), "by hand");
        // A long one is kept at the length that sign-in keeps, and is not written twice
        let long = named(&format!("Version=\"{}\"", "9".repeat(500)));
        s.refresh(&t, &long);
        assert_eq!(held(&s), "9".repeat(200));
        s.run("update sessions set version='by hand'", []);
        s.refresh(&t, &long);
        drop(s);
        let s = Store::open(&d).unwrap();
        assert_eq!(held(&s), "by hand");
        // The phone app's own sign-in keeps what it was given
        let own = s.sign_in(&mut u, "This phone", OWN_APP, "web", "1").token;
        s.refresh(&own, &named("Version=\"2\""));
        assert_eq!(s.session(&own).unwrap().version, "1");
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_sign_in_takes_the_new_name_of_a_device() {
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        let s = Store::open(&d).unwrap();
        let mut u = s.add_user("ana", "", "", "secret", true).unwrap();
        let t = s.sign_in(&mut u, "Old phone", "1", "web", "1").token;
        let held = |s: &Store| {
            let x = s.session(&t).unwrap();
            (x.device, x.client, x.version)
        };
        let is = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        for v in ["Device=\"\"", "Device=\"%20\"", "Device=\"OLD%20PHONE\""] {
            s.refresh(&t, &named(v));
            assert_eq!(held(&s), is("Old phone", "web", "1"), "{v}");
        }
        s.refresh(&t, &named("Client=\"Chromecast\", Device=\"TV\""));
        assert_eq!(held(&s), is("Old phone", "web", "1"));
        // The name of the app is not taken
        s.refresh(&t, &named("Client=\"other\", Device=\"New%20phone\""));
        assert_eq!(held(&s), is("New phone", "web", "1"));
        drop(s);
        let s = Store::open(&d).unwrap();
        assert_eq!(held(&s), is("New phone", "web", "1"));
        let long = named(&format!("Device=\"{}\"", "n".repeat(500)));
        s.refresh(&t, &long);
        assert_eq!(held(&s), is(&"n".repeat(200), "web", "1"));
        s.run("update sessions set device='by hand'", []);
        s.refresh(&t, &long);
        drop(s);
        let s = Store::open(&d).unwrap();
        assert_eq!(held(&s), is("by hand", "web", "1"));
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn chosen_tracks_belong_to_one_person_and_survive_a_restart() {
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        let s = Store::open(&d).unwrap();
        let (ana, bo) = (
            s.add_user("ana", "", "", "secret", true).unwrap().id,
            s.add_user("bo", "", "", "secret", false).unwrap().id,
        );
        let c = Choice {
            index: 2,
            lang: "swa".into(),
            ..Default::default()
        };
        s.set_data(
            &ana,
            "x",
            UserData {
                position: 5,
                sound: Some(c.clone()),
                words: Some(Choice {
                    index: -1,
                    ..Default::default()
                }),
                ..Default::default()
            },
            true,
        );
        // What version 0.3.1 wrote: the tracks that played last, which nobody may have chosen
        let old = concat!(
            r#"{"position":7,"played":true,"count":3,"favorite":true,"#,
            r#""last_played":9,"audio":2,"subtitle":4}"#
        );
        s.run(
            "insert into user_data values(?1,'old',?2)",
            params![ana, old],
        );
        drop(s);
        let s = Store::open(&d).unwrap();
        assert_eq!(
            s.data(&ana, "old"),
            UserData {
                position: 7,
                played: true,
                count: 3,
                favorite: true,
                last_played: 9,
                sound: None,
                words: None
            }
        );
        assert_eq!(s.all_data(&ana)["x"].sound, Some(c.clone()));
        assert!(s.data(&bo, "x") == UserData::default() && s.all_data(&bo).is_empty());
        // Switched off: not used, but still there when it is switched on again
        let set = |v: bool| {
            s.edit(&ana, |u, _| {
                u.config = serde_json::json!({ "RememberAudioSelections": v });
                Ok(())
            })
            .unwrap()
        };
        set(false);
        assert!(
            s.all_data(&ana)["x"].sound.is_none()
                && s.all_data(&ana)["x"].words.is_some()
                && s.all_data(&ana)["x"].position == 5
        );
        set(true);
        assert_eq!(s.all_data(&ana)["x"].sound, Some(c));
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn what_one_person_can_keep() {
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        let s = Store::open(&d).unwrap();
        assert!(
            s.add_user("ana", "", "", "abc", true).is_err()
                && s.add_user("ana", "", "", &"x".repeat(1001), true).is_err()
        );
        let (mut ana, mut bo) = (
            s.add_user("ana", "", "", "secret", true).unwrap(),
            s.add_user("bo", "", "", "secret", false).unwrap(),
        );
        let small = serde_json::json!("x");
        assert!(
            (0..PREFS + 5)
                .filter(|n| s.set_pref(&bo.id, &format!("{}:a:{n}", bo.id), &small))
                .count()
                == PREFS
                && s.set_pref(&bo.id, &format!("{}:a:0", bo.id), &small)
        );
        assert!(!s.set_pref(
            &ana.id,
            &format!("{}:a:0", ana.id),
            &serde_json::json!("x".repeat(PREF))
        ));
        let large = serde_json::json!("x".repeat(PREF - 10));
        assert_eq!(
            (0..99)
                .filter(|n| s.set_pref(&ana.id, &format!("{}:a:{n}", ana.id), &large))
                .count(),
            32
        );
        // Too many devices: the oldest of the same person goes, and is still known
        let first = s.sign_in(&mut ana, "tv", "tv", "web", "1").token;
        let (last, seen) = (
            s.sign_in(&mut bo, "d", "0", "web", "1").token,
            s.rights.load(Ordering::SeqCst),
        );
        for n in 1..=DEVICES {
            s.sign_in(&mut bo, "d", &n.to_string(), "web", "1");
        }
        assert!(
            s.session(&first).is_some()
                && s.session(&last).is_none()
                && s.sessions().len() == DEVICES + 1
                && s.rights.load(Ordering::SeqCst) > seen
        );
        assert!(
            s.knows("BO", "99")
                && s.knows("ana", "tv")
                && !s.knows("ana", "99")
                && !s.knows("nobody", "99")
        );
        s.delete_user(&bo.id).unwrap();
        assert!(
            s.pref(&format!("{}:a:0", bo.id)).is_none()
                && s.pref(&format!("{}:a:0", ana.id)).is_some()
                && !s.knows("bo", "99")
        );
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn folders_of_people() {
        let d = std::env::temp_dir().join(format!("store-{}", random_hex(4)));
        let s = Store::open(&d).unwrap();
        let f = |v: &[&str]| Some(v.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        let (ana, bo) = (
            s.add_user("ana", "", "", "xxxx", true).unwrap(),
            s.add_person(["bo", "", "", "xxxx"], f(&["a", "b"]))
                .unwrap(),
        );
        // Somebody signs in with what was read a moment ago, while an administrator takes a folder
        // away: the folder stays away
        let (mut early, before) = (
            s.check("bo", "xxxx").unwrap(),
            s.rights.load(Ordering::SeqCst),
        );
        s.edit(&bo.id, |u, _| {
            u.folders = f(&["a"]);
            Ok(())
        })
        .unwrap();
        s.sign_in(&mut early, "tv", "1", "web", "1");
        assert!(
            s.user(&bo.id).unwrap().folders == f(&["a"])
                && early.folders == f(&["a"])
                && s.rights.load(Ordering::SeqCst) > before
        );
        // A folder that is gone is forgotten, and an empty list is not "all"
        s.keep_folders(&["b".into()]);
        for s in [&s, &Store::open(&d).unwrap()] {
            assert_eq!(s.user(&bo.id).unwrap().limits(), Some(&[][..]))
        }
        // Administrators have no limits, and get their list back when they are none any more
        s.edit(&ana.id, |u, _| {
            u.folders = f(&["b"]);
            Ok(())
        })
        .unwrap();
        assert!(s.user(&ana.id).unwrap().limits().is_none());
        // What cannot be read opens nothing
        s.run("update users set folders='broken' where id=?1", [&bo.id]);
        assert_eq!(
            Store::open(&d).unwrap().user(&bo.id).unwrap().limits(),
            Some(&[][..])
        );
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
}
