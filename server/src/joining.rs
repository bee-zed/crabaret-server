//! How people get an account without anybody signed in: the first administrator from another
//! device, and open sign-up. Both are off until the owner turns them on, and every rule is kept
//! here, whatever an app shows.
use crate::{
    store::{Store, User},
    util::*,
    App,
};
use axum::http::{header, HeaderMap};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv6Addr},
    sync::{atomic::Ordering, Mutex},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum What {
    SetUp,
    SignUp,
}
/// Why not: refused (403), too often (429), or something to correct (400)
#[derive(PartialEq, Debug)]
pub enum No {
    Refused(&'static str),
    Often,
    Wrong(String),
}
pub struct Form {
    pub username: String,
    pub name: String,
    pub email: String,
    pub password: String,
}

/// Accounts one address can make in a day, and how often it can try in an hour
const MADE: usize = 5;
const TRIES: usize = 30;
/// Accounts that may wait at the same time, from everywhere together
const WAITING: usize = 20;
const HOUR: i64 = 3600 * TICKS;
/// Address -> when it tried, and when it made an account. Forgotten when the server stops.
#[derive(Default)]
pub struct Limits(Mutex<HashMap<IpAddr, Times>>);

/// When one address tried, and when it made an account
type Times = (Vec<i64>, Vec<i64>);
/// A home or a phone has 2^64 addresses of version 6, which count as one
pub fn place(a: IpAddr) -> IpAddr {
    match a.to_canonical() {
        IpAddr::V6(a) => {
            let s = a.segments();
            Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0).into()
        }
        a => a,
    }
}
impl Limits {
    /// Looks and counts in one step, so that requests at the same moment cannot slip through
    fn try_once(&self, a: IpAddr, t: i64) -> bool {
        let mut m = self.0.lock().unwrap();
        m.retain(|_, (tries, made)| {
            tries.retain(|x| *x > t - HOUR);
            made.retain(|x| *x > t - 24 * HOUR);
            !tries.is_empty() || !made.is_empty()
        });
        let tries = &mut m.entry(place(a)).or_default().0;
        if tries.len() >= TRIES {
            return false;
        }
        tries.push(t);
        true
    }
    fn take(&self, a: IpAddr, t: i64) -> bool {
        let mut m = self.0.lock().unwrap();
        let made = &mut m.entry(place(a)).or_default().1;
        if made.len() >= MADE {
            return false;
        }
        made.push(t);
        true
    }
    fn give_back(&self, a: IpAddr) {
        if let Some((_, made)) = self.0.lock().unwrap().get_mut(&place(a)) {
            made.pop();
        }
    }
}

