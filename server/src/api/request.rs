//! From a request to a route table: reads the address, finds out who asks, takes in the body, and
//! hands all of that to the tables in api.rs.
use super::files::{live_piece, media_file, pack_piece};
use super::tickets::{known_again, old_tickets, ticket_in, ticket_opens};
use super::web::web;
use super::work::too_many;
use super::{module, open, signed_in, Caller, Ctx};
use crate::http::{auth_parts, done, empty, invalid, missing, unauthorized, Query};
use crate::util::{log, norm_id, tick};
use crate::App;
use axum::body::Body;
use axum::extract::FromRequestParts;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::request::Parts;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Semaphore;

/// The most that is read of a picture sent as base64 text: enough for `portraits::MOST`
const MOST_UPLOAD: usize = 7 << 20;
/// The largest piece of a converted film that the phone app may hand over. The most it is asked to
/// make is about 1 MB of picture and sound a piece, so this leaves much room.
const MOST_PIECE: usize = 16 << 20;

pub async fn handle(
    State(app): State<Arc<App>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
) -> Response {
    let (mut parts, body) = req.into_parts();
    let addr = app.visitor(addr, &parts.headers);
    if !parts.uri.path().starts_with("/_module") {
        crate::metrics::asked()
    }
    let mut r = if parts.method == Method::OPTIONS {
        done()
    } else {
        route(&app, &mut parts, body, addr).await
    };
    let h = r.headers_mut();
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    // Apps that are websites on other addresses may call the API, as with Jellyfin. Sign-in is by
    // token, never by cookie, so this gives nothing away. It does not hold for making accounts and
    // for the program on this device: no website elsewhere has business there.
    let own = own_only(parts.uri.path());
    let origin = if own {
        None
    } else {
        app.origin(parts.headers.get(header::ORIGIN))
    };
    if !own && origin.as_ref().is_none_or(|o| o != "*") {
        h.append(header::VARY, HeaderValue::from_static("origin"));
    }
    if let Some(o) = origin {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, o);
    }
    if parts.method == Method::OPTIONS && h.contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN) {
        const SENT: &str = "authorization, content-type, range, x-emby-token, \
            x-emby-authorization, x-mediabrowser-token";
        h.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(SENT),
        );
        h.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, POST, DELETE, HEAD, OPTIONS"),
        );
        h.insert(
            header::ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static("86400"),
        );
    }
    r
}

/// Addresses that only this server's own pages and the program that runs it may use
pub(super) fn own_only(path: &str) -> bool {
    let p = percent_encoding::percent_decode_str(path)
        .decode_utf8_lossy()
        .to_lowercase();
    let s: Vec<_> = p
        .split('/')
        .filter(|s| !s.is_empty() && !matches!(*s, "emby" | "mediabrowser"))
        .take(2)
        .collect();
    matches!(
        s[..],
        ["_module", ..] | ["crabaret", "setup" | "signup" | "start"]
    )
}

