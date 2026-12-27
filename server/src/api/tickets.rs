//! Tickets: what lets a player that cannot sign in fetch one film. A playback answer hands one out,
//! and it stands in the address of the film, its pieces and its subtitles.
use super::Ctx;
use crate::http::Query;
use crate::util::{norm_id, now, random_hex, seal, tick, TICKS};
use crate::App;

/// One ticket: the ticket, film, time, who it is for, and the sign-in it was given to
type Ticket = (String, String, i64, String, String);

/// Tickets handed out with playback answers: ticket, film, time, for whom. Each opens one film for
/// twelve hours, for reading only, and only as long as that person may see it. The last one is the
/// sign-in it was given to, and ends with it.
pub(super) static TICKETS: std::sync::Mutex<Vec<Ticket>> = std::sync::Mutex::new(Vec::new());

/// Tickets one person can have at a time. More push out their own oldest one, never somebody
/// else's.
pub(super) const TICKETS_EACH: usize = 200;

pub(super) const TICKET_LIFE: i64 = 12 * 3600 * 10_000_000; // ticks

pub(super) fn ticket_fits(ticket: &str, film: &str, now: i64) -> bool {
    TICKETS
        .lock()
        .unwrap()
        .iter()
        .any(|t| t.0 == ticket && t.1 == film && now - t.2 < TICKET_LIFE)
}

/// Takes back what was given to sign-ins that have ended since the last request
pub(super) fn old_tickets(app: &App) {
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let rights = app.store.rights.load(std::sync::atomic::Ordering::SeqCst);
    // Under the lock, so that no request looks at the tickets between this look and the end of the
    // work
    let mut all = TICKETS.lock().unwrap();
    if SEEN.swap(rights, std::sync::atomic::Ordering::SeqCst) != rights {
        let open = !app.config().media_sign_in;
        all.retain(|t| {
            if t.4.is_empty() {
                open
            } else {
                app.store.session(&t.4).is_some()
            }
        })
    }
}

/// For whom the ticket in this address was made, if it fits the film there, and the sign-in behind
/// it
pub(super) fn ticket_in(
    seg: &[&str],
    raw: &[String],
    q: &Query,
    now: i64,
) -> Option<(String, String)> {
    let t = match seg {
        ["videos", id, "pack" | "live", _, _, ..] => {
            Some(raw[3].as_str()).filter(|t| norm_id(id).is_some_and(|i| ticket_fits(t, &i, now)))
        }
        _ => q.get("playsessionid").filter(|t| ticket_opens(seg, t, now)),
    }?;
    TICKETS
        .lock()
        .unwrap()
        .iter()
        .find(|x| x.0 == t)
        .map(|x| (x.3.clone(), x.4.clone()))
}

/// What a ticket opens without a sign-in: the film's file, and its subtitles
pub(super) fn ticket_opens(seg: &[&str], ticket: &str, now: i64) -> bool {
    let fits = |id: &str| norm_id(id).is_some_and(|i| ticket_fits(ticket, &i, now));
    match seg {
        ["videos", id, x] => (*x == "stream" || x.starts_with("stream.")) && fits(id),
        // Such an address names the film twice; both must be the film of the ticket
        ["videos", id, source, "subtitles", _, rest @ ..] => {
            matches!(rest.len(), 1 | 2) && fits(id) && fits(source)
        }
        _ => false,
    }
}

pub(super) fn new_ticket(film: &str, c: &Ctx) -> String {
    let start = format!("{}{:08x}", random_hex(2), (now() / TICKS) as u32);
    let t = (
        ticket_seal(c.app, &start, film, &c.by),
        film.to_string(),
        tick(),
        c.who.clone(),
        c.by.clone(),
    );
    let ticket = t.0.clone();
    keep_ticket(&mut TICKETS.lock().unwrap(), t);
    ticket
}

/// 32 letters, as apps know it from Jellyfin: some chance, the time, and a seal over both, the film
/// and the sign-in
pub(super) fn ticket_seal(app: &App, start: &str, film: &str, by: &str) -> String {
    format!(
        "{start}{}",
        &seal(
            &app.store.picture_key,
            &format!("ticket:{start}:{film}:{by}")
        )[..20]
    )
}

