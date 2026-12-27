//! Slows down whoever guesses passwords, without shutting out the person whose password it is.
//! Counted before the password is looked at, so that many guesses at the same moment gain nothing,
//! and by the name as it was typed, so that the answer does not tell whether there is such a user.
//! Kept in memory only.
use crate::{joining::place, util::*};
use md5::{Digest, Md5};
use std::{collections::HashMap, net::IpAddr, sync::Mutex};

const MINUTE: i64 = 60 * TICKS;
/// Mistakes for one name from one address before there is a wait, which then doubles up to the
/// longest
const FREE: f64 = 5.0;
const WAIT: i64 = 5 * TICKS;
const LONGEST: i64 = 15 * MINUTE;
/// Mistakes from one address with any names, and for one name from any address. One a minute is
/// forgotten.
const PLACE: f64 = 30.0;
const NAME: f64 = 50.0;
/// While somebody tries one name from many addresses, each address gets one try, then this wait
const BUSY: i64 = 5 * MINUTE;
const MOST: usize = 4096;

type Key = [u8; 16];
fn key(kind: &str, name: &str, from: &str) -> Key {
    Md5::digest(format!("{kind}\0{}\0{from}", name.trim().to_lowercase())).into()
}
#[derive(Default, Clone, Copy)]
struct Row {
    count: f64,
    at: i64,
    until: i64,
}
impl Row {
    /// Mistakes that are not forgotten yet
    fn left(&self, t: i64) -> f64 {
        (self.count - (t - self.at).max(0) as f64 / MINUTE as f64).max(0.0)
    }
}
#[derive(Default)]
pub struct Tries(Mutex<HashMap<Key, Row>>);
/// An attempt that was counted. `right` takes it back.
pub struct Try {
    pair: Key,
    wide: Vec<Key>,
}
impl Try {
    fn of(name: &str, from: IpAddr, device: Option<&str>) -> Self {
        let from = place(from).to_string();
        match device {
            Some(d) => Try {
                pair: key("device", name, d),
                wide: vec![],
            },
            None => Try {
                pair: key("pair", name, &from),
                wide: vec![key("place", "", &from), key("name", name, "")],
            },
        }
    }
}
/// What is known. A time that is still to come would make a wait longer than it was meant to be, so
/// it counts as now.
fn of(m: &mut HashMap<Key, Row>, k: &Key, t: i64) -> Row {
    let Some(r) = m.get_mut(k) else {
        return Row::default();
    };
    let ahead = (r.at - t).max(0);
    (r.at, r.until) = (r.at - ahead, r.until - ahead);
    *r
}
fn held(m: &mut HashMap<Key, Row>, x: &Try, t: i64) -> Option<i64> {
    let mut wait = of(m, &x.pair, t).until - t;
    if let Some(place) = x.wide.first() {
        wait = wait.max(((of(m, place, t).left(t) - PLACE + 1.0) * MINUTE as f64) as i64)
    }
    (wait > 0).then(|| wait / TICKS + 1)
}
impl Tries {
    /// `device`: one that this person has signed in with before. It has a count of its own, so
    /// nobody else can use it up.
    /// Err: how many seconds to wait.
    pub fn begin(
        &self,
        name: &str,
        from: IpAddr,
        device: Option<&str>,
        t: i64,
    ) -> Result<Try, i64> {
        let (x, mut m) = (Try::of(name, from, device), self.0.lock().unwrap());
        if let Some(wait) = held(&mut m, &x, t) {
            return Err(wait);
        }
        let old = of(&mut m, &x.pair, t);
        let (free, first) = if x
            .wide
            .last()
            .is_some_and(|name| of(&mut m, name, t).left(t) >= NAME)
        {
            (1.0, BUSY)
        } else {
            (FREE, WAIT)
        };
        for k in x.wide.iter() {
            let r = of(&mut m, k, t);
            put(
                &mut m,
                *k,
                Row {
                    count: (r.left(t) + 1.0).min(2.0 * NAME),
                    at: t,
                    until: 0,
                },
                t,
            )
        }
        // An hour without a mistake, and it begins anew
        let count = if t - old.at > 60 * MINUTE {
            1.0
        } else {
            old.count + 1.0
        };
        let until = if count < free {
            0
        } else {
            t + (first << (count - free).min(20.0) as u32).min(LONGEST)
        };
        put(
            &mut m,
            x.pair,
            Row {
                count,
                at: t,
                until,
            },
            t,
        );
        Ok(x)
    }
    /// How many seconds there are to wait, without counting anything
    pub fn wait(&self, name: &str, from: IpAddr, device: Option<&str>, t: i64) -> Option<i64> {
        held(&mut self.0.lock().unwrap(), &Try::of(name, from, device), t)
    }
    /// The password was right
    pub fn right(&self, x: Try) {
        let mut m = self.0.lock().unwrap();
        m.remove(&x.pair);
        for k in x.wide {
            if let Some(r) = m.get_mut(&k) {
                r.count = (r.count - 1.0).max(0.0)
            }
        }
    }
}
fn put(m: &mut HashMap<Key, Row>, k: Key, r: Row, t: i64) {
    if m.len() >= MOST && !m.contains_key(&k) {
        m.retain(|_, r| t < r.until || t - r.at < 60 * MINUTE);
        // Still full: the smallest count is worth the least
        if m.len() >= MOST {
            if let Some(k) = m
                .iter()
                .min_by(|a, b| a.1.count.total_cmp(&b.1.count).then(a.1.at.cmp(&b.1.at)))
                .map(|x| *x.0)
            {
                m.remove(&k);
            }
        }
    }
    m.insert(k, r);
}
/// "7 seconds", "3 minutes"
pub fn words(seconds: i64) -> String {
    let (n, what) = if seconds < 100 {
        (seconds, "second")
    } else {
        ((seconds + 59) / 60, "minute")
    };
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ip(n: u32) -> IpAddr {
        std::net::Ipv4Addr::from(0x0A00_0000 + n).into()
    }
    #[test]
    fn waits_grow_and_end() {
        let (x, mut t) = (Tries::default(), 1_000 * MINUTE);
        for _ in 0..5 {
            assert!(x.begin("Ana", ip(1), None, t).is_ok())
        }
        let mut waits = vec![];
        for _ in 0..9 {
            let w = x.begin(" ana", ip(1), None, t).err().unwrap();
            waits.push(w);
            assert!(x.begin("ana", ip(1), None, t).is_err());
            t += w * TICKS;
            assert!(x.begin("ana", ip(1), None, t).is_ok())
        }
        assert_eq!(waits, [6, 11, 21, 41, 81, 161, 321, 641, 901]);
        // Another address, another name and a known device are not held up
        assert!(
            x.begin("ana", ip(2), None, t).is_ok()
                && x.begin("bo", ip(1), None, t).is_ok()
                && x.begin("ana", ip(1), Some("tv"), t).is_ok()
        );
        // The right password ends it, and so does an hour
        let y = x.begin("ana", ip(3), None, t).unwrap();
        x.right(y);
        for _ in 0..5 {
            assert!(x.begin("ana", ip(3), None, t).is_ok())
        }
        t += 61 * MINUTE;
        for _ in 0..5 {
            assert!(x.begin("ana", ip(1), None, t).is_ok())
        }
    }
    #[test]
    fn a_clock_that_goes_back_makes_no_wait_longer() {
        let (x, t, day) = (Tries::default(), 100_000 * MINUTE, 1440 * MINUTE);
        for _ in 0..5 {
            x.begin("ana", ip(1), None, t).unwrap();
        }
        for n in 0..30 {
            x.begin(&format!("u{n}"), ip(2), None, t).unwrap();
        }
        assert_eq!(
            (
                x.begin("ana", ip(1), None, t).err(),
                x.begin("ana", ip(1), None, t - day).err(),
                x.wait("bo", ip(2), None, t - day)
            ),
            (Some(6), Some(6), Some(61))
        );
        // And from then on it goes by
        assert!(
            x.begin("ana", ip(1), None, t - day + MINUTE).is_ok()
                && x.begin("bo", ip(2), None, t - day + 2 * MINUTE).is_ok()
        );
    }
    #[test]
    fn asking_for_the_wait_counts_nothing() {
        let x = Tries::default();
        for _ in 0..50 {
            assert!(x.wait("ana", ip(1), None, MINUTE).is_none())
        }
        assert!(
            x.begin("ana", ip(1), None, MINUTE).is_ok()
                && x.0.lock().unwrap().values().all(|r| r.count == 1.0)
        );
    }
    #[test]
    fn many_names_and_many_addresses() {
        let (x, t) = (Tries::default(), 1_000 * MINUTE);
        assert_eq!(
            (0..100)
                .filter(|n| x.begin(&format!("u{n}"), ip(1), None, t).is_ok())
                .count(),
            30
        );
        assert_eq!(
            (0..100)
                .filter(|n| x
                    .begin(&format!("u{n}"), ip(1), None, t + 10 * MINUTE)
                    .is_ok())
                .count(),
            10
        );
        let t = t + 10 * MINUTE;
        // A new address always has a try, and a known device has all of them
        assert!((0..500).all(|n| x.begin("ana", ip(100 + n), None, t).is_ok()));
        assert!(
            x.begin("ana", ip(9000), None, t).is_ok() && x.begin("ana", ip(9000), None, t).is_err()
        );
        assert_eq!(
            (0..9)
                .filter(|_| x.begin("ana", ip(9001), Some("tv"), t).is_ok())
                .count(),
            5
        );
        for n in 0..9000 {
            let _ = x.begin(&n.to_string(), ip(n), None, t);
        }
        assert!(x.0.lock().unwrap().len() <= MOST);
        // What counted most is still known
        assert!(x.begin("u1000", ip(1), None, t).is_err());
        assert_eq!(
            (words(1), words(6), words(901)),
            ("1 second".into(), "6 seconds".into(), "16 minutes".into())
        );
    }
}
