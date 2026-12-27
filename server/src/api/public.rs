//! What anyone may ask for without signing in, apart from signing in itself (accounts.rs).
//! The route table for these is `open` in api.rs.
use super::work::work;
use super::Ctx;
use crate::http::{empty, missing, ok, reply};
use crate::joining::Door;
use crate::util::{iso, now};
use crate::{dto, joining};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use serde_json::json;
use tokio::sync::Semaphore;

// Handlers: each answers one line of the route table in api.rs

/// What an app reads first, to learn what kind of server this is
pub(super) fn info(c: &Ctx) -> Response {
    let host = c.parts.headers.get(header::HOST);
    ok(dto::public_info(
        c.app,
        host.and_then(|h| h.to_str().ok()).unwrap_or(""),
    ))
}

pub(super) fn time() -> Response {
    ok(json!({ "RequestReceptionTime": iso(now()), "ResponseTransmissionTime": iso(now()) }))
}

/// A poster shown while somebody looks for the right title. None: the request is answered
/// elsewhere.
pub(super) async fn found_picture(c: &Ctx<'_>) -> Option<Response> {
    static FEW: Semaphore = Semaphore::const_new(3);
    let (a, n) = (
        c.app.clone(),
        c.parts
            .uri
            .path()
            .rsplit('/')
            .next()
            .unwrap_or("")
            .to_string(),
    );
    let fetched = work(FEW.acquire().await.ok()?, move || {
        crate::details::preview(&a, &n)
    })
    .await;
    Some(match fetched {
        Some(Some((k, b))) => {
            let mut r = reply(StatusCode::OK, k, b);
            r.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, max-age=86400"),
            );
            r
        }
        _ => missing(),
    })
}

/// What the sign-in page may offer: a first account, sign-up
pub(super) fn welcome(c: &Ctx) -> Response {
    let here = joining::here(c.app, c.addr.ip(), &c.parts.headers);
    ok(Door::of(c.app, c.addr.ip(), here).welcome())
}

/// The address the program on this computer opens in the browser: it leaves a cookie that allows
/// making the first administrator
pub(super) fn start(c: &Ctx, key: &str) -> Response {
    let mut r = empty(StatusCode::FOUND);
    r.headers_mut()
        .insert(header::LOCATION, HeaderValue::from_static("/web/"));
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(v) =
        joining::pass(c.app, c.addr.ip(), key).and_then(|v| HeaderValue::from_str(&v).ok())
    {
        r.headers_mut().insert(header::SET_COOKIE, v);
    }
    r
}
