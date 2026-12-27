//! What a user has watched, how far, and what they marked as a favourite.
use super::signed::Signed;
use super::Out;
use crate::http::ok;
use crate::library::{Item, Library};
use crate::util::{now, parse_date};
use crate::{dto, App};
use axum::response::Response;
use serde_json::json;

// Handlers: each answers one line of the route table in api.rs

/// Marks as watched (`on`) or not. For a series or season: all its episodes.
pub(super) fn played(r: &Signed, id: &str, on: bool) -> Out {
    let (l, user) = (&r.l, &r.user);
    let store = &r.c.app.store;
    let i = r.find(id)?;
    let when =
        r.c.q
            .get("dateplayed")
            .and_then(parse_date)
            .unwrap_or_else(now);
    let all: Vec<&Item> = if i.kind.folder() {
        l.descendants(&i.id)
            .into_iter()
            .filter(|x| !x.kind.folder())
            .collect()
    } else {
        vec![i]
    };
    for x in all {
        let mut d = store.data(&user.id, &x.id);
        d.played = on;
        d.position = 0;
        if on {
            d.count = d.count.max(1);
            d.last_played = when
        } else {
            d.count = 0;
            d.last_played = 0
        }
        store.set_data(&user.id, &x.id, d, true)
    }
    Ok(changed(r.c.app, l, &user.id, i))
}

pub(super) fn favorite(r: &Signed, id: &str, on: bool) -> Out {
    let (user, store) = (&r.user, &r.c.app.store);
    let i = r.find(id)?;
    let mut d = store.data(&user.id, &i.id);
    d.favorite = on;
    store.set_data(&user.id, &i.id, d, true);
    Ok(changed(r.c.app, &r.l, &user.id, i))
}

pub(super) fn get(r: &Signed, id: &str) -> Out {
    Ok(ok(dto::user_data(&r.l, &r.data, r.find(id)?)))
}

/// Changes what is named in the body, and leaves the rest
pub(super) fn update(r: &Signed, id: &str) -> Out {
    let (c, user) = (r.c, &r.user);
    let store = &c.app.store;
    let i = r.find(id)?;
    let mut d = store.data(&user.id, &i.id);
    if let Some(v) = c.body["PlaybackPositionTicks"].as_i64() {
        d.position = v.max(0)
    }
    if let Some(v) = c.body["Played"].as_bool() {
        d.played = v
    }
    if let Some(v) = c.body["IsFavorite"].as_bool() {
        d.favorite = v
    }
    if let Some(v) = c.body["PlayCount"].as_i64() {
        d.count = v.max(0)
    }
    if let Some(v) = r.text("LastPlayedDate").and_then(|v| parse_date(&v)) {
        d.last_played = v
    }
    store.set_data(&user.id, &i.id, d, true);
    Ok(changed(c.app, &r.l, &user.id, i))
}

pub(super) fn changed(app: &App, l: &Library, user: &str, i: &Item) -> Response {
    let d = dto::user_data(l, &app.store.all_data(user), i);
    app.tell(
        "UserDataChanged",
        json!({ "UserId": user, "UserDataList": [d] }),
    );
    ok(d)
}
