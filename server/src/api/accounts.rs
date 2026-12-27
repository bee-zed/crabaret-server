//! Users and sign-in: who may come in, new accounts, and what an administrator decides about people.
use super::work::{heavy, turn, wait, work};
use super::{Ctx, NOBODY};
use crate::http::{empty, ok, reply, unauthorized};
use crate::joining::{Door, Form, No, What};
use crate::util::tick;
use crate::{dto, joining};
use axum::http::{header, StatusCode};
use axum::response::Response;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::time::Duration;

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
            ok(
                json!({ "Id": u.id, "Username": u.username, "Name": u.name, "IsAdministrator": u.admin, "Waiting": u.waiting != 0 }),
            )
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
    ok(
        json!({ "User": dto::user(c.app, &u), "SessionInfo": dto::session(c.app, &c.app.library_of(&u), &s), "AccessToken": s.token, "ServerId": c.app.store.server_id }),
    )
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
