//! Users and sign-in: who may come in, new accounts, and what an administrator decides about
//! people.
use super::signed::Signed;
use super::work::{heavy, turn, wait, work};
use super::{no, Ctx, Out, NOBODY};
use crate::http::{done, empty, invalid, missing, ok, reply, unauthorized};
use crate::joining::{Door, Form, No, What};
use crate::store::{good_password, hash, PREF};
use crate::util::{iso, norm_id, tick};
use crate::{dto, joining};
use axum::http::{header, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;

// Handlers: each answers one line of the route table in api.rs

pub(super) fn list(r: &Signed) -> Out {
    r.admin()?;
    let app = r.c.app;
    let users = app.store.users();
    let all: Vec<_> = users.iter().map(|u| dto::user(app, u)).collect();
    Ok(ok(all.into()))
}

pub(super) fn myself(r: &Signed) -> Out {
    Ok(ok(dto::user(r.c.app, &r.me.user)))
}

pub(super) fn get(r: &Signed, id: &str) -> Out {
    let Some(id) = norm_id(id) else {
        return no(invalid("userId", id));
    };
    if id != r.me.user.id {
        r.admin()?
    }
    let user = r.c.app.store.user(&id).ok_or_else(|| Some(missing()))?;
    Ok(ok(dto::user(r.c.app, &user)))
}

pub(super) async fn create(r: &Signed<'_>) -> Out {
    r.admin()?;
    let app = r.c.app;
    let (a, name, p, mail) = (
        app.clone(),
        r.text("Name").unwrap_or_default(),
        r.text("Password").unwrap_or_default(),
        r.text("Email").unwrap_or_default(),
    );
    // Apps made for Jellyfin send one name only
    let n = r.text("Username").unwrap_or_else(|| name.clone());
    let folders = app
        .folders_in(&r.c.body["Policy"], None)
        .map_err(|e| Some(reply(StatusCode::BAD_REQUEST, "text/plain", e)))?;
    let added = heavy(move || a.store.add_person([&n, &name, &mail, &p], folders)).await;
    Ok(match added {
        Ok(Ok(u)) => ok(dto::user(app, &u)),
        Ok(Err(e)) => reply(StatusCode::BAD_REQUEST, "text/plain", e),
        Err(r) => r,
    })
}

/// Changes a user's names and email address. `id`: the one in the address, if there is one.
pub(super) fn edit(r: &Signed, id: Option<&str>) -> Out {
    let store = &r.c.app.store;
    let u = match id {
        Some(id) => store
            .user(&norm_id(id).unwrap_or_default())
            .ok_or_else(|| Some(missing()))?,
        None => r.user.clone(),
    };
    if u.id != r.me.user.id {
        r.admin()?
    }
    let bad = |e: String| Some(reply(StatusCode::BAD_REQUEST, "text/plain", e));
    let username = match r.text("Username").filter(|n| *n != u.username) {
        Some(n) => {
            r.admin()?;
            Some(store.free_username(&n, Some(&u.id)).map_err(bad)?)
        }
        None => None,
    };
    let name = r
        .text("Name")
        .map(|n| crate::store::shown_name(&n))
        .transpose()
        .map_err(bad)?;
    let email = r
        .text("Email")
        .map(|m| crate::store::email_address(&m))
        .transpose()
        .map_err(bad)?;
    store
        .edit(&u.id, |u, _| {
            if let Some(x) = username {
                u.username = x
            }
            if let Some(x) = name {
                u.name = x
            }
            if let Some(x) = email {
                u.email = x
            }
            Ok(())
        })
        .map_err(bad)?;
    Ok(done())
}

pub(super) fn delete(r: &Signed, id: &str) -> Out {
    r.admin()?;
    let id = norm_id(id).unwrap_or_default();
    Ok(match r.c.app.store.delete_user(&id) {
        Ok(()) => done(),
        Err(e) => reply(StatusCode::BAD_REQUEST, "text/plain", e),
    })
}

/// A new password. `id`: the one in the address, if there is one.
pub(super) async fn password(r: &Signed<'_>, id: Option<&str>) -> Out {
    let (c, me) = (r.c, r.me);
    let (app, store) = (c.app, &c.app.store);
    let mut u = r.user.clone();
    if let Some(id) = id {
        let id = norm_id(id).unwrap_or_default();
        if id != me.user.id {
            r.admin()?
        }
        u = store.user(&id).ok_or_else(|| Some(missing()))?;
    }
    let (new, old) = (
        r.text("NewPw").unwrap_or_default(),
        r.text("CurrentPw").unwrap_or_default(),
    );
    good_password(&new).map_err(|e| Some(reply(StatusCode::BAD_REQUEST, "text/plain", e)))?;
    // An administrator can set any password, so asking for the old one would protect nothing
    let own = u.id == me.user.id && !me.user.admin;
    // Whoever holds a signed-in device could guess here as well. Counted for this sign-in alone, so
    // that nobody else is held up.
    let (from, often) = (c.addr.ip(), "Too many attempts");
    let held = own
        .then(|| app.tries.wait("", from, Some(&c.token), tick()))
        .flatten();
    if let Some(n) = held {
        return no(wait(often, n));
    }
    let place = turn().await.map_err(Some)?;
    let count = if own {
        let begun = app.tries.begin("", from, Some(&c.token), tick());
        Some(begun.map_err(|n| Some(wait(often, n)))?)
    } else {
        None
    };
    let (a, name) = (app.clone(), u.username.clone());
    let h = work(place, move || {
        if own && a.store.check(&name, &old).is_none() {
            return None;
        }
        if let Some(x) = count {
            a.tries.right(x)
        }
        hash(&new).ok()
    })
    .await
    .ok_or_else(|| Some(empty(StatusCode::INTERNAL_SERVER_ERROR)))?;
    let Some(h) = h else {
        return no(reply(
            StatusCode::FORBIDDEN,
            "text/plain",
            "The current password is not right.",
        ));
    };
    let saved = store.edit(&u.id, |u, _| {
        u.hash = h;
        Ok(())
    });
    if saved.is_err() {
        return no(missing());
    }
    store.end_sessions(&u.id, Some(&c.token));
    store.password_changed(&u);
    Ok(done())
}

/// The web app's settings of one user, kept as they are sent
pub(super) fn configuration(r: &Signed, id: Option<&str>) -> Out {
    let c = r.c;
    let id = match id {
        Some(id) => norm_id(id).unwrap_or_default(),
        None => r.user.id.clone(),
    };
    if id != r.me.user.id {
        r.admin()?
    }
    if !c.body.is_object() {
        return no(invalid("body", ""));
    }
    if c.body.to_string().len() > PREF {
        return no(empty(StatusCode::PAYLOAD_TOO_LARGE));
    }
    let saved = c.app.store.edit(&id, |u, _| {
        u.config = c.body.clone();
        Ok(())
    });
    if saved.is_err() {
        return no(missing());
    }
    Ok(done())
}

/// What a user may do: administrator or not, and which folders
pub(super) fn policy(r: &Signed, id: &str) -> Out {
    r.admin()?;
    let c = r.c;
    let (app, store) = (c.app, &c.app.store);
    let u = store
        .user(&norm_id(id).unwrap_or_default())
        .ok_or_else(|| Some(missing()))?;
    // A limit that is accepted but not kept would be worse than none
    if limits(&c.body) {
        return no(reply(
            StatusCode::BAD_REQUEST,
            "text/plain",
            "This server can limit users only to folders. Nothing was changed.",
        ));
    }
    let changed = store.edit(&u.id, |u, admins| {
        let a = c.body["IsAdministrator"].as_bool().unwrap_or(u.admin);
        if u.admin && !a && admins == 1 {
            return Err("There must be at least one administrator.".into());
        }
        // Administrators see every folder. What was chosen for them before stays, for the day they
        // are none.
        if !a {
            u.folders = app.folders_in(&c.body, u.folders.take())?
        }
        u.admin = a;
        Ok(())
    });
    Ok(match changed {
        Ok(_) => done(),
        Err(e) => {
            let status = if e.starts_with("There must") {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::BAD_REQUEST
            };
            reply(status, "text/plain", e)
        }
    })
}

/// The people who wait for an administrator
pub(super) fn waiting(r: &Signed) -> Out {
    r.admin()?;
    let waiting = r.c.app.store.waiting();
    let all: Vec<_> = waiting
        .iter()
        .map(|u| {
            json!({
                "Id": u.id,
                "Username": u.username,
                "Name": u.name,
                "Email": u.email,
                "Since": iso(u.waiting),
            })
        })
        .collect();
    Ok(ok(all.into()))
}

/// Lets in (`yes`) or turns away somebody who waits
pub(super) fn answer_waiting(r: &Signed, yes: bool, id: &str) -> Out {
    r.admin()?;
    let id = norm_id(id).unwrap_or_default();
    let answer = decide(r.c, yes, &id, &r.me.user.name);
    Ok(answer.map_or_else(
        |e| {
            if e.is_empty() {
                missing()
            } else {
                reply(StatusCode::BAD_REQUEST, "text/plain", e)
            }
        },
        |_| done(),
    ))
}

/// An account without anybody signed in. The app then signs in as usual.
pub(super) async fn join(c: &Ctx<'_>, what: What) -> Response {
    let no = |n: No| match n {
        No::Refused(t) => reply(StatusCode::FORBIDDEN, "text/plain", t),
        No::Often => reply(
            StatusCode::TOO_MANY_REQUESTS,
            "text/plain",
            "Too many accounts or attempts from this device. Try again later.",
        ),
        No::Wrong(t) => reply(StatusCode::BAD_REQUEST, "text/plain", t),
    };
    let from = c.addr.ip();
    let here = joining::here(c.app, from, &c.parts.headers);
    // A website elsewhere can send a form to this server from somebody's browser, but not one of
    // this type
    if !c
        .parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.trim()
                .to_ascii_lowercase()
                .starts_with("application/json")
        })
    {
        return empty(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    if let Err(n) = Door::of(c.app, from, here).may(what) {
        return no(n);
    }
    let text = |k: &str| c.body[k].as_str().unwrap_or("").to_string();
    let f = Form {
        username: text("Username"),
        name: text("Name"),
        email: text("Email"),
        password: text("Password"),
    };
    let app = c.app.clone();
    match heavy(move || {
        let r = Door::of(&app, from, here).join(what, &f);
        if r.is_ok() && what == What::SetUp {
            crate::joining::close_set_up(&app)
        }
        r
    })
    .await
    {
        Ok(Ok(u)) => {
            let how = if what == What::SetUp {
                "set up this server"
            } else if u.waiting != 0 {
                "asked for an account"
            } else {
                "signed up"
            };
            c.app.store.note(
                "UserCreated",
                &format!("{} ({}) {how}", u.name, u.username),
                &format!("IP address: {}", from.to_canonical()),
                &u.id,
                "Information",
            );
            ok(json!({
                "Id": u.id,
                "Username": u.username,
                "Name": u.name,
                "IsAdministrator": u.admin,
                "Waiting": u.waiting != 0,
            }))
        }
        Ok(Err(n)) => no(n),
        Err(r) => r,
    }
}

pub(super) async fn sign_in(
    c: &Ctx<'_>,
    auth: &std::collections::HashMap<String, String>,
) -> Response {
    let text = |k: &str| c.body[k].as_str().unwrap_or("").to_string();
    let (name, pw) = (text("Username"), text("Pw"));
    let part = |k: &str| {
        auth.get(k)
            .filter(|v| !v.is_empty())
            .map(|v| v.chars().take(200).collect::<String>())
    };
    let Some(((device, id), (client, version))) = part("device")
        .zip(part("deviceid"))
        .zip(part("client").zip(part("version")))
    else {
        return empty(StatusCode::BAD_REQUEST);
    };
    if name.is_empty() || name.len() > 200 || pw.len() > 1000 {
        return unauthorized();
    }
    // Too many mistakes are answered before the heavy work, for names that nobody has just the same
    let from = c.addr.ip();
    let (often, known) = (
        "Too many attempts to sign in",
        c.app.store.knows(&name, &id).then_some(&*id),
    );
    if let Some(n) = c.app.tries.wait(&name, from, known, tick()) {
        return wait(often, n);
    }
    // Counted only when it is this one's turn, so that "busy" is not taken for a wrong password
    let place = match turn().await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let count = match c.app.tries.begin(&name, from, known, tick()) {
        Ok(x) => x,
        Err(n) => return wait(often, n),
    };
    let (app, n) = (c.app.clone(), name.clone());
    let Some(user) = work(place, move || {
        let u = app.store.check(&n, &pw);
        if u.is_some() {
            app.tries.right(count)
        }
        u
    })
    .await
    else {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let Some(mut u) = user else {
        let who: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
        c.app.store.note(
            "AuthenticationFailed",
            &format!("Failed login attempt from {who}"),
            &format!("IP address: {}", c.addr.ip().to_canonical()),
            NOBODY,
            "Error",
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        return unauthorized();
    };
    // Said only to somebody who knows the password. This is the one reason for this answer here.
    if u.waiting != 0 {
        return reply(
            StatusCode::FORBIDDEN,
            "text/plain",
            "Your account is waiting for approval by an administrator.",
        );
    }
    let s = c.app.store.sign_in(&mut u, &device, &id, &client, &version);
    {
        let known: HashSet<_> = c
            .app
            .store
            .sessions()
            .into_iter()
            .map(|s| s.token)
            .collect();
        c.app.live.write().unwrap().retain(|t, _| known.contains(t));
    }
    c.app
        .live
        .write()
        .unwrap()
        .entry(s.token.clone())
        .or_default()
        .address = c.addr.ip().to_canonical().to_string();
    c.app.store.note(
        "SessionStarted",
        &format!("{} is online from {device}", u.name),
        &format!("IP address: {}", c.addr.ip().to_canonical()),
        &u.id,
        "Information",
    );
    c.app.tell("Sessions", Value::Null);
    ok(json!({
        "User": dto::user(c.app, &u),
        "SessionInfo": dto::session(c.app, &c.app.library_of(&u), &s),
        "AccessToken": s.token,
        "ServerId": c.app.store.server_id,
    }))
}

/// Lets somebody in who waits, with the folders in the request, or turns them away. An empty
/// reason: nobody waits under this id.
pub(super) fn decide(c: &Ctx, yes: bool, id: &str, by: &str) -> Result<(), String> {
    let store = &c.app.store;
    let u = store.waiting().into_iter().find(|u| u.id == id).ok_or("")?;
    if yes {
        if c.body["EnableAllFolders"].as_bool().is_none() {
            return Err("Choose the folders for this person.".into());
        }
        store
            .approve(id, c.app.folders_in(&c.body, Some(vec![]))?)
            .map_err(|_| "")?;
    } else {
        store.refuse(id).map_err(|_| "")?
    }
    store.note(
        if yes { "UserCreated" } else { "UserDeleted" },
        &format!(
            "{by} {} {} ({})",
            if yes { "let in" } else { "turned away" },
            u.name,
            u.username
        ),
        "",
        id,
        "Information",
    );
    Ok(())
}

/// Whether these user rights ask for a restriction that this server does not enforce
pub(super) fn limits(p: &Value) -> bool {
    let is = |k: &str, v: bool| p[k].as_bool() == Some(v);
    let any = |k: &str| p[k].as_array().is_some_and(|a| !a.is_empty());
    is("IsDisabled", true)
        || [
            "EnableAllDevices",
            "EnableMediaPlayback",
            "EnableRemoteAccess",
            "EnableContentDownloading",
            "EnableUserPreferenceAccess",
        ]
        .iter()
        .any(|k| is(k, false))
        || [
            "BlockedTags",
            "AllowedTags",
            "AccessSchedules",
            "BlockUnratedItems",
            "BlockedMediaFolders",
        ]
        .iter()
        .any(|k| any(k))
        || p["MaxParentalRating"].as_i64().is_some()
        || [
            "MaxActiveSessions",
            "RemoteClientBitrateLimit",
            "LoginAttemptsBeforeLockout",
        ]
        .iter()
        .any(|k| p[k].as_i64().unwrap_or(0) > 0)
}