/// A phone may stop and start the server in the middle of a film, and players go on asking with the
/// addresses they have. So a ticket says itself, sealed, when and for which film and sign-in it was
/// made: it holds again for as long as that sign-in lasts.
pub(super) fn known_again(app: &App, ticket: &str, film: &str) {
    if ticket.len() != 32
        || !ticket.is_ascii()
        || TICKETS.lock().unwrap().iter().any(|t| t.0 == ticket)
    {
        return;
    }
    let (start, Ok(made)) = (&ticket[..12], u32::from_str_radix(&ticket[4..12], 16)) else {
        return;
    };
    let age = (now() / TICKS - made as i64).max(0) * TICKS;
    if age >= TICKET_LIFE {
        return;
    }
    let open = (!app.config().media_sign_in).then(Default::default);
    let of = app
        .store
        .sessions()
        .into_iter()
        .map(|s| (s.user, s.token))
        .chain(open)
        .find(|(_, by): &(String, String)| ticket_seal(app, start, film, by) == ticket);
    if let Some((who, by)) = of {
        keep_ticket(
            &mut TICKETS.lock().unwrap(),
            (ticket.into(), film.into(), tick() - age, who, by),
        )
    }
}

pub(super) fn keep_ticket(all: &mut Vec<Ticket>, new: Ticket) {
    all.retain(|t| new.2 - t.2 < TICKET_LIFE);
    if all.iter().filter(|t| t.3 == new.3).count() >= TICKETS_EACH {
        if let Some(n) = all.iter().position(|t| t.3 == new.3) {
            all.remove(n);
        }
    }
    all.push(new);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_ticket_opens_the_subtitles_of_its_film_only() {
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        TICKETS
            .lock()
            .unwrap()
            .push(("t9".into(), a.clone(), 1000, String::new(), String::new()));
        let opens = |p: &str, t: &str, at| ticket_opens(&p.split('/').collect::<Vec<_>>(), t, at);
        assert!(opens(
            &format!("videos/{a}/{a}/subtitles/2/0/stream.srt"),
            "t9",
            2000
        ));
        assert!(opens(
            &format!("videos/{a}/{a}/subtitles/2/stream.vtt"),
            "t9",
            2000
        ));
        assert!(opens(&format!("videos/{a}/stream.mkv"), "t9", 2000));
        for (x, y) in [(&a, &b), (&b, &a), (&b, &b)] {
            assert!(!opens(
                &format!("videos/{x}/{y}/subtitles/2/0/stream.srt"),
                "t9",
                2000
            ))
        }
        assert!(!opens(
            &format!("videos/{a}/{a}/subtitles/2/0/stream.srt"),
            "t8",
            2000
        ));
        assert!(!opens(
            &format!("videos/{a}/{a}/subtitles/2/0/stream.srt"),
            "t9",
            1000 + TICKET_LIFE
        ));
        for p in ["items", "users"] {
            assert!(!opens(&format!("{p}/{a}"), "t9", 2000))
        }
        assert!(!opens(&format!("items/{a}/download"), "t9", 2000));
    }
    #[test]
    fn nobody_pushes_out_the_tickets_of_others() {
        let (mut all, of) = (vec![], |n: usize, who: &str| {
            (
                n.to_string(),
                "film".to_string(),
                1000,
                who.to_string(),
                String::new(),
            )
        });
        keep_ticket(&mut all, of(0, "ana"));
        for n in 1..=TICKETS_EACH + 5 {
            keep_ticket(&mut all, of(n, "bo"))
        }
        assert!(all.len() == TICKETS_EACH + 1 && all[0].3 == "ana" && all[1].0 == "6");
    }
    #[test]
    fn a_ticket_opens_one_film_for_a_while() {
        TICKETS.lock().unwrap().push((
            "t1".into(),
            "film".into(),
            1000,
            String::new(),
            String::new(),
        ));
        assert!(ticket_fits("t1", "film", 2000));
        assert!(!ticket_fits("t1", "other", 2000));
        assert!(!ticket_fits("t2", "film", 2000));
        assert!(!ticket_fits("", "film", 2000));
        assert!(!ticket_fits("t1", "film", 1000 + TICKET_LIFE));
    }
}
