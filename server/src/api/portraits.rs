//! The pictures people give themselves: sending one, removing it and fetching it.
use super::signed::Signed;
use super::{no, Ctx, Out};
use crate::http::{done, invalid, missing, reply, send_file, Send};
use crate::portraits::{kind, MOST};
use crate::util::{from_base64, log, norm_id};
use axum::http::{header, StatusCode};
use axum::response::Response;

/// Keeps the picture that was sent for `r.user`: the sender, or whoever an administrator named.
/// Only those two get this far (see `Signed::new`).
pub(super) fn upload(r: &Signed) -> Out {
    let refused = |why: &'static str| reply(StatusCode::BAD_REQUEST, "text/plain", why);
    let declared = r.c.parts.headers.get(header::CONTENT_TYPE);
    if !declared
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.to_ascii_lowercase().starts_with("image/"))
    {
        return no(refused("Incorrect ContentType."));
    }
    let Some(picture) = from_base64(&r.c.sent) else {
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
    match r.c.app.store.set_portrait(&r.user.id, ending, &picture) {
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
