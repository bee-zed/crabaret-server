//! For the program that runs this module, such as the phone app: the addresses under /_module/.
//! The route table for them is in api.rs.
use super::accounts::decide;
use super::admin::answer;
use super::work::heavy;
use super::Ctx;
use crate::http::{done, empty, missing, ok, reply};
use crate::library::Kind;
use crate::platform::memory;
use crate::store::{good_password, hash, OWN_APP};
use crate::util::{norm_id, now, TICKS};
use crate::{brand, dto, prepare, App};
use axum::http::request::Parts;
use axum::http::{header, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::net::SocketAddr;

/// Whether this request comes from the program that runs this module: from the same device, with
/// the token it was given
pub(super) fn allowed(app: &App, parts: &Parts, addr: SocketAddr) -> bool {
    let given = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let fits = app.control.as_ref().is_some_and(|t| {
        t.len() == given.len()
            && t.bytes()
                .zip(given.bytes())
                .fold(0, |a, (x, y)| a | (x ^ y))
                == 0
    });
    addr.ip().to_canonical().is_loopback() && fits
}

// Handlers: each answers one line of the route table in api.rs

/// A text field of the body that was sent, empty if it is not there
fn field(c: &Ctx, k: &str) -> String {
    c.body[k].as_str().unwrap_or("").to_string()
}

/// "done", or what went wrong in words the program can show
fn say(r: Result<(), String>) -> Response {
    match r {
        Ok(()) => done(),
        Err(e) => reply(
            StatusCode::BAD_REQUEST,
            "application/json",
            json!({ "error": e }).to_string(),
        ),
    }
}

/// Everything the program shows about the server
pub(super) fn status(c: &Ctx) -> Response {
    let (app, store) = (c.app, &c.app.store);
    let l = app.everything();
    let n = |k| l.items().filter(|i| i.kind == k).count();
    let playing: Vec<_> = store
        .sessions()
        .iter()
        .map(|x| dto::session(app, &l, x))
        .filter(|x| x.get("NowPlayingItem").is_some())
        .map(|x| {
            json!({
                "user": x["UserName"],
                "device": x["DeviceName"],
                "title": x["NowPlayingItem"]["Name"],
                "series": x["NowPlayingItem"]["SeriesName"],
                "paused": x["PlayState"]["IsPaused"],
            })
        })
        .collect();
    let update = crate::update::show(app, None);
    let conf = app.config();
    ok(json!({
        "name": conf.server_name,
        "version": env!("CARGO_PKG_VERSION"),
        "update": update,
        "port": conf.port,
        "upSeconds": (now() - app.started) / TICKS,
        "memoryBytes": memory(),
        "movies": n(Kind::Movie),
        "series": n(Kind::Series),
        "episodes": n(Kind::Episode),
        "videos": n(Kind::Video),
        "musicVideos": n(Kind::MusicVideo),
        "users": store.users().len(),
        "administrator": store.has_administrator(),
        "playing": playing,
        "scan": {
            "running": app.scanning.load(std::sync::atomic::Ordering::Relaxed),
            "finishedAt": app.scanned.lock().unwrap().1 / (TICKS / 1000),
            "problems": l.told(),
        },
        "details": app.details.lock().unwrap().clone(),
        "waiting": store.waiting().len(),
        "signUp": {
            "open": conf.open_sign_up,
            "approval": conf.sign_up_approval,
            "allFolders": conf.sign_up_all_folders,
            "folders": conf.sign_up_folders,
        },
        "libraries": l
            .views()
            .map(|v| {
                json!({
                    "id": v.id,
                    "name": v.name,
                    "kind": v.collection,
                    "path": v.path,
                    "paths": v.folders,
                    "items": l.number_in(&v.id),
                })
            })
            .collect::<Vec<_>>(),
    }))
}

pub(super) fn scan(c: &Ctx) -> Response {
    c.app.scan_all();
    done()
}

pub(super) fn reload(c: &Ctx) -> Response {
    let _one = c.app.changing.lock().unwrap();
    say(c.app.reload())
}

pub(super) async fn settings(c: &Ctx<'_>) -> Response {
    let (a, b) = (c.app.clone(), c.body.clone());
    answer(tokio::task::spawn_blocking(move || crate::settings::change(&a, &b)).await)
}

pub(super) async fn check_update(c: &Ctx<'_>) -> Response {
    let a = c.app.clone();
    answer(tokio::task::spawn_blocking(move || crate::update::check_by_hand(&a)).await)
}

/// The people who wait for an administrator
pub(super) fn waiting(c: &Ctx) -> Response {
    let waiting = c.app.store.waiting();
    let all: Vec<_> = waiting
        .iter()
        .map(|u| {
            json!({
                "id": u.id,
                "username": u.username,
                "name": u.name,
                "email": u.email,
                "since": u.waiting / (TICKS / 1000),
            })
        })
        .collect();
    ok(all.into())
}

/// Lets in (`yes`) or turns away somebody who waits
pub(super) fn answer_waiting(c: &Ctx, yes: bool, id: &str) -> Response {
    let id = norm_id(id).unwrap_or_default();
    say(decide(c, yes, &id, "The owner").map_err(|e| {
        if e.is_empty() {
            "This person is no longer waiting.".into()
        } else {
            e
        }
    }))
}

/// Which folders a user may see
pub(super) fn folders(c: &Ctx, id: &str) -> Response {
    let (app, store) = (c.app, &c.app.store);
    let changed = store.edit(&norm_id(id).unwrap_or_default(), |u, _| {
        u.folders = app.folders_in(&c.body, u.folders.take())?;
        Ok(())
    });
    say(changed.map(|_| ()))
}

/// What there is to convert: the whole picture, or (`next`) the next job
pub(super) async fn look(c: &Ctx<'_>, next: bool) -> Response {
    let a = c.app.clone();
    let looked = tokio::task::spawn_blocking(move || {
        prepare::look(&a.dir, &a.library(), &a.config().clone())
    });
    match looked.await {
        Ok((o, job)) => ok(if next { job.unwrap_or(Value::Null) } else { o }),
        _ => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// A report about the conversion of the film that somebody watches. `n`: the number of the run.
pub(super) fn live_report(c: &Ctx, n: &str) -> Response {
    if let Ok(n) = n.parse() {
        crate::live::ended(c.app, n, &c.body)
    }
    done()
}

/// A piece of the film that somebody watches, which the phone app has made. `n`: the number of the
/// run; the body is the piece.
pub(super) fn take_piece(c: &Ctx, n: &str, name: &str) -> Response {
    let run = n.parse().map_err(|_| "This run is over.");
    let taken = run.and_then(|n| crate::live::take(c.app, n, name, c.sent.to_vec()));
    say(taken.map_err(String::from))
}

/// How far the conversion in the background has come
pub(super) fn converting(c: &Ctx) -> Response {
    *c.app.converting.lock().unwrap() = c.body.clone();
    done()
}

/// The phone app shows the web app's settings to whoever holds the phone, as the first
/// administrator
pub(super) fn sign_in(c: &Ctx) -> Response {
    let (app, store) = (c.app, &c.app.store);
    let Some(mut u) = store.users().into_iter().find(|u| u.admin) else {
        return say(Err("Create your user first.".into()));
    };
    let s = store.sign_in(
        &mut u,
        "This phone",
        OWN_APP,
        brand::NAME,
        env!("CARGO_PKG_VERSION"),
    );
    ok(json!({
        "token": s.token,
        "user": u.id,
        "server": store.server_id,
        "name": app.config().server_name,
    }))
}

/// How the conversion of one film went
pub(super) async fn conversion_result(c: &Ctx<'_>, id: &str) -> Response {
    let (a, id, b) = (
        c.app.clone(),
        norm_id(id).unwrap_or_default(),
        c.body.clone(),
    );
    let kept = tokio::task::spawn_blocking(move || prepare::result(&a.dir, &a.library(), &id, &b));
    say(kept.await.unwrap_or_else(|e| Err(e.to_string())))
}

/// Removes the smaller versions that were made of films
pub(super) async fn clear_conversions(c: &Ctx<'_>) -> Response {
    let d = c.app.dir.clone();
    let cleared = tokio::task::spawn_blocking(move || prepare::clear(&d));
    say(cleared.await.unwrap_or_else(|e| Err(e.to_string())))
}

/// Numbers for the program's charts
pub(super) fn metrics(c: &Ctx) -> Response {
    let (app, store) = (c.app, &c.app.store);
    let l = app.library();
    let week_ago = now() - 7 * 86_400 * TICKS;
    let plays: Vec<_> = store
        .activity()
        .iter()
        .filter(|a| a.kind == "VideoPlayback" && a.at > week_ago)
        .map(|a| a.at / (TICKS / 1000))
        .collect();
    let sizes: Vec<_> = l
        .views()
        .map(|v| {
            let bytes = l.descendants(&v.id).iter().map(|i| i.size).sum::<u64>();
            json!({ "name": v.name, "bytes": bytes })
        })
        .collect();
    let mut m = crate::metrics::report();
    for (k, v) in [
        ("plays", json!(plays)),
        ("storage", json!(sizes)),
        ("memoryBytes", json!(memory())),
        ("upSeconds", json!((now() - app.started) / TICKS)),
    ] {
        m[k] = v
    }
    ok(m)
}

pub(super) fn activity(c: &Ctx) -> Response {
    let entries: Vec<_> = c
        .app
        .store
        .activity()
        .into_iter()
        .take(50)
        .map(|a| {
            json!({
                "at": a.at / (TICKS / 1000),
                "text": a.name,
                "severity": a.severity,
            })
        })
        .collect();
    ok(entries.into())
}

pub(super) fn users(c: &Ctx) -> Response {
    let users = c.app.store.users();
    let all: Vec<_> = users
        .iter()
        .map(|u| {
            json!({
                "id": u.id,
                "username": u.username,
                "name": u.name,
                "admin": u.admin,
                "allFolders": u.limits().is_none(),
                "folders": u.limits().unwrap_or(&[]),
                "lastLogin": u.last_login / (TICKS / 1000),
            })
        })
        .collect();
    ok(all.into())
}

/// The first user is always an administrator
pub(super) async fn add_user(c: &Ctx<'_>) -> Response {
    let (app, store) = (c.app, &c.app.store);
    let (a, n, name, mail, p) = (
        app.clone(),
        field(c, "username"),
        field(c, "name"),
        field(c, "email"),
        field(c, "password"),
    );
    let admin = !store.has_administrator() || c.body["admin"] == true;
    let added = heavy(move || {
        a.store.add_user(&n, &name, &mail, &p, admin)?;
        if admin {
            crate::joining::close_set_up(&a)
        }
        Ok(())
    });
    match added.await {
        Ok(x) => say(x),
        Err(r) => r,
    }
}

pub(super) fn delete_user(c: &Ctx, id: &str) -> Response {
    say(c.app.store.delete_user(&norm_id(id).unwrap_or_default()))
}

pub(super) async fn set_password(c: &Ctx<'_>, id: &str) -> Response {
    let store = &c.app.store;
    let Some(u) = store.user(&norm_id(id).unwrap_or_default()) else {
        return missing();
    };
    let p = field(c, "password");
    if let Err(e) = good_password(&p) {
        return say(Err(e));
    }
    match heavy(move || hash(&p)).await {
        Ok(Ok(h)) => {
            let saved = store.edit(&u.id, |u, _| {
                u.hash = h;
                Ok(())
            });
            if saved.is_err() {
                return missing();
            }
            store.end_sessions(&u.id, None);
            store.password_changed(&u);
            done()
        }
        _ => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

pub(super) fn stop(c: &Ctx) -> Response {
    c.app.stop.notify_one();
    done()
}