pub(super) async fn route(
    app: &Arc<App>,
    parts: &mut Parts,
    body: Body,
    addr: SocketAddr,
) -> Response {
    let raw: Vec<String> = parts
        .uri
        .path()
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| {
            percent_encoding::percent_decode_str(s)
                .decode_utf8_lossy()
                .into_owned()
        })
        .collect();
    let mut low: Vec<String> = raw.iter().map(|s| s.to_lowercase()).collect();
    let mut raw = raw;
    if low.first().is_none_or(|f| f == "web") {
        return web(app, parts, &raw).await;
    }
    if low.len() > 1 && (low[0] == "emby" || low[0] == "mediabrowser") {
        low.remove(0);
        raw.remove(0);
    }
    let mut q = Query::parse(parts.uri.query().unwrap_or(""));
    // Older addresses put the user in the path: /Users/{id}/Items/... is /Items/...?userId={id}
    if low.len() > 2 && low[0] == "users" {
        let to: Option<&[&str]> = match (low[2].as_str(), low.get(3).map(String::as_str)) {
            ("views", None) => Some(&["userviews"]),
            ("items", Some("resume")) => Some(&["useritems", "resume"]),
            ("items", _) => Some(&["items"]),
            ("playeditems", _) => Some(&["userplayeditems"]),
            ("favoriteitems", _) => Some(&["userfavoriteitems"]),
            // /Users/{id}/Images/{type} is the picture of that user
            ("images", Some(_)) => Some(&["userimage"]),
            _ => None,
        };
        if let Some(to) = to {
            q.set("userid", raw[1].clone());
            let skip = if to.len() == 2 { 4 } else { 3 };
            low.splice(..skip, to.iter().map(|s| s.to_string()));
            raw.splice(..skip, to.iter().map(|s| s.to_string()));
        }
    }
    let auth = auth_parts(&parts.headers);
    let head = |k: &str| {
        parts
            .headers
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(String::from)
    };
    let token = auth
        .get("token")
        .cloned()
        .or_else(|| head("x-emby-token"))
        .or_else(|| head("x-mediabrowser-token"))
        .or_else(|| q.get("apikey").or(q.get("api_key")).map(String::from))
        .unwrap_or_default();
    let visit = parts.extensions.get::<crate::connections::Visit>().cloned();
    old_tickets(app);
    if low[0] == "videos" {
        if let Some(id) = low.get(1).and_then(|i| norm_id(i)) {
            let t = if low.len() > 4 && matches!(low[2].as_str(), "pack" | "live") {
                Some(raw[3].as_str())
            } else {
                q.get("playsessionid")
            };
            if let Some(t) = t {
                known_again(app, t, &id)
            }
        }
    }
    let caller = || {
        app.store.session(&token).and_then(|s| {
            Some(Caller {
                user: app.store.user(&s.user)?,
                session: s,
            })
        })
    };
    let me = caller();
    if me.is_some() {
        app.store.touch(&token);
        app.store.refresh(&token, &auth)
    }
    if low[0] == "socket" {
        let Some(me) = me else { return unauthorized() };
        let up = match axum::extract::ws::WebSocketUpgrade::from_request_parts(parts, &()).await {
            Ok(u) => u,
            Err(_) => return empty(StatusCode::BAD_REQUEST),
        };
        if visit.is_some_and(|v| !v.socket(&me.user.id)) {
            return too_many("Too many connections at once.", 60);
        }
        let app = app.clone();
        return up
            .max_message_size(1 << 20)
            .on_upgrade(move |s| crate::socket::run(app, me, s));
    }
    let method = if parts.method == Method::HEAD {
        "GET".to_string()
    } else {
        parts.method.to_string()
    };
    let seg: Vec<&str> = low.iter().map(String::as_str).collect();
    // A ticket counts for the person who got it, and for nobody else
    let (who, by) = match ticket_in(&seg, &raw, &q, tick()) {
        Some(t) if me.is_none() || matches!(seg[..], ["videos", _, "pack" | "live", ..]) => t,
        _ => me
            .as_ref()
            .map(|m| (m.user.id.clone(), token.clone()))
            .unwrap_or_default(),
    };
    // A picture for a user comes as base64 text: larger than other bodies, and not JSON
    let upload = method == "POST" && seg[0] == "userimage";
    if upload && me.is_none() {
        return unauthorized();
    }
    // The phone app hands over a piece of a converted film as it is: large, and not JSON. Who it is
    // is checked before any of it is read.
    let piece = method == "POST" && matches!(seg[..], ["_module", "live", _, _]);
    if piece && !module::allowed(app, parts, addr) {
        return missing();
    }
    // The turn comes before the body, so that those who wait hold no memory
    if let Some(v) = visit.filter(|_| !who.is_empty()) {
        if !v.known(&who).await {
            return too_many("Too many requests at once.", 1);
        }
    }
    // Only a few pictures are taken in at once: each is large
    let _room = if upload {
        static FEW: Semaphore = Semaphore::const_new(2);
        match tokio::time::timeout(Duration::from_secs(10), FEW.acquire()).await {
            Ok(Ok(place)) => Some(place),
            _ => return too_many("Too many pictures are being sent at once.", 5),
        }
    } else {
        None
    };
    // What strangers may send is small, and it has to arrive in time
    let most = if upload {
        MOST_UPLOAD
    } else if piece {
        MOST_PIECE
    } else if me.is_some() || !app.config().media_sign_in && low[0] == "videos" {
        2 << 20
    } else {
        64 << 10
    };
    let bytes =
        match tokio::time::timeout(Duration::from_secs(30), axum::body::to_bytes(body, most)).await
        {
            Ok(Ok(b)) => b,
            Ok(Err(_)) => return empty(StatusCode::PAYLOAD_TOO_LARGE),
            Err(_) => return empty(StatusCode::REQUEST_TIMEOUT),
        };
    let (bytes, sent) = if upload || piece {
        (Bytes::new(), bytes)
    } else {
        (bytes, Bytes::new())
    };
    let body = if bytes.is_empty() {
        Value::Null
    } else {
        match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(_) if parts.method == Method::GET => Value::Null,
            Err(_) => return invalid("body", ""),
        }
    };
    // The sign-in or a right may have ended while this one waited or its body was on the way
    if !by.is_empty() && app.store.session(&by).is_none() {
        return unauthorized();
    }
    let me = me.and_then(|_| caller());
    // Without a sign-in a picture is shown to the person for whom its address was made
    let who = if !who.is_empty() || !matches!(seg[..], ["items", _, "images", ..]) {
        who
    } else {
        q.get("tag")
            .and_then(|t| app.from_tag(t))
            .map_or(who, |u| u.id)
    };
    let Some(l) = app.library_for(&who) else {
        return unauthorized();
    };
    let c = Ctx {
        app,
        l,
        who,
        parts,
        q,
        body,
        sent,
        addr,
        me,
        token,
        by,
    };
    if seg[0] == "_module" {
        return module(&c, &method, &seg[1..], &raw[1..]).await;
    }
    if let Some(r) = open(&c, &method, &seg, &auth).await {
        return r;
    }
    if let ["videos", id, "pack", _, _, ..] = seg[..] {
        return pack_piece(&c, &method, id, &raw).await;
    }
    if let ["videos", id, "live", _, _] = seg[..] {
        return live_piece(&c, &method, id, &raw).await;
    }
    if c.me.is_none() {
        // An open media door, when the owner has chosen it
        let media = matches!(seg[..], ["videos", _, "stream" | "subtitles", ..])
            || matches!(seg[..], ["videos", _, s, ..] if s.starts_with("stream."))
            || matches!(seg[..], ["videos", _, _, "subtitles", ..]);
        // Players outside the app cannot sign in, but bring the ticket that a signed-in app was
        // given for this film
        let ticket =
            c.q.get("playsessionid")
                .is_some_and(|t| ticket_opens(&seg, t, tick()));
        if !ticket && !(media && !app.config().media_sign_in) {
            return unauthorized();
        }
        return media_file(&c, &seg).await.unwrap_or_else(missing);
    }
    if let Some(r) = media_file(&c, &seg).await {
        return r;
    }
    match signed_in(&c, &method, &seg, &raw).await {
        Ok(r) => r,
        Err(Some(r)) => r,
        Err(None) => {
            log(format!(
                "not supported: {} /{}",
                method,
                seg.iter()
                    .map(|s| if norm_id(s).is_some() { "{id}" } else { s })
                    .collect::<Vec<_>>()
                    .join("/")
            ));
            missing()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accounts_are_made_from_our_own_pages_only() {
        for p in [
            "/Crabaret/SetUp",
            "/crabaret//signup",
            "/emby/Crabaret/SignUp",
            "/%5fmodule/users",
            "/Crabaret/Start/x",
        ] {
            assert!(own_only(p), "{p}")
        }
        for p in [
            "/Users/AuthenticateByName",
            "/Crabaret/Welcome",
            "/Crabaret/Version",
            "/Items",
            "/",
        ] {
            assert!(!own_only(p), "{p}")
        }
    }
}
