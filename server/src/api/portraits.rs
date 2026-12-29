//! The pictures people give themselves: sending one, removing it and fetching it.
use super::signed::Signed;
use super::{no, Ctx, Out};
use crate::http::{done, empty, invalid, missing, reply, send_file, Send};
use crate::portraits::{kind, MOST};
use crate::util::{from_base64, log, norm_id};
use crate::App;
use axum::http::{header, StatusCode};
use axum::response::Response;

fn refused(why: &'static str) -> Response {
    reply(StatusCode::BAD_REQUEST, "text/plain", why)
}

/// Keeps the picture that was sent for `r.user`: the sender, or whoever an administrator named.
/// Only those two get this far (see `Signed::new`).
pub(super) async fn upload(r: &Signed<'_>) -> Out {
    let declared = r.c.parts.headers.get(header::CONTENT_TYPE);
    if !declared
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("image/"))
    {
        return no(refused("Incorrect ContentType."));
    }
    // Decoding and writing take a while, so they happen outside the threads that answer requests
    let (app, user, sent) = (r.c.app.clone(), r.user.id.clone(), r.c.sent.clone());
    tokio::task::spawn_blocking(move || keep(&app, &user, &sent))
        .await
        .map_err(|_| Some(empty(StatusCode::INTERNAL_SERVER_ERROR)))?
}

/// Reads the base64 text of a picture and, if it is a picture, keeps it as that of `user`
fn keep(app: &App, user: &str, sent: &[u8]) -> Out {
    let Some(picture) = from_base64(sent) else {
        return no(refused("The picture is not base64 text."));
    };
    if picture.len() > MOST {
        return no(reply(
            StatusCode::PAYLOAD_TOO_LARGE,
            "text/plain",
            "The picture is larger than 5 MB.",
        ));
    }
    let Some(ending) = kind(&picture) else {
        return no(refused(
            "Only JPEG, PNG, WebP and GIF pictures can be used.",
        ));
    };
    match app.store.set_portrait(user, ending, &picture) {
        Ok(true) => Ok(done()),
        Ok(false) => no(missing()),
        Err(x) => {
            log(format!("could not save a user's picture: {x}"));
            no(reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                "text/plain",
                "The picture could not be saved.",
            ))
        }
    }
}

/// Removes the picture of `r.user`. Having none is no mistake.
pub(super) fn remove(r: &Signed) -> Out {
    match r.c.app.store.remove_portrait(&r.user.id) {
        Ok(()) => Ok(done()),
        Err(x) => {
            log(format!("could not delete a user's picture: {x}"));
            no(reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                "text/plain",
                "The picture could not be deleted.",
            ))
        }
    }
}

/// Somebody's picture. No sign-in is asked for, as with Jellyfin: a picture element cannot bring
/// one.
pub(super) async fn picture(c: &Ctx<'_>) -> Response {
    let user = match c.q.get("userid") {
        Some(u) => match norm_id(u) {
            Some(id) => id,
            None => return invalid("userId", u),
        },
        None => match &c.me {
            Some(me) => me.user.id.clone(),
            None => return invalid("userId", ""),
        },
    };
    // Somebody who waits, and somebody who does not exist, have no picture
    let found = c.app.store.user(&user);
    let Some(p) = found.and_then(|u| c.app.store.portrait(&u.id)) else {
        return missing();
    };
    // As for the pictures of films: an address that names the tag never changes
    let cache = if c.q.get("tag") == Some(&p.tag) {
        "private, max-age=31536000, immutable"
    } else {
        "private, max-age=3600"
    };
    send_file(
        &p.path,
        Send {
            method: &c.parts.method,
            headers: &c.parts.headers,
            cache,
            kind: None,
            download: None,
            still: None,
        },
    )
    .await
}