pub struct Door<'a> {
    pub store: &'a Store,
    pub limits: &'a Limits,
    pub set_up: bool,
    pub sign_up: bool,
    pub approval: bool,
    pub folders: Option<Vec<String>>,
    pub from: IpAddr,
    pub now: i64,
}
const FULL: &str = "Many people are waiting for an administrator already. Try again later.";
impl<'a> Door<'a> {
    pub fn of(app: &'a App, from: IpAddr, here: bool) -> Self {
        let c = app.config();
        Self {
            store: &app.store,
            limits: &app.joins,
            set_up: c.set_up_from_other_devices || app.set_up.load(Ordering::SeqCst) || here,
            sign_up: c.open_sign_up,
            approval: c.sign_up_approval,
            folders: (!c.sign_up_all_folders).then(|| c.sign_up_folders.clone()),
            from,
            now: tick(),
        }
    }
    /// All that a stranger learns
    pub fn welcome(&self) -> Value {
        json!({
            "HasAdministrator": self.store.has_administrator(),
            "MaySetUp": self.may(What::SetUp).is_ok(),
            "MaySignUp": self.may(What::SignUp).is_ok(),
        })
    }
    pub fn may(&self, what: What) -> Result<(), No> {
        match (what, self.store.has_administrator()) {
            (What::SetUp, true) => Err(No::Refused("This server has an administrator already.")),
            (What::SetUp, false) if !self.set_up => Err(No::Refused(
                "Create the first user in the Crabaret Server app. Doing it from another \
                device is turned off.",
            )),
            (What::SignUp, false) => Err(No::Refused(
                "This server is not set up yet, so nobody can sign up.",
            )),
            (What::SignUp, true) if !self.sign_up => Err(No::Refused(
                "Sign-up is turned off on this server. Ask its administrator for an account.",
            )),
            (What::SignUp, true) if self.approval && self.store.waiting().len() >= WAITING => {
                Err(No::Refused(FULL))
            }
            _ => Ok(()),
        }
    }
    /// The switch and the administrator come first: a closed door says nothing about which
    /// usernames are taken
    pub fn join(&self, what: What, f: &Form) -> Result<User, No> {
        self.may(what)?;
        if !self.limits.try_once(self.from, self.now) {
            return Err(No::Often);
        }
        if f.password.chars().count() < 4 {
            return Err(No::Wrong("Use a password of at least 4 characters.".into()));
        }
        if f.password.len() > 1000 {
            return Err(No::Wrong("This password is too long.".into()));
        }
        if what == What::SetUp {
            return match self
                .store
                .add_first(&f.username, &f.name, &f.email, &f.password)
            {
                Ok(Some(u)) => Ok(u),
                // Somebody else was faster
                Ok(None) => Err(No::Refused("This server has an administrator already.")),
                Err(e) => Err(No::Wrong(e)),
            };
        }
        if !self.limits.take(self.from, self.now) {
            return Err(No::Often);
        }
        // Never an administrator, whatever was asked for
        let who = [f.username.as_str(), &f.name, &f.email, &f.password];
        let made = if self.approval {
            self.store.add_waiting(who, WAITING)
        } else {
            self.store.add_person(who, self.folders.clone()).map(Some)
        };
        if !matches!(made, Ok(Some(_))) {
            self.limits.give_back(self.from)
        }
        made.map_err(No::Wrong)?.ok_or(No::Refused(FULL))
    }
}
/// On a computer: the program that shows the server there opens the browser with a key that is new
/// at each start. The browser keeps it as a cookie, and may then create the first administrator. To
/// come from this computer is not enough by itself: every website open in its browser does, and so
/// does everything that a proxy on it passes on.
const COOKIE: &str = "crabaret-set-up";
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}
/// The cookie for the right key, while it is of any use
pub fn pass(app: &App, from: IpAddr, key: &str) -> Option<String> {
    let k = app.set_up_key.as_ref().filter(|k| {
        from.to_canonical().is_loopback() && same(k, key) && !app.store.has_administrator()
    })?;
    Some(format!(
        "{COOKIE}={k}; Path=/Crabaret; HttpOnly; SameSite=Strict"
    ))
}
pub fn here(app: &App, from: IpAddr, h: &HeaderMap) -> bool {
    app.set_up_key
        .as_ref()
        .is_some_and(|k| from.to_canonical().is_loopback() && shown(h, k))
}
fn shown(h: &HeaderMap, key: &str) -> bool {
    let text = |k| h.get(k).and_then(|v| v.to_str().ok());
    // A page of another program on this computer has the same cookies, but not the same origin
    let own = text(header::ORIGIN)
        .is_none_or(|o| text(header::HOST).is_some_and(|h| o.strip_prefix("http://") == Some(h)));
    own && text(header::COOKIE).is_some_and(|c| {
        c.split(';')
            .filter_map(|c| c.trim().split_once('='))
            .any(|(n, v)| n == COOKIE && same(v, key))
    })
}
/// There is an administrator now, so the way in for the first one closes, however that one was made
pub fn close_set_up(app: &App) {
    app.set_up.store(false, Ordering::SeqCst);
    let _one = app.changing.lock().unwrap();
    app.conf.write().unwrap().set_up_from_other_devices = false;
    match crate::config::Config::load(&app.conf_path) {
        Ok(mut c) if c.set_up_from_other_devices => {
            c.set_up_from_other_devices = false;
            match c.save(&app.conf_path) {
                Ok(()) => {
                    if app.control.is_some() {
                        signal("settings")
                    }
                }
                Err(e) => log(e),
            }
        }
        Ok(_) => {}
        Err(e) => log(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Place(std::path::PathBuf, Store, Limits);
    impl Place {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("joining-{}", random_hex(8)));
            let s = Store::open(&d).unwrap();
            Self(d, s, Limits::default())
        }
        fn door(&self, set_up: bool, sign_up: bool) -> Door<'_> {
            Door {
                store: &self.1,
                limits: &self.2,
                set_up,
                sign_up,
                approval: false,
                folders: Some(vec![]),
                from: "192.168.1.5".parse().unwrap(),
                now: 100 * HOUR,
            }
        }
    }
    impl Drop for Place {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }
    fn form(n: &str) -> Form {
        Form {
            username: n.into(),
            name: String::new(),
            email: String::new(),
            password: "secret".into(),
        }
    }
    fn refused(r: Result<User, No>) -> bool {
        matches!(r, Err(No::Refused(_)))
    }

    #[test]
    fn the_first_administrator_only_when_allowed_and_only_once() {
        let p = Place::new();
        assert!(refused(
            p.door(false, false).join(What::SetUp, &form("ana"))
        ));
        assert_eq!(
            p.door(false, true).welcome(),
            json!({ "HasAdministrator": false, "MaySetUp": false, "MaySignUp": false })
        );
        assert_eq!(
            p.door(true, true).welcome(),
            json!({ "HasAdministrator": false, "MaySetUp": true, "MaySignUp": false })
        );
        assert!(p.1.users().is_empty());
        let u = p
            .door(true, false)
            .join(
                What::SetUp,
                &Form {
                    name: "Ana B.".into(),
                    email: "ana@example.org".into(),
                    ..form("ana")
                },
            )
            .unwrap();
        assert!(u.admin && u.name == "Ana B." && u.email == "ana@example.org");
        assert!(refused(p.door(true, false).join(What::SetUp, &form("eve"))));
        assert_eq!(
            p.door(true, false).welcome(),
            json!({ "HasAdministrator": true, "MaySetUp": false, "MaySignUp": false })
        );
        assert_eq!(p.1.users().len(), 1);
    }
    #[test]
    fn only_the_browser_that_got_the_key() {
        let k = "0123456789abcdef0123456789abcdef";
        let ask = |all: &[(&'static str, &str)]| {
            let mut h = HeaderMap::new();
            for (n, v) in all {
                h.insert(*n, v.parse().unwrap());
            }
            shown(&h, k)
        };
        let good = format!("other=1; {COOKIE}={k}");
        assert!(
            ask(&[
                ("cookie", &good),
                ("host", "localhost:8096"),
                ("origin", "http://localhost:8096")
            ]) && ask(&[("cookie", &good)])
        );
        assert!(
            !ask(&[])
                && !ask(&[("cookie", "crabaret-set-up=")])
                && !ask(&[("cookie", &good[..good.len() - 1])])
                && !ask(&[
                    ("host", "localhost:8096"),
                    ("origin", "http://localhost:8096")
                ])
        );
        assert!(
            !ask(&[
                ("cookie", &good),
                ("host", "localhost:8096"),
                ("origin", "http://localhost:3000")
            ]) && !ask(&[
                ("cookie", &good),
                ("host", "localhost:8096"),
                ("origin", "https://example.org")
            ])
        );
    }
    #[test]
    fn two_at_once_make_one_administrator() {
        let p = Place::new();
        let made = std::thread::scope(|s| {
            let all: Vec<_> = (0..6)
                .map(|n| {
                    let p = &p;
                    s.spawn(move || {
                        p.door(true, false)
                            .join(What::SetUp, &form(&format!("u{n}")))
                            .is_ok()
                    })
                })
                .collect();
            all.into_iter()
                .map(|t| t.join().unwrap())
                .filter(|x| *x)
                .count()
        });
        assert_eq!((made, p.1.users().len()), (1, 1));
        // One made by another program, which this one has not read
        let q = Place::new();
        Store::open(&q.0)
            .unwrap()
            .add_user("ana", "", "", "secret", true)
            .unwrap();
        assert!(
            q.1.users().is_empty()
                && q.1.has_administrator()
                && q.1.add_first("eve", "", "", "secret").unwrap().is_none()
        );
    }
    #[test]
    fn sign_up_needs_the_switch_and_an_administrator() {
        let p = Place::new();
        for on in [false, true] {
            assert!(refused(p.door(true, on).join(What::SignUp, &form("bo"))))
        }
        assert!(p.1.users().is_empty());
        p.1.add_user("ana", "", "", "secret", true).unwrap();
        // Also a taken username looks the same while it is off
        assert_eq!(
            p.door(false, false)
                .join(What::SignUp, &form("ana"))
                .unwrap_err(),
            p.door(false, false)
                .join(What::SignUp, &form("bo"))
                .unwrap_err()
        );
        assert!(
            !p.door(false, true)
                .join(What::SignUp, &form("bo"))
                .unwrap()
                .admin
        );
        assert_eq!(
            p.door(false, true).welcome(),
            json!({ "HasAdministrator": true, "MaySetUp": false, "MaySignUp": true })
        );
    }
    #[test]
    fn what_is_wrong_is_said() {
        let p = Place::new();
        p.1.add_user("ana", "", "", "secret", true).unwrap();
        for f in [
            form("ANA"),
            form("two words"),
            form(""),
            Form {
                email: "nowhere".into(),
                ..form("bo")
            },
            Form {
                password: "abc".into(),
                ..form("bo")
            },
            Form {
                password: "x".repeat(1001),
                ..form("bo")
            },
        ] {
            assert!(matches!(
                p.door(false, true).join(What::SignUp, &f),
                Err(No::Wrong(_))
            ));
        }
        assert_eq!(p.1.users().len(), 1);
    }
    #[test]
    fn the_same_username_at_once_is_given_once() {
        let p = Place::new();
        p.1.add_user("ana", "", "", "secret", true).unwrap();
        let made = std::thread::scope(|s| {
            let all: Vec<_> = (0..4)
                .map(|_| s.spawn(|| p.door(false, true).join(What::SignUp, &form("bo")).is_ok()))
                .collect();
            all.into_iter()
                .map(|t| t.join().unwrap())
                .filter(|x| *x)
                .count()
        });
        assert_eq!(
            (
                made,
                p.1.users().len(),
                Store::open(&p.0).unwrap().users().len()
            ),
            (1, 2, 2)
        );
    }
    #[test]
    fn one_address_makes_only_a_few() {
        let p = Place::new();
        p.1.add_user("ana", "", "", "secret", true).unwrap();
        // Mistakes do not use up the accounts
        for _ in 0..6 {
            assert!(matches!(
                p.door(false, true).join(What::SignUp, &form("ana")),
                Err(No::Wrong(_))
            ))
        }
        for n in 0..MADE {
            p.door(false, true)
                .join(What::SignUp, &form(&format!("u{n}")))
                .unwrap();
        }
        assert_eq!(
            p.door(false, true)
                .join(What::SignUp, &form("more"))
                .unwrap_err(),
            No::Often
        );
        assert!(Door {
            from: "192.168.1.6".parse().unwrap(),
            ..p.door(false, true)
        }
        .join(What::SignUp, &form("other"))
        .is_ok());
        assert!(Door {
            now: 125 * HOUR,
            ..p.door(false, true)
        }
        .join(What::SignUp, &form("later"))
        .is_ok());
        let l = Limits::default();
        assert!(
            (0..TRIES).all(|_| l.try_once("fd00::1".parse().unwrap(), HOUR))
                && !l.try_once("fd00::2".parse().unwrap(), HOUR)
                && l.try_once("fd00::1".parse().unwrap(), 3 * HOUR)
        );
    }
    #[test]
    fn new_people_wait_and_are_nobody_until_they_are_let_in() {
        let p = Place::new();
        p.1.add_user("ana", "", "", "secret", true).unwrap();
        let door = || Door {
            approval: true,
            folders: None,
            ..p.door(false, true)
        };
        let u = door().join(What::SignUp, &form("bo")).unwrap();
        // Known to the password check only, so that signing in can say why not
        assert!(
            u.waiting != 0
                && !u.admin
                && u.folders == Some(vec![])
                && p.1.user(&u.id).is_none()
                && p.1.users().len() == 1
        );
        assert!(
            p.1.check("bo", "secret").is_some_and(|u| u.waiting != 0)
                && p.1.check("bo", "wrong").is_none()
        );
        assert!(
            p.1.edit(&u.id, |u, _| {
                u.admin = true;
                Ok(())
            })
            .is_err()
                && p.1.delete_user(&u.id).is_err()
        );
        // Turning the switch off lets nobody in, a restart neither, and the username is taken
        assert!(matches!(
            p.door(false, true).join(What::SignUp, &form("BO")),
            Err(No::Wrong(_))
        ));
        assert_eq!(Store::open(&p.0).unwrap().waiting().len(), 1);
        let v = p.1.approve(&u.id, Some(vec!["f".into()])).unwrap();
        assert!(
            v.waiting == 0
                && v.limits() == Some(&["f".to_string()][..])
                && p.1.user(&u.id).is_some()
                && p.1.approve(&u.id, None).is_err()
                && p.1.refuse(&u.id).is_err()
        );
        let w = door().join(What::SignUp, &form("cy")).unwrap();
        p.1.refuse(&w.id).unwrap();
        assert!(
            p.1.waiting().is_empty()
                && p.1.check("cy", "secret").is_none()
                && door().join(What::SignUp, &form("cy")).is_ok()
        );
    }
    #[test]
    fn only_so_many_wait() {
        let p = Place::new();
        p.1.add_user("ana", "", "", "secret", true).unwrap();
        let at = |n: usize| Door {
            approval: true,
            from: format!("10.0.0.{n}").parse().unwrap(),
            ..p.door(false, true)
        };
        for n in 0..WAITING {
            at(n).join(What::SignUp, &form(&format!("u{n}"))).unwrap();
        }
        assert!(
            refused(at(99).join(What::SignUp, &form("more")))
                && at(99).welcome()["MaySignUp"] == false
        );
        // Also when somebody had passed the first look a moment earlier
        assert!(p
            .1
            .add_waiting(["more", "", "", "secret"], WAITING)
            .unwrap()
            .is_none());
        assert_eq!(p.1.waiting().len(), WAITING);
    }
    #[test]
    fn without_waiting_people_get_the_chosen_folders() {
        let p = Place::new();
        p.1.add_user("ana", "", "", "secret", true).unwrap();
        for (n, f) in [None, Some(vec![]), Some(vec!["f".to_string()])]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                Door {
                    folders: f.clone(),
                    ..p.door(false, true)
                }
                .join(What::SignUp, &form(&format!("u{n}")))
                .unwrap()
                .folders,
                f
            );
        }
    }
}
