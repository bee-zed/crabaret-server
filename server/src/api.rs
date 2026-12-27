//! The Jellyfin API, as far as this server implements it. Every address is handled here, so what is
//! missing is logged by name.
use crate::{
    access::Seen,
    brand,
    dto::{self, Want},
    http::*,
    joining::{self, Door, Form, No, What},
    library::*,
    pack,
    platform::{self, memory},
    playback, prepare,
    probe::Track,
    query,
    store::*,
    subtitles,
    util::*,
    App,
};
use axum::{
    body::Body,
    extract::{ConnectInfo, FromRequestParts, Request, State},
    http::{header, request::Parts, HeaderValue, Method, StatusCode},
    response::Response,
};
use serde_json::{json, Map, Value};
use std::{collections::HashSet, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Semaphore;

pub const SCAN_TASK: &str = "7738148ffcd07979c7ceb148e06b3aed";
pub const NOBODY: &str = "00000000000000000000000000000000";
/// The signed-in user behind a request
pub struct Caller {
    pub user: User,
    pub session: Session,
}
/// `l`: the library as the person behind the request sees it, and `who` that is (nothing without a
/// sign-in). No route looks anywhere else.
struct Ctx<'a> {
    app: &'a Arc<App>,
    l: Seen,
    who: String,
    parts: &'a Parts,
    q: Query,
    body: Value,
    addr: SocketAddr,
    me: Option<Caller>,
    token: String,
    /** the sign-in that a film being sent hangs on: the one behind the ticket, or their own */
    by: String,
}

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
        h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("authorization, content-type, range, x-emby-token, x-emby-authorization, x-mediabrowser-token"));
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
fn own_only(path: &str) -> bool {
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
async fn route(app: &Arc<App>, parts: &mut Parts, body: Body, addr: SocketAddr) -> Response {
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
    if low.first().map_or(true, |f| f == "web") {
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
        app.store.touch(&token)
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
    // The turn comes before the body, so that those who wait hold no memory
    if let Some(v) = visit.filter(|_| !who.is_empty()) {
        if !v.known(&who).await {
            return too_many("Too many requests at once.", 1);
        }
    }
    // What strangers may send is small, and it has to arrive in time
    let most = if me.is_some() || !app.config().media_sign_in && low[0] == "videos" {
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
        let film = norm_id(id).filter(|i| ticket_fits(&raw[3], i, tick()));
        return match film.and_then(|i| c.l.get(&i).cloned()) {
            Some(i) if method == "GET" => pack_file(&c, &i, &raw[4..].join("/")).await,
            _ => unauthorized(),
        };
    }
    if let ["videos", id, "live", _, _] = seg[..] {
        if method != "GET"
            || !norm_id(id)
                .is_some_and(|i| ticket_fits(&raw[3], &i, tick()) && c.l.get(&i).is_some())
        {
            return unauthorized();
        }
        return match crate::live::get(app, &raw[3], &raw[4]).await {
            crate::live::Answer::List(t) => {
                reply(StatusCode::OK, "application/vnd.apple.mpegurl", t)
            }
            crate::live::Answer::File(p) => {
                send_file(
                    &p,
                    Send {
                        method: &c.parts.method,
                        headers: &c.parts.headers,
                        cache: "no-store",
                        kind: Some("video/mp4"),
                        download: None,
                        still: None,
                    },
                )
                .await
            }
            crate::live::Answer::Missing => missing(),
            crate::live::Answer::Late => empty(StatusCode::SERVICE_UNAVAILABLE),
            crate::live::Answer::Broken => empty(StatusCode::INTERNAL_SERVER_ERROR),
        };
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
        return media_file(&c, &seg, &raw).await.unwrap_or_else(missing);
    }
    if let Some(r) = media_file(&c, &seg, &raw).await {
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

async fn web(app: &App, parts: &Parts, raw: &[String]) -> Response {
    let Some(root) = &app.web else {
        return missing();
    };
    if raw.is_empty() || (raw.len() == 1 && !parts.uri.path().ends_with('/')) {
        let mut r = empty(StatusCode::FOUND);
        r.headers_mut()
            .insert(header::LOCATION, HeaderValue::from_static("/web/"));
        return r;
    }
    if raw[1..]
        .iter()
        .any(|s| s.starts_with('.') || s.contains(['/', '\\', '\0']) || platform::odd_name(s))
    {
        return missing();
    }
    let rel = if raw.len() == 1 {
        "index.html".into()
    } else {
        raw[1..].join("/")
    };
    let path = root.join(&rel);
    let hashed = rel.ends_with(".chunk.js") || rel.ends_with(".css") || rel.ends_with(".woff2");
    let cache = if hashed {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let gz = PathBuf::from(format!("{}.gz", path.display()));
    let takes = parts
        .headers
        .get(header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("gzip"));
    // The phone app carries only the compressed copies
    let small = tokio::fs::metadata(&gz).await.is_ok()
        && (takes || tokio::fs::metadata(&path).await.is_err());
    let mut r = send_file(
        if small { &gz } else { &path },
        Send {
            method: &parts.method,
            headers: &parts.headers,
            cache,
            kind: Some(mime(&path)),
            download: None,
            still: None,
        },
    )
    .await;
    if small {
        r.headers_mut()
            .insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
        r.headers_mut()
            .insert(header::VARY, HeaderValue::from_static("accept-encoding"));
    }
    // Pages: what may run in them, and that no other website can show them inside its own to trick
    // somebody into pressing something
    if rel.ends_with(".html") {
        r.headers_mut().insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(MAY),
        );
        r.headers_mut().insert(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("SAMEORIGIN"),
        );
    }
    r
}
/// Scripts come from here, and from Google for casting. The look (style sheets, fonts) may also
/// come from https addresses: themes made for Jellyfin are loaded that way, by a person's own CSS.
/// Pictures, films and connections may lead elsewhere, because the web app can use other servers
/// too.
const MAY: &str = "default-src 'self'; script-src 'self' blob: 'wasm-unsafe-eval' https://www.gstatic.com https://www.youtube.com; style-src 'self' 'unsafe-inline' https:; font-src 'self' data: https:; img-src * data: blob:; media-src * data: blob:; connect-src * data: blob:; worker-src 'self' blob:; frame-src 'self' https://www.youtube.com; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'self'";

/// What anyone may ask for without signing in
async fn open(
    c: &Ctx<'_>,
    m: &str,
    s: &[&str],
    auth: &std::collections::HashMap<String, String>,
) -> Option<Response> {
    let host = c
        .parts
        .headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    Some(match (m, s) {
        ("GET", ["system", "info", "public"]) => ok(dto::public_info(c.app, host)),
        ("GET" | "POST", ["system", "ping"]) => ok(brand::PROTOCOL_PRODUCT.into()),
        ("GET", ["health"]) => reply(StatusCode::OK, "text/plain", "Healthy"),
        ("GET", ["quickconnect", "enabled"]) => ok(false.into()),
        // Names stay private: the sign-in page asks for one
        ("GET", ["users", "public"]) => ok(json!([])),
        ("GET", ["branding", "configuration"]) => ok(json!({ "SplashscreenEnabled": false })),
        ("GET", ["branding", "css" | "css.css"]) => reply(StatusCode::OK, "text/css", ""),
        ("GET", ["getutctime"]) => ok(
            json!({ "RequestReceptionTime": iso(now()), "ResponseTransmissionTime": iso(now()) }),
        ),
        // Pictures cannot bring a sign-in; the address is sealed instead
        ("GET", ["crabaret", "found", _]) => {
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
            match work(FEW.acquire().await.ok()?, move || {
                crate::details::preview(&a, &n)
            })
            .await
            {
                Some(Some((k, b))) => {
                    let mut r = reply(StatusCode::OK, k, b);
                    r.headers_mut().insert(
                        header::CACHE_CONTROL,
                        HeaderValue::from_static("private, max-age=86400"),
                    );
                    r
                }
                _ => missing(),
            }
        }
        ("GET", ["crabaret", "welcome"]) => ok(Door::of(
            c.app,
            c.addr.ip(),
            joining::here(c.app, c.addr.ip(), &c.parts.headers),
        )
        .welcome()),
        // An app looks here first, to know whether it and this server fit together
        ("GET", ["crabaret", "version"]) => ok(brand::version()),
        ("GET", ["crabaret", "start", key]) => {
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
        ("POST", ["crabaret", "setup"]) => join(c, What::SetUp).await,
        ("POST", ["crabaret", "signup"]) => join(c, What::SignUp).await,
        ("POST", ["users", "authenticatebyname"]) => sign_in(c, auth).await,
        ("GET", ["items", id, "images", kind]) | ("GET", ["items", id, "images", kind, _]) => {
            let i = norm_id(id).and_then(|i| c.l.get(&i));
            let x = i.and_then(|i| match *kind {
                "primary" => i.primary.as_ref(),
                "backdrop" => i.backdrop.as_ref(),
                "logo" => i.logo.as_ref(),
                "thumb" => i.thumb.as_ref(),
                _ => None,
            });
            let Some(x) = x else { return Some(missing()) };
            let cache = if c
                .q
                .get("tag")
                .is_some_and(|t| t.split('-').next() == Some(&x.tag))
            {
                "private, max-age=31536000, immutable"
            } else {
                "private, max-age=3600"
            };
            let Some(f) = opened(c.app, &x.path).await else {
                return Some(missing());
            };
            send_open(
                f,
                &x.path,
                Send {
                    method: &c.parts.method,
                    headers: &c.parts.headers,
                    cache,
                    kind: Some(mime(&x.path)),
                    download: None,
                    still: None,
                },
            )
            .await
        }
        _ => return None,
    })
}

fn too_many(t: impl Into<String>, seconds: i64) -> Response {
    let mut r = reply(StatusCode::TOO_MANY_REQUESTS, "text/plain", t.into());
    r.headers_mut().insert(header::RETRY_AFTER, seconds.into());
    r
}
type Place = tokio::sync::SemaphorePermit<'static>;
/// Work outside the threads that answer. It keeps its place until it is really done: whoever asked
/// for it may have hung up long before.
async fn work<T: std::marker::Send + 'static>(
    place: Place,
    f: impl FnOnce() -> T + std::marker::Send + 'static,
) -> Option<T> {
    tokio::task::spawn_blocking(move || {
        let _place = place;
        f()
    })
    .await
    .ok()
}
/// A place for the heavy work with passwords, which is done for two at a time. Err: so many wait
/// already that it is better to say so.
async fn turn() -> Result<Place, Response> {
    static TWO: Semaphore = Semaphore::const_new(2);
    let busy = || {
        too_many(
            "Many people are signing in just now. Try again in a moment.",
            5,
        )
    };
    match tokio::time::timeout(Duration::from_secs(10), TWO.acquire()).await {
        Ok(Ok(p)) => Ok(p),
        _ => Err(busy()),
    }
}
async fn heavy<T: std::marker::Send + 'static>(
    f: impl FnOnce() -> T + std::marker::Send + 'static,
) -> Result<T, Response> {
    work(turn().await?, f)
        .await
        .ok_or_else(|| empty(StatusCode::INTERNAL_SERVER_ERROR))
}
/// The answer to somebody who has to wait
fn wait(what: &str, n: i64) -> Response {
    too_many(
        format!("{what}. Try again in {}.", crate::tries::words(n)),
        n,
    )
}
/// An account without anybody signed in. The app then signs in as usual.
async fn join(c: &Ctx<'_>, what: What) -> Response {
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

async fn sign_in(c: &Ctx<'_>, auth: &std::collections::HashMap<String, String>) -> Response {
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

async fn media_file(c: &Ctx<'_>, s: &[&str], raw: &[String]) -> Option<Response> {
    let get = c.parts.method == Method::GET || c.parts.method == Method::HEAD;
    if !get {
        return None;
    }
    let l = &c.l;
    let (id, download) = match s {
        ["videos", id, x] if *x == "stream" || x.starts_with("stream.") => (id, false),
        ["items", id, "download"] => (id, true),
        ["items", id, "file"] => (id, false),
        ["videos", id, _, "subtitles", n, rest @ ..] if matches!(rest.len(), 1 | 2) => {
            let format = rest.last()?.strip_prefix("stream.")?.to_string();
            let i = norm_id(id).and_then(|i| l.get(&i));
            if let Some((i, n)) = i
                .zip(n.parse::<usize>().ok())
                .filter(|(i, n)| *n < i.probe.tracks.len())
            {
                // One film at a time is read through, and those who wait must not take the threads
                // that send files
                static FEW: Semaphore = Semaphore::const_new(2);
                let (app, i) = (c.app.clone(), i.clone());
                let (a, k) = (app.clone(), i.clone());
                // What was taken out before does not have to wait
                let ready = tokio::task::spawn_blocking(move || {
                    crate::embedded::kept(&a.dir, &k.id, &a.real(&k.path)?, n)
                })
                .await
                .ok()
                .flatten();
                let b = match ready {
                    Some(b) => Some(b),
                    None => work(FEW.acquire().await.ok()?, move || {
                        crate::embedded::get(
                            &app.dir,
                            &i.id,
                            &app.real(&i.path)?,
                            &i.probe.tracks,
                            n,
                        )
                    })
                    .await
                    .flatten(),
                };
                return Some(
                    b.and_then(|b| subtitles::write(&subtitles::read(&b), &format))
                        .map_or_else(missing, |(k, t)| reply(StatusCode::OK, k, t)),
                );
            }
            let sub = i.and_then(|i| {
                i.subs
                    .get(n.parse::<usize>().ok()?.checked_sub(i.probe.tracks.len())?)
            });
            let Some(sub) = sub else {
                return Some(missing());
            };
            let Some(b) = small(opened(c.app, &sub.path).await).await else {
                return Some(missing());
            };
            return Some(
                subtitles::write(&subtitles::read(&b), &format)
                    .map_or_else(missing, |(k, t)| reply(StatusCode::OK, k, t)),
            );
        }
        _ => return None,
    };
    let _ = raw;
    // mediaSourceId equals the item id here, because each item is one file
    let Some(i) = norm_id(id)
        .and_then(|i| l.get(&i))
        .filter(|i| !i.kind.folder())
    else {
        return Some(missing());
    };
    if pack::is_list(&i.path) {
        // One file cannot hold it. A player that asks for one is sent to the first list, with a
        // ticket for the pieces.
        if download {
            return Some(missing());
        }
        let t =
            c.q.get("playsessionid")
                .filter(|t| ticket_fits(t, &i.id, tick()))
                .map_or_else(|| new_ticket(&i.id, c), String::from);
        let mut r = empty(StatusCode::FOUND);
        r.headers_mut().insert(
            header::LOCATION,
            HeaderValue::from_str(&pack_address(c.app, i, &t, None)?).ok()?,
        );
        return Some(r);
    }
    let name = download.then(|| {
        i.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    let Some(f) = opened(c.app, &i.path).await else {
        return Some(missing());
    };
    Some(
        send_open(
            f,
            &i.path,
            Send {
                method: &c.parts.method,
                headers: &c.parts.headers,
                cache: "private, no-cache",
                kind: Some(mime(&i.path)),
                download: name,
                still: Some(c.app.still(&c.who, &c.by, &i.id)),
            },
        )
        .await,
    )
}

/// See `App::open`
async fn opened(app: &Arc<App>, p: &std::path::Path) -> Option<tokio::fs::File> {
    let (a, p) = (app.clone(), p.to_path_buf());
    tokio::task::spawn_blocking(move || a.open(&p))
        .await
        .ok()
        .flatten()
        .map(Into::into)
}
/// A text file as a whole, up to 10 MB
async fn small(f: Option<tokio::fs::File>) -> Option<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let (f, mut b) = (f?, vec![]);
    if !f.metadata().await.ok()?.is_file() {
        return None;
    }
    f.take((10 << 20) + 1).read_to_end(&mut b).await.ok()?;
    (b.len() <= 10 << 20).then_some(b)
}

type Out = Result<Response, Option<Response>>;
fn no<T>(r: Response) -> Result<T, Option<Response>> {
    Err(Some(r))
}

async fn signed_in(c: &Ctx<'_>, m: &str, s: &[&str], raw: &[String]) -> Out {
    let me = c.me.as_ref().unwrap();
    let (app, store) = (c.app, &c.app.store);
    let q = &c.q;
    let admin = || {
        if me.user.admin {
            Ok(())
        } else {
            no(forbidden())
        }
    };
    let text = |k: &str| c.body[k].as_str().map(String::from);
    // Someone else's data is for administrators only
    let user = match q.get("userid").filter(|u| *u != "me") {
        None => me.user.clone(),
        Some(u) => {
            let Some(id) = norm_id(u) else {
                return no(invalid("userId", u));
            };
            if id != me.user.id && !me.user.admin {
                return no(forbidden());
            }
            match store.user(&id) {
                Some(u) => u,
                None => return no(missing()),
            }
        }
    };
    // An administrator who asks for somebody else gets what that person sees
    let l = if user.id == me.user.id {
        c.l.clone()
    } else {
        app.library_of(&user)
    };
    let want = Want::some(q.list("fields"));
    let data = store.all_data(&user.id);
    let start = q.num("startindex").map_err(Some)?;
    let limit = q.num("limit").map_err(Some)?;
    let list = |v: Vec<&Item>| {
        let (v, n, st) = query::page(v, start, limit);
        ok(dto::page(
            v.into_iter()
                .map(|i| dto::item(app, &l, i, Some(&data), &want))
                .collect(),
            n,
            st,
        ))
    };
    let none = || ok(dto::page(vec![], 0, 0));
    let find = |id: &str| match norm_id(id) {
        Some(i) => l.get(&i).ok_or_else(|| Some(missing())),
        None => no(invalid("itemId", id)),
    };

    Ok(match (m, s) {
        // people
        ("GET", ["users"]) => { admin()?; ok(store.users().iter().map(|u| dto::user(app, u)).collect::<Vec<_>>().into()) }
        ("GET", ["users", "me"]) => ok(dto::user(app, &me.user)),
        ("GET", ["users", id]) => {
            let Some(id) = norm_id(id) else { return no(invalid("userId", id)) };
            if id != me.user.id { admin()? }
            ok(dto::user(app, &store.user(&id).ok_or_else(|| Some(missing()))?))
        }
        ("POST", ["users", "new"]) => {
            admin()?;
            let (a, name, p, mail) = (app.clone(), text("Name").unwrap_or_default(), text("Password").unwrap_or_default(), text("Email").unwrap_or_default());
            // Apps made for Jellyfin send one name only
            let n = text("Username").unwrap_or_else(|| name.clone());
            let folders = app.folders_in(&c.body["Policy"], None).map_err(|e| Some(reply(StatusCode::BAD_REQUEST, "text/plain", e)))?;
            match heavy(move || a.store.add_person([&n, &name, &mail, &p], folders)).await { Ok(Ok(u)) => ok(dto::user(app, &u)), Ok(Err(e)) => reply(StatusCode::BAD_REQUEST, "text/plain", e), Err(r) => r }
        }
        // Changes only what is sent. The username is somebody's identity, so only administrators
        // change it.
        ("POST", ["users"]) | ("POST", ["users", _]) if s.len() == 1 || norm_id(s[1]).is_some() => {
            let u = if s.len() == 2 { store.user(&norm_id(s[1]).unwrap_or_default()).ok_or_else(|| Some(missing()))? } else { user.clone() };
            if u.id != me.user.id { admin()? }
            let bad = |e: String| Some(reply(StatusCode::BAD_REQUEST, "text/plain", e));
            let username = match text("Username").filter(|n| *n != u.username) { Some(n) => { admin()?; Some(store.free_username(&n, Some(&u.id)).map_err(bad)?) } None => None };
            let name = text("Name").map(|n| crate::store::shown_name(&n)).transpose().map_err(bad)?;
            let email = text("Email").map(|m| crate::store::email_address(&m)).transpose().map_err(bad)?;
            store.edit(&u.id, |u, _| { if let Some(x) = username { u.username = x } if let Some(x) = name { u.name = x } if let Some(x) = email { u.email = x } Ok(()) }).map_err(bad)?;
            done()
        }
        ("DELETE", ["users", id]) => {
            admin()?;
            match store.delete_user(&norm_id(id).unwrap_or_default()) { Ok(()) => done(), Err(e) => reply(StatusCode::BAD_REQUEST, "text/plain", e) }
        }
        ("POST", ["users", "password"]) | ("POST", ["users", _, "password"]) => {
            let mut u = user.clone();
            if s.len() == 3 {
                let id = norm_id(s[1]).unwrap_or_default();
                if id != me.user.id { admin()? }
                u = store.user(&id).ok_or_else(|| Some(missing()))?;
            }
            let (new, old) = (text("NewPw").unwrap_or_default(), text("CurrentPw").unwrap_or_default());
            good_password(&new).map_err(|e| Some(reply(StatusCode::BAD_REQUEST, "text/plain", e)))?;
            // An administrator can set any password, so asking for the old one would protect
            // nothing
            let own = u.id == me.user.id && !me.user.admin;
            // Whoever holds a signed-in device could guess here as well. Counted for this sign-in
            // alone, so that nobody else is held up.
            let (from, often) = (c.addr.ip(), "Too many attempts");
            if let Some(n) = own.then(|| app.tries.wait("", from, Some(&c.token), tick())).flatten() { return no(wait(often, n)) }
            let place = turn().await.map_err(Some)?;
            let count = if own { Some(app.tries.begin("", from, Some(&c.token), tick()).map_err(|n| Some(wait(often, n)))?) } else { None };
            let (a, name) = (app.clone(), u.username.clone());
            let h = work(place, move || { if own && a.store.check(&name, &old).is_none() { return None } if let Some(x) = count { a.tries.right(x) } hash(&new).ok() }).await.ok_or_else(|| Some(empty(StatusCode::INTERNAL_SERVER_ERROR)))?;
            let Some(h) = h else { return no(reply(StatusCode::FORBIDDEN, "text/plain", "The current password is not right.")) };
            if store.edit(&u.id, |u, _| { u.hash = h; Ok(()) }).is_err() { return no(missing()) }
            store.end_sessions(&u.id, Some(&c.token));
            store.password_changed(&u);
            done()
        }
        // The web app names the person in the address
        ("POST", ["users", "configuration"]) | ("POST", ["users", _, "configuration"]) => {
            let id = if s.len() == 3 { norm_id(s[1]).unwrap_or_default() } else { user.id.clone() };
            if id != me.user.id { admin()? }
            if !c.body.is_object() { return no(invalid("body", "")) }
            if c.body.to_string().len() > PREF { return no(empty(StatusCode::PAYLOAD_TOO_LARGE)) }
            if store.edit(&id, |u, _| { u.config = c.body.clone(); Ok(()) }).is_err() { return no(missing()) }
            done()
        }
        ("POST", ["users", id, "policy"]) => {
            admin()?;
            let u = store.user(&norm_id(id).unwrap_or_default()).ok_or_else(|| Some(missing()))?;
            // A limit that is accepted but not kept would be worse than none
            if limits(&c.body) { return no(reply(StatusCode::BAD_REQUEST, "text/plain", "This server can limit users only to folders. Nothing was changed.")) }
            let r = store.edit(&u.id, |u, admins| {
                let a = c.body["IsAdministrator"].as_bool().unwrap_or(u.admin);
                if u.admin && !a && admins == 1 { return Err("There must be at least one administrator.".into()) }
                // Administrators see every folder. What was chosen for them before stays, for the
                // day they are none.
                if !a { u.folders = app.folders_in(&c.body, u.folders.take())? }
                u.admin = a;
                Ok(())
            });
            match r { Ok(_) => done(), Err(e) => reply(if e.starts_with("There must") { StatusCode::FORBIDDEN } else { StatusCode::BAD_REQUEST }, "text/plain", e) }
        }
        // people who wait for an administrator
        ("GET", ["crabaret", "waiting"]) => { admin()?; ok(store.waiting().iter().map(|u| json!({ "Id": u.id, "Username": u.username, "Name": u.name, "Email": u.email, "Since": iso(u.waiting) })).collect::<Vec<_>>().into()) }
        ("POST" | "DELETE", ["crabaret", "waiting", id]) => { admin()?; decide(c, m == "POST", &norm_id(id).unwrap_or_default(), &me.user.name).map_or_else(|e| if e.is_empty() { missing() } else { reply(StatusCode::BAD_REQUEST, "text/plain", e) }, |_| done()) }
        ("GET", ["userviews"]) => { let v: Vec<_> = l.views().collect(); let n = v.len(); ok(dto::page(v.into_iter().map(|i| dto::item(app, &l, i, Some(&data), &Want::all())).collect(), n, 0)) }
        ("GET", ["userviews", "groupingoptions"]) => ok(l.views().map(|v| json!({ "Name": v.name, "Id": v.id })).collect::<Vec<_>>().into()),
        ("GET", ["displaypreferences", _]) | ("POST", ["displaypreferences", _]) => {
            let client: String = q.get("client").unwrap_or("").chars().take(60).collect();
            let key = format!("{}:{}:{}", user.id, client, &raw[1].chars().take(100).collect::<String>());
            if m == "POST" { if !c.body.is_object() { return no(invalid("body", "")) } return Ok(if store.set_pref(&user.id, &key, &c.body) { done() } else { empty(StatusCode::PAYLOAD_TOO_LARGE) }) }
            let mut v = json!({ "SortBy": "SortName", "RememberIndexing": false, "PrimaryImageHeight": 250, "PrimaryImageWidth": 250, "CustomPrefs": {}, "ScrollDirection": "Horizontal", "ShowBackdrop": true, "RememberSorting": false, "SortOrder": "Ascending", "ShowSidebar": false });
            if let Some(Value::Object(o)) = store.pref(&key) { v.as_object_mut().unwrap().extend(o) }
            v["Id"] = dashed(&norm_id(&raw[1]).unwrap_or_else(|| md5_hex(&raw[1]))).into();
            v["Client"] = client.into();
            ok(v)
        }

        // browsing
        ("GET", ["items"]) => {
            let inc = q.list("includeitemtypes");
            // Asking only for kinds this server does not have
            if !inc.is_empty() && !inc.iter().any(|t| ["movie", "series", "season", "episode", "collectionfolder"].contains(&t.to_lowercase().as_str())) { return Ok(none()) }
            list(query::select(&l, &data, q))
        }
        ("GET", ["items", "counts"]) => {
            let n = |k| l.items().filter(|i| i.kind == k).count();
            let (a, b, e) = (n(Kind::Movie), n(Kind::Series), n(Kind::Episode));
            ok(json!({ "MovieCount": a, "SeriesCount": b, "EpisodeCount": e, "ArtistCount": 0, "ProgramCount": 0, "TrailerCount": 0, "SongCount": 0, "AlbumCount": 0, "MusicVideoCount": 0, "BoxSetCount": 0, "BookCount": 0, "AudioBookCount": 0, "ItemCount": a + b + e }))
        }
        ("GET", ["items", "latest"]) => {
            let parent = q.get("parentid").and_then(norm_id);
            let hide = q.flag("isplayed") == Some(false) || q.flag("isplayed").is_none() && user.config["HidePlayedInLatest"].as_bool().unwrap_or(true);
            let mut v: Vec<&Item> = l.items().filter(|i| !i.kind.folder() && parent.as_ref().map_or(true, |p| i.view == *p || i.series.as_ref() == Some(p)) && !(hide && query::played(&l, &data, i))).collect();
            v.sort_by_key(|i| std::cmp::Reverse(i.created));
            // Several new episodes of a series are shown as the series
            let mut count = std::collections::HashMap::new();
            v.iter().filter_map(|i| i.series.as_ref()).for_each(|s| *count.entry(s.clone()).or_insert(0) += 1);
            let mut seen = HashSet::new();
            let v: Vec<_> = v.into_iter().filter_map(|i| match &i.series { Some(s) if q.flag("groupitems") != Some(false) && count[s] > 1 => seen.insert(s.clone()).then(|| l.get(s)).flatten(), _ => Some(i) }).take(limit.unwrap_or(20)).collect();
            ok(v.into_iter().map(|i| { let mut d = dto::item(app, &l, i, Some(&data), &want); if let Some(n) = count.get(&i.id) { d["ChildCount"] = (*n).into() } d }).collect::<Vec<_>>().into())
        }
        ("GET", ["useritems", "resume"]) => {
            let parent = q.get("parentid").and_then(norm_id);
            let media = q.list("mediatypes");
            if !media.is_empty() && !media.iter().any(|m| m.eq_ignore_ascii_case("video")) { return Ok(none()) }
            let mut v: Vec<&Item> = l.items().filter(|i| data.get(&i.id).is_some_and(|d| d.position > 0) && parent.as_ref().map_or(true, |p| i.view == *p || i.series.as_ref() == Some(p))).collect();
            v.sort_by_key(|i| std::cmp::Reverse(data[&i.id].last_played));
            list(v)
        }
        ("GET", ["shows", "nextup"]) => list(query::next_up(&l, &data, q)),
        ("GET", ["shows", "upcoming"]) => none(),
        ("GET", ["shows", id, "seasons"]) => { let i = find(id)?; let mut v: Vec<_> = l.children(&i.id).filter(|x| x.kind == Kind::Season).collect(); v.sort_by_key(|x| x.index); list(v) }
        ("GET", ["shows", id, "episodes"]) => {
            let i = find(id)?;
            let mut v = l.episodes(&i.id);
            if let Some(x) = q.get("seasonid").and_then(norm_id) { v.retain(|e| e.season.as_deref() == Some(&x)) }
            if let Some(n) = q.num("season").map_err(Some)? { v.retain(|e| e.parent_index == Some(n as i64)) }
            if q.flag("ismissing") == Some(true) { v.clear() }
            if let Some(a) = q.get("adjacentto").and_then(norm_id) { let at = v.iter().position(|e| e.id == a); v = at.map(|n| v[n.saturating_sub(1)..(n + 2).min(v.len())].to_vec()).unwrap_or_default() }
            if let Some(a) = q.get("startitemid").and_then(norm_id) { let at = v.iter().position(|e| e.id == a).unwrap_or(0); v.drain(..at); }
            list(v)
        }
        ("GET", ["items", "root"]) => ok(json!({ "Name": "Media Folders", "ServerId": store.server_id, "Id": md5_hex("root"), "Type": "UserRootFolder", "IsFolder": true, "ChildCount": l.views().count(), "ImageTags": {}, "BackdropImageTags": [] })),
        ("GET", ["items", "suggestions"]) => { let mut v: Vec<_> = l.items().filter(|i| i.kind == Kind::Movie || i.kind == Kind::Series).collect(); let mut r = Query::default(); r.set("sortby", "Random".into()); query::sort(&l, &data, &r, &mut v); list(v) }
        ("GET", ["items", "filters" | "filters2"]) => {
            let mut one = Query::default();
            for k in ["parentid", "includeitemtypes"] { if q.get(k).is_some() { one.set(k, q.list(k).join(",")) } }
            one.set("recursive", "true".into());
            let v = query::select(&l, &data, &one);
            let set = |f: &dyn Fn(&Item) -> Vec<String>| { let mut o: Vec<String> = v.iter().flat_map(|i| f(i)).collect(); o.sort(); o.dedup(); o };
            let genres = set(&|i| i.genres.clone());
            let lang = |k: &'static str| set(&move |i| i.probe.tracks.iter().filter(|t| t.kind == k).filter_map(|t| t.lang.clone()).chain(i.subs.iter().filter(|_| k == "Subtitle").filter_map(|s| s.lang.clone())).collect()).into_iter().map(|c| json!({ "Name": format!("{} ({c})", dto::language(&c)), "Value": c })).collect::<Vec<_>>();
            let years: Vec<i64> = set(&|i| i.year.iter().map(|y| format!("{y:04}")).collect()).iter().filter_map(|y| y.parse().ok()).collect();
            let mut o = json!({ "Tags": set(&|i| i.tags.clone()), "OfficialRatings": set(&|i| i.official.iter().cloned().collect()), "Years": years });
            if s[1] == "filters" { o["Genres"] = genres.into() } else {
                o["Genres"] = genres.iter().map(|g| json!({ "Name": g, "Id": dto::named_id("Genre", g) })).collect::<Vec<_>>().into();
                o["AudioLanguages"] = lang("Audio").into();
                o["SubtitleLanguages"] = lang("Subtitle").into();
            }
            ok(o)
        }
        ("GET", [k @ ("genres" | "studios" | "persons")]) | ("GET", [k @ ("genres" | "studios" | "persons"), _]) => {
            let kind = match *k { "genres" => "Genre", "studios" => "Studio", _ => "Person" };
            let mut from = Query::default();
            for k in ["parentid", "includeitemtypes"] { if q.get(k).is_some() { from.set(k, q.list(k).join(",")) } }
            from.set("recursive", "true".into());
            let (yes, not) = (q.list("persontypes"), q.list("excludepersontypes"));
            let term = q.get("searchterm").map(query::fold);
            let mut names = std::collections::BTreeMap::new();
            for i in query::select(&l, &data, &from) {
                let mut add = |n: &String| if term.as_ref().map_or(true, |t| query::fold(n).contains(t.trim())) { *names.entry(n.clone()).or_insert(0) += 1 };
                match kind { "Genre" => i.genres.iter().for_each(add), "Studio" => i.studios.iter().for_each(add), _ => i.people.iter().filter(|p| (yes.is_empty() || yes.contains(&p.kind)) && !not.contains(&p.kind)).for_each(|p| add(&p.name)) }
            }
            if s.len() == 2 { let n = names.into_iter().find(|n| n.0.eq_ignore_ascii_case(&raw[1])).ok_or_else(|| Some(missing()))?; return Ok(ok(by_name(app, kind, &n.0, n.1))) }
            let (v, n, st) = query::page(names.into_iter().collect(), start, limit);
            ok(dto::page(v.into_iter().map(|(n, k)| by_name(app, kind, &n, k)).collect(), n, st))
        }
        ("GET", ["search", "hints"]) => {
            let mut one = q.clone(); one.set("recursive", "true".into());
            let (v, n, _) = query::page(query::select(&l, &data, &one), start, limit);
            ok(json!({ "SearchHints": v.iter().map(|i| { let mut h = json!({ "ItemId": i.id, "Id": i.id, "Name": i.name, "Type": i.kind.name(), "IsFolder": i.kind.folder(), "MediaType": if i.kind.folder() { "Unknown" } else { "Video" }, "RunTimeTicks": i.ticks(), "Artists": [] }); if let Some(p) = &i.primary { h["PrimaryImageTag"] = l.tag(p).into() } if let Some(y) = i.year { h["ProductionYear"] = y.into() } h }).collect::<Vec<_>>(), "TotalRecordCount": n }))
        }
        ("GET", ["items", id]) => {
            let Some(id) = norm_id(id) else { return no(invalid("itemId", id)) };
            match (l.get(&id), query::named(&l, &id)) {
                (Some(i), _) => ok(dto::item(app, &l, i, Some(&data), &Want::all())),
                (None, Some((k, n))) => ok(by_name(app, k, &n, 0)),
                _ => missing(),
            }
        }
        ("DELETE", ["items", _]) => forbidden(),
        ("GET", ["items", id, "ancestors"]) => { let mut v = vec![]; let mut i = find(id)?; while let Some(p) = l.get(&i.parent) { v.push(dto::item(app, &l, p, Some(&data), &Want::all())); i = p } ok(v.into()) }
        ("GET", ["items" | "movies" | "shows", id, "similar"]) => { let Some(i) = norm_id(id).and_then(|i| l.get(&i)) else { return Ok(none()) }; list(query::similar(&l, i)) }
        ("GET", ["items", id, "images"]) => { let i = find(id)?; let mut v = json!([("Primary", &i.primary), ("Backdrop", &i.backdrop), ("Logo", &i.logo), ("Thumb", &i.thumb)].iter().filter_map(|(k, x)| x.as_ref().map(|x| json!({ "ImageType": k, "ImageTag": l.tag(x), "Path": x.path.to_string_lossy(), "Height": 0, "Width": 0, "Size": 0 }))).collect::<Vec<_>>()); if !l.places { v.as_array_mut().unwrap().iter_mut().for_each(dto::hide_places) } ok(v) }
        ("GET", ["items", _, "intros" | "instantmix"]) | ("GET", ["videos", _, "additionalparts"]) | ("GET", ["mediasegments", _]) => none(),
        ("GET", ["items", _, "specialfeatures" | "localtrailers" | "criticreviews"]) => ok(json!([])),
        ("GET", ["items", id, "thememedia"]) => { let e = json!({ "OwnerId": id, "Items": [], "TotalRecordCount": 0, "StartIndex": 0 }); ok(json!({ "ThemeVideosResult": e, "ThemeSongsResult": e, "SoundtrackSongsResult": e })) }
        ("GET", ["items", id, "themesongs" | "themevideos"]) => ok(json!({ "OwnerId": id, "Items": [], "TotalRecordCount": 0, "StartIndex": 0 })),
        // kinds of media this server does not have yet
        ("GET", ["livetv", "info"]) => ok(json!({ "Services": [], "IsEnabled": false, "EnabledUsers": [] })),
        ("GET", ["livetv", ..]) | ("GET", ["channels", ..]) | ("GET", ["artists", ..]) | ("GET", ["musicgenres"]) | ("GET", ["trailers"]) | ("GET", ["years"]) | ("GET", ["auth", "keys"]) => none(),
        ("GET", ["syncplay", "list"]) | ("GET", ["plugins"]) | ("GET", ["packages"]) | ("GET", ["repositories"]) | ("GET", ["movies", "recommendations"]) | ("GET", ["system", "logs"]) | ("GET", ["web", "configurationpages"]) | ("GET", ["auth", "providers"]) | ("GET", ["auth", "passwordresetproviders"]) => ok(json!([])),

        // watched, favourites, progress
        ("POST" | "DELETE", ["userplayeditems", id]) => {
            let i = find(id)?;
            let on = m == "POST";
            let when = q.get("dateplayed").and_then(parse_date).unwrap_or_else(now);
            let all: Vec<&Item> = if i.kind.folder() { l.descendants(&i.id).into_iter().filter(|x| !x.kind.folder()).collect() } else { vec![i] };
            for x in all { let mut d = store.data(&user.id, &x.id); d.played = on; d.position = 0; if on { d.count = d.count.max(1); d.last_played = when } else { d.count = 0; d.last_played = 0 } store.set_data(&user.id, &x.id, d, true) }
            changed(app, &l, &user.id, i)
        }
        ("POST" | "DELETE", ["userfavoriteitems", id]) => { let i = find(id)?; let mut d = store.data(&user.id, &i.id); d.favorite = m == "POST"; store.set_data(&user.id, &i.id, d, true); changed(app, &l, &user.id, i) }
        ("GET", ["useritems", id, "userdata"]) => ok(dto::user_data(&l, &data, find(id)?)),
        ("POST", ["useritems", id, "userdata"]) => {
            let i = find(id)?;
            let mut d = store.data(&user.id, &i.id);
            if let Some(v) = c.body["PlaybackPositionTicks"].as_i64() { d.position = v.max(0) }
            if let Some(v) = c.body["Played"].as_bool() { d.played = v }
            if let Some(v) = c.body["IsFavorite"].as_bool() { d.favorite = v }
            if let Some(v) = c.body["PlayCount"].as_i64() { d.count = v.max(0) }
            if let Some(v) = text("LastPlayedDate").and_then(|v| parse_date(&v)) { d.last_played = v }
            store.set_data(&user.id, &i.id, d, true);
            changed(app, &l, &user.id, i)
        }
        ("GET" | "POST", ["items", id, "playbackinfo"]) => playback_info(c, find(id)?, &data),
        ("GET", ["playback", "bitratetest"]) => {
            let n = q.num("size").map_err(Some)?.unwrap_or(102_400).clamp(1, 100_000_000);
            static ZERO: [u8; 65536] = [0; 65536];
            let body = Body::from_stream(futures_util::stream::iter((0..n.div_ceil(65536)).map(move |k| Ok::<_, std::io::Error>(bytes::Bytes::from_static(&ZERO[..(n - k * 65536).min(65536)])))));
            let mut r = reply(StatusCode::OK, "application/octet-stream", body);
            r.headers_mut().insert(header::CONTENT_LENGTH, n.into());
            r
        }
        ("POST", ["sessions", "playing", "ping"]) | ("POST", ["sessions", "viewing"]) => done(),
        ("DELETE", ["videos", "activeencodings"]) => { if let Some(t) = q.get("playsessionid") { crate::live::close(app, |l| l.ticket == t) } done() }
        ("POST", ["sessions", "playing"]) => { report(c, me, &l, "start"); done() }
        ("POST", ["sessions", "playing", "progress"]) => { report(c, me, &l, "progress"); done() }
        ("POST", ["sessions", "playing", "stopped"]) => { report(c, me, &l, "stop"); done() }
        ("POST", ["sessions", "capabilities", "full"]) => {
            let mut x = json!({ "PlayableMediaTypes": [], "SupportedCommands": [], "SupportsMediaControl": false, "SupportsPersistentIdentifier": true });
            if let Some(o) = c.body.as_object() { x.as_object_mut().unwrap().extend(o.iter().filter(|(k, _)| *k != "DeviceProfile").filter(|(_, v)| v.to_string().len() < 8 << 10).take(20).map(|(k, v)| (k.clone(), v.clone()))) }
            let mut live = app.live.write().unwrap();
            let e = live.entry(c.token.clone()).or_default();
            e.capabilities = Some(x);
            e.address = c.addr.ip().to_canonical().to_string();
            done()
        }
        ("POST", ["sessions", "capabilities"]) => done(),
        ("POST", ["sessions", "logout"]) => { report(c, me, &l, "stop"); store.sign_out(&c.token); app.live.write().unwrap().remove(&c.token); app.tell("Sessions", Value::Null); done() }
        ("GET", ["sessions"]) => {
            let since = q.num("activewithinseconds").map_err(Some)?.map_or(0, |n| now() - n as i64 * TICKS);
            let mut v: Vec<_> = store.sessions().into_iter().filter(|x| (me.user.admin || x.user == me.user.id) && x.seen >= since && q.get("deviceid").map_or(true, |d| x.device_id == d)).collect();
            v.sort_by_key(|x| std::cmp::Reverse(x.seen));
            ok(v.iter().map(|x| dto::session(app, &l, x)).collect::<Vec<_>>().into())
        }

        // the server itself
        ("GET", ["system", "endpoint"]) => { let ip = c.addr.ip().to_canonical(); ok(json!({ "IsLocal": ip.is_loopback(), "IsInNetwork": at_home(ip) })) }
        // For everybody who is signed in: with this the web app finds out whether its saved sign-in
        // still counts
        ("GET", ["system", "info"]) => {
            let mut v = dto::public_info(app, c.parts.headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or(""));
            // Where things are is for administrators only
            let (dir, web) = if me.user.admin { (app.dir.display().to_string(), app.web.clone()) } else { Default::default() };
            let extra = json!({ "OperatingSystemDisplayName": "", "HasPendingRestart": false, "IsShuttingDown": false, "SupportsLibraryMonitor": false, "WebSocketPortNumber": app.config().port, "CompletedInstallations": [], "CanSelfRestart": app.restarts, "CanLaunchWebBrowser": false, "ProgramDataPath": dir, "WebPath": web, "ItemsByNamePath": dir, "CachePath": dir, "LogPath": dir, "InternalMetadataPath": dir, "TranscodingTempPath": dir, "HasUpdateAvailable": false, "EncoderLocation": "NotFound", "SystemArchitecture": match std::env::consts::ARCH { "aarch64" => "Arm64", "arm" => "Arm", _ => "X64" }, "CastReceiverApplications": [] });
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            ok(v)
        }
        ("GET", ["system", "info", "storage"]) => {
            admin()?;
            let f = |p: &std::path::Path| { let (free, used) = platform::space(p).unwrap_or_default(); json!({ "Path": p.to_string_lossy(), "FreeSpace": free, "UsedSpace": used, "StorageType": "Fixed", "DeviceId": "/" }) };
            let d = f(&app.dir);
            let libs: Vec<_> = l.views().map(|v| json!({ "Id": dashed(&v.id), "Name": v.name, "Folders": [f(&v.path)] })).collect();
            ok(json!({ "ProgramDataFolder": d, "WebFolder": app.web.as_deref().map(f), "ImageCacheFolder": d, "CacheFolder": d, "LogFolder": d, "InternalMetadataFolder": d, "TranscodingTempFolder": d, "Libraries": libs }))
        }
        ("GET", ["system", "activitylog", "entries"]) => {
            admin()?;
            let min = q.get("mindate").and_then(parse_date).unwrap_or(0);
            let v: Vec<_> = store.activity().into_iter().filter(|a| a.at >= min && q.flag("hasuserid").map_or(true, |h| h == (a.user != NOBODY))).collect();
            let (v, n, st) = query::page(v, start, limit);
            ok(dto::page(v.iter().map(|a| { let mut j = json!({ "Id": a.id, "Name": a.name, "Type": a.kind, "Date": iso(a.at), "UserId": a.user, "Severity": a.severity }); if !a.detail.is_empty() { j["ShortOverview"] = a.detail.clone().into() } j }).collect(), n, st))
        }
        ("GET", ["system", "configuration"]) => ok(json!({ "ServerName": app.config().server_name, "IsStartupWizardCompleted": true, "PreferredMetadataLanguage": "en", "MetadataCountryCode": "US", "UICulture": "en-US", "EnableMetrics": false, "QuickConnectAvailable": false, "MinResumePct": 5, "MaxResumePct": 90, "MinResumeDurationSeconds": 300 })),
        ("GET", ["library", "virtualfolders"]) => {
            admin()?;
            let busy = app.scanning.load(std::sync::atomic::Ordering::Relaxed);
            ok(l.views().map(|v| { let mut j = json!({ "Name": v.name, "Locations": [v.path], "CollectionType": v.collection, "ItemId": v.id, "RefreshStatus": if busy { "Active" } else { "Idle" }, "LibraryOptions": { "Enabled": true, "EnableRealtimeMonitor": false, "PathInfos": [{ "Path": v.path }], "TypeOptions": [], "SaveLocalMetadata": false } }); if v.primary.is_some() { j["PrimaryImageItemId"] = v.id.clone().into() } j }).collect::<Vec<_>>().into())
        }
        ("GET", ["library", "mediafolders"]) => { let v: Vec<_> = l.views().collect(); list(v) }
        ("POST", ["library", "refresh"]) => { admin()?; app.scan_all(); done() }
        // finding the right title by hand
        ("GET", ["items", id, "externalidinfos"]) => {
            admin()?;
            let i = norm_id(id).and_then(|i| l.get(&i)).ok_or_else(|| Some(missing()))?;
            let kind = match i.kind { Kind::Movie => "Movie", Kind::Series => "Series", _ => return Ok(ok(json!([]))) };
            ok(json!([{ "Name": "TheMovieDb", "Key": "Tmdb", "Type": kind }, { "Name": "IMDb", "Key": "Imdb", "Type": kind }]))
        }
        ("GET", ["crabaret", "own", id]) => {
            admin()?;
            let i = norm_id(id).and_then(|i| l.get(&i)).ok_or_else(|| Some(missing()))?;
            ok(json!({ "Fields": i.own, "Below": l.descendants(&i.id).iter().any(|x| !x.own.is_empty()) }))
        }
        ("POST", ["items", "remotesearch", kind]) => { admin()?; identify(c, kind).await }
        ("POST", ["items", "remotesearch", "apply", id]) => { admin()?; apply(c, &norm_id(id).unwrap_or_default()).await }
        ("POST", ["items", _, "refresh"]) => { admin()?; app.scan_all(); done() }
        ("GET", ["scheduledtasks"]) => { admin()?; ok(json!([app.task()])) }
        ("GET", ["scheduledtasks", SCAN_TASK]) => { admin()?; ok(app.task()) }
        ("POST", ["scheduledtasks", "running", SCAN_TASK]) => { admin()?; app.scan_all(); done() }
        ("GET", ["devices"]) => { admin()?; let v: Vec<_> = store.sessions().iter().map(|x| json!({ "Name": x.device, "AccessToken": "", "Id": x.device_id, "LastUserName": store.user(&x.user).map(|u| u.name), "AppName": x.client, "AppVersion": x.version, "LastUserId": x.user, "DateLastActivity": iso(x.seen) })).collect(); let n = v.len(); ok(dto::page(v, n, 0)) }
        ("DELETE", ["devices"]) => { admin()?; let id = q.get("id").unwrap_or(""); for x in store.sessions().iter().filter(|x| x.device_id == id) { store.sign_out(&x.token) } done() }
        ("POST", ["system", "restart"]) => { admin()?; if !app.restarts { return no(reply(StatusCode::BAD_REQUEST, "text/plain", "This server cannot start itself again.")) } app.start_again(); done() }
        // this server's own settings
        ("GET", ["crabaret", what @ ("settings" | "folders")]) => {
            admin()?;
            let (a, what, path) = (app.clone(), what.to_string(), q.get("path").unwrap_or("").to_string());
            answer(tokio::task::spawn_blocking(move || if what == "settings" { Ok(crate::settings::show(&a)) } else { crate::settings::folders(&a, &path) }).await)
        }
        ("POST", ["crabaret", "settings"]) => { admin()?; let (a, b) = (app.clone(), c.body.clone()); answer(tokio::task::spawn_blocking(move || crate::settings::change(&a, &b)).await) }
        ("GET", ["crabaret", "update"]) => { admin()?; ok(crate::update::show(app, None)) }
        ("POST", ["crabaret", "update"]) => { admin()?; let a = app.clone(); answer(tokio::task::spawn_blocking(move || crate::update::check_by_hand(&a)).await) }
        ("DELETE", ["crabaret", "prepared"]) => {
            admin()?;
            // Otherwise the phone would begin again at once
            let a = app.clone();
            answer(tokio::task::spawn_blocking(move || { crate::settings::change(&a, &json!({ "prepare": false }))?; prepare::clear(&a.dir)?; Ok(json!({})) }).await)
        }
        ("GET", ["localization", "cultures"]) => ok(dto::LANGUAGES.iter().map(|(three, two, name)| json!({ "Name": name, "DisplayName": name, "TwoLetterISOLanguageName": two, "ThreeLetterISOLanguageName": three, "ThreeLetterISOLanguageNames": [three] })).collect::<Vec<_>>().into()),
        ("GET", ["localization", "options"]) => ok(json!([{ "Name": "English", "Value": "en-US" }])),
        ("GET", ["localization", "countries" | "parentalratings"]) => ok(json!([])),
        _ => return Err(None),
    })
}

fn sorry(s: StatusCode, t: impl Into<String>) -> Response {
    reply(s, "text/plain", t.into())
}
fn stopped(s: crate::details::Stop) -> Response {
    use crate::details::Stop::*;
    sorry(
        match s {
            NoKey => StatusCode::BAD_REQUEST,
            Late => StatusCode::GATEWAY_TIMEOUT,
            Disk(_) => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::BAD_GATEWAY,
        },
        s.text(),
    )
}
async fn identify(c: &Ctx<'_>, kind: &str) -> Response {
    let film = match kind {
        "movie" => true,
        "series" => false,
        _ => {
            return sorry(
                StatusCode::BAD_REQUEST,
                "This server can only identify films and series.",
            )
        }
    };
    let i = &c.body["SearchInfo"];
    let text = |v: &Value| {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
    };
    let (name, imdb) = (
        text(&i["Name"]).unwrap_or_default(),
        text(&i["ProviderIds"]["Imdb"]).map(|s| s.to_lowercase()),
    );
    let tmdb = match text(&i["ProviderIds"]["Tmdb"]).map(|s| s.parse::<i64>()) {
        None => None,
        Some(Ok(n)) if n > 0 => Some(n),
        _ => {
            return sorry(
                StatusCode::BAD_REQUEST,
                "The TheMovieDb number has digits only.",
            )
        }
    };
    if imdb.as_ref().is_some_and(|s| {
        !s.strip_prefix("tt")
            .is_some_and(|n| (5..12).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
    }) {
        return sorry(
            StatusCode::BAD_REQUEST,
            "An IMDb number looks like tt0123456.",
        );
    }
    if name.is_empty() && tmdb.is_none() && imdb.is_none() || name.len() > 300 {
        return sorry(StatusCode::BAD_REQUEST, "Enter a name or a number.");
    }
    static FEW: Semaphore = Semaphore::const_new(2);
    let Ok(Ok(few)) = tokio::time::timeout(Duration::from_secs(10), FEW.acquire()).await else {
        return sorry(
            StatusCode::SERVICE_UNAVAILABLE,
            "Others are searching too. Try again in a moment.",
        );
    };
    let (a, w) = (
        c.app.clone(),
        crate::details::Wish {
            film,
            name,
            year: i["Year"].as_i64().filter(|y| (1800..3000).contains(y)),
            tmdb,
            imdb,
        },
    );
    match work(few, move || crate::details::search(&a, &w)).await {
        Some(Ok(v)) => ok(v.into()),
        Some(Err(s)) => stopped(s),
        None => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}
/// Takes a chosen title. The answer comes when the new details can be seen, or after 45 seconds at
/// most.
async fn apply(c: &Ctx<'_>, id: &str) -> Response {
    let Some(i) = c.l.get(id) else {
        return missing();
    };
    if !matches!(i.kind, Kind::Movie | Kind::Series) {
        return sorry(
            StatusCode::BAD_REQUEST,
            "This server can only identify films and series.",
        );
    }
    let n = &c.body["ProviderIds"]["Tmdb"];
    let Some(n) = n
        .as_i64()
        .or_else(|| n.as_str()?.trim().parse().ok())
        .filter(|n| *n > 0)
    else {
        return sorry(
            StatusCode::BAD_REQUEST,
            "This result has no TheMovieDb number.",
        );
    };
    static ONE: Semaphore = Semaphore::const_new(1);
    let Ok(one) = ONE.try_acquire() else {
        return sorry(
            StatusCode::SERVICE_UNAVAILABLE,
            "Another title is being saved. Try again in a moment.",
        );
    };
    let (saved, chosen) = tokio::sync::oneshot::channel();
    let (read, seen) = tokio::sync::oneshot::channel();
    let (app, id, replace) = (
        c.app.clone(),
        id.to_string(),
        c.q.flag("replaceallimages").unwrap_or(true),
    );
    tokio::task::spawn_blocking(move || {
        let r = crate::details::choose(&app, &id, n, replace);
        drop(one);
        let old = match r {
            Ok(Some(old)) => {
                let _ = saved.send(Ok(true));
                old
            }
            Ok(None) => {
                let _ = saved.send(Ok(false));
                return;
            }
            Err(e) => {
                let _ = saved.send(Err(e));
                return;
            }
        };
        app.read_folders();
        for p in old {
            let _ = std::fs::remove_file(p);
        }
        let _ = read.send(());
        app.look_up();
    });
    match chosen.await {
        Ok(Ok(true)) => {
            let _ = tokio::time::timeout(Duration::from_secs(15), seen).await;
            done()
        }
        Ok(Ok(false)) => sorry(
            StatusCode::BAD_REQUEST,
            "The Movie Database no longer has this title.",
        ),
        Ok(Err(s)) => stopped(s),
        Err(_) => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// Lets somebody in who waits, with the folders in the request, or turns them away. An empty
/// reason: nobody waits under this id.
fn decide(c: &Ctx, yes: bool, id: &str, by: &str) -> Result<(), String> {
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
fn answer(r: Result<Result<Value, String>, tokio::task::JoinError>) -> Response {
    match r {
        Ok(Ok(v)) => ok(v),
        Ok(Err(e)) => reply(
            StatusCode::BAD_REQUEST,
            "application/json",
            json!({ "error": e }).to_string(),
        ),
        Err(_) => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}
/// Whether these user rights ask for a restriction that this server does not enforce
fn limits(p: &Value) -> bool {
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

fn by_name(app: &App, kind: &str, name: &str, n: usize) -> Value {
    let id = dto::named_id(kind, name);
    let mut m = Map::new();
    for (k, v) in [
        ("Name", json!(name)),
        ("ServerId", json!(app.store.server_id)),
        ("Id", json!(id)),
        ("ChannelId", Value::Null),
        ("Type", json!(kind)),
        ("IsFolder", json!(false)),
        ("CanDelete", json!(false)),
        ("ImageTags", json!({})),
        ("BackdropImageTags", json!([])),
        ("ImageBlurHashes", json!({})),
        ("LocationType", json!("FileSystem")),
        ("MediaType", json!("Unknown")),
        (
            "UserData",
            json!({ "PlaybackPositionTicks": 0, "PlayCount": 0, "IsFavorite": false, "Played": false, "Key": format!("{kind}-{name}"), "ItemId": id }),
        ),
    ] {
        m.insert(k.into(), v);
    }
    if n > 0 {
        m.insert("ChildCount".into(), n.into());
    }
    Value::Object(m)
}
fn changed(app: &App, l: &Library, user: &str, i: &Item) -> Response {
    let d = dto::user_data(l, &app.store.all_data(user), i);
    app.tell(
        "UserDataChanged",
        json!({ "UserId": user, "UserDataList": [d] }),
    );
    ok(d)
}
fn at_home(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v) => v.is_loopback() || v.is_private() || v.is_link_local(),
        std::net::IpAddr::V6(v) => {
            v.is_loopback()
                || (v.segments()[0] & 0xfe00) == 0xfc00
                || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}
/// Tickets handed out with playback answers: ticket, film, time, for whom. Each opens one film for
/// twelve hours, for reading only, and only as long as that person may see it. The last one is the
/// sign-in it was given to, and ends with it.
static TICKETS: std::sync::Mutex<Vec<(String, String, i64, String, String)>> =
    std::sync::Mutex::new(Vec::new());
/// Tickets one person can have at a time. More push out their own oldest one, never somebody
/// else's.
const TICKETS_EACH: usize = 200;
const TICKET_LIFE: i64 = 12 * 3600 * 10_000_000; // ticks
fn ticket_fits(ticket: &str, film: &str, now: i64) -> bool {
    TICKETS
        .lock()
        .unwrap()
        .iter()
        .any(|t| t.0 == ticket && t.1 == film && now - t.2 < TICKET_LIFE)
}

/// Takes back what was given to sign-ins that have ended since the last request
fn old_tickets(app: &App) {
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
fn ticket_in(seg: &[&str], raw: &[String], q: &Query, now: i64) -> Option<(String, String)> {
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
fn ticket_opens(seg: &[&str], ticket: &str, now: i64) -> bool {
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
fn new_ticket(film: &str, c: &Ctx) -> String {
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
fn ticket_seal(app: &App, start: &str, film: &str, by: &str) -> String {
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
fn known_again(app: &App, ticket: &str, film: &str) {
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
fn keep_ticket(
    all: &mut Vec<(String, String, i64, String, String)>,
    new: (String, String, i64, String, String),
) {
    all.retain(|t| new.2 - t.2 < TICKET_LIFE);
    if all.iter().filter(|t| t.3 == new.3).count() >= TICKETS_EACH {
        if let Some(n) = all.iter().position(|t| t.3 == new.3) {
            all.remove(n);
        }
    }
    all.push(new);
}
/// The film in pieces: either it came that way, or a smaller version was prepared
/// A list during which the server has died is not read here either.
fn pack_path(app: &App, i: &Item) -> Option<PathBuf> {
    if pack::is_list(&i.path) {
        (!app.library().left.contains(&i.path)).then(|| i.path.clone())
    } else {
        prepare::ready(&app.dir, i)
    }
}
fn pack_address(app: &App, i: &Item, ticket: &str, sound: Option<usize>) -> Option<String> {
    let k = pack::cached(&pack_path(app, i)?)
        .map_err(|x| log(format!("cannot play {}: {x}", i.path.display())))
        .ok()?;
    Some(format!(
        "/Videos/{}/pack/{ticket}/{}{}",
        dashed(&i.id),
        pack::address(&k.main),
        sound.map_or(String::new(), |n| format!("?sound={n}"))
    ))
}
/// A list or a piece of a film that is cut into pieces. Only what the film's own list names is
/// sent.
async fn pack_file(c: &Ctx<'_>, i: &Item, name: &str) -> Response {
    let Some(path) = pack_path(c.app, i) else {
        return missing();
    };
    let dir = path.parent().map(PathBuf::from);
    let Ok(Ok(k)) = tokio::task::spawn_blocking(move || pack::cached(&path)).await else {
        return missing();
    };
    let list = |t: String| {
        let t = match c.q.get("sound").and_then(|n| n.parse().ok()) {
            Some(n) if name == k.main => pack::choose_sound(&t, n),
            _ => t,
        };
        reply(
            StatusCode::OK,
            "application/vnd.apple.mpegurl",
            pack::closed(t),
        )
    };
    if let Some(t) = k.lists.get(name) {
        return list(t.clone());
    }
    let Some(file) = k
        .files
        .contains(name)
        .then(|| dir.map(|d| d.join(name)))
        .flatten()
    else {
        return missing();
    };
    // Versions this server has made itself lie in its own folder
    let made = file.starts_with(c.app.dir.join("prepared"));
    let Some(f) = (if made {
        tokio::fs::File::open(&file).await.ok()
    } else {
        opened(c.app, &file).await
    }) else {
        return missing();
    };
    if name.to_lowercase().ends_with(".m3u8") {
        return small(Some(f))
            .await
            .map_or_else(missing, |b| list(String::from_utf8_lossy(&b).into_owned()));
    }
    let kind = match std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "ts" => "video/mp2t",
        "m4s" | "mp4" | "m4v" | "cmfv" => "video/mp4",
        "m4a" | "cmfa" => "audio/mp4",
        "aac" => "audio/aac",
        "mpd" => "application/dash+xml",
        "vtt" => "text/vtt",
        _ => "application/octet-stream",
    };
    send_open(
        f,
        &file,
        Send {
            method: &c.parts.method,
            headers: &c.parts.headers,
            cache: "private, max-age=86400",
            kind: Some(kind),
            download: None,
            still: Some(c.app.still(&c.who, &c.by, &i.id)),
        },
    )
    .await
}

fn playback_info(
    c: &Ctx,
    i: &Item,
    data: &std::collections::HashMap<String, UserData>,
) -> Response {
    if i.kind.folder() {
        return missing();
    }
    let d = data.get(&i.id).cloned().unwrap_or_default();
    ok(plan(c, i, &d))
}
fn plan(c: &Ctx, i: &Item, d: &UserData) -> Value {
    let mut src = dto::media_source(i, Some(d));
    let profile = &c.body["DeviceProfile"];
    let number = |k: &str| {
        c.body[k]
            .as_i64()
            .or_else(|| c.q.get(&k.to_lowercase()).and_then(|v| v.parse().ok()))
    };
    // Asked for now, or remembered for this film: chosen either way, and nothing else is played in
    // its place. One carried over from the episode before is only a wish.
    let (kept, wish) = {
        let a = &src["TrackChoices"]["Audio"];
        (a["Index"].as_i64(), a["Carried"] == true)
    };
    let chosen = number("AudioStreamIndex")
        .filter(|n| *n >= 0)
        .or(kept.filter(|_| !wish));
    let carried = kept.filter(|_| chosen.is_none());
    let place = |f: &dyn Fn(&Track) -> bool| {
        i.probe
            .tracks
            .iter()
            .position(|t| t.kind == "Audio" && f(t))
            .map(|n| n as i64)
    };
    let first = place(&|_| true);
    let mut sound = chosen.or(carried);
    let mut direct = playback::can_play(i, profile, sound);
    // Nobody chose, and this player cannot have the sound it would get, but another: the usual one
    // or else the first. A prepared version goes before that, and so does converting for one
    // carried over.
    let ready = prepare::ready(&c.app.dir, i);
    let prepared = || {
        ready.as_ref().is_some_and(|m| {
            src["DefaultAudioStreamIndex"]
                .as_u64()
                .is_some_and(|n| prepare::sounds(m).contains(&(n as usize)))
        })
    };
    let convert =
        || carried.is_some() && crate::live::can(c.app, i) && playback::can_stream("h264", profile);
    if chosen.is_none() && !direct && !pack::is_list(&i.path) && !prepared() && !convert() {
        if let Some(n) = [place(&|t| t.default), first]
            .into_iter()
            .flatten()
            .find(|n| playback::can_play(i, profile, Some(*n)))
        {
            (sound, direct) = (Some(n), true)
        }
    }
    // The prepared version is for players that do not manage the film itself: its kind, its size,
    // or what they have just tried
    let most = number("MaxStreamingBitrate")
        .or_else(|| profile["MaxStreamingBitrate"].as_i64())
        .unwrap_or(i64::MAX);
    let tried = c.body["EnableDirectPlay"] == false && c.body["EnableDirectStream"] == false;
    let small = ready.and_then(|m| {
        if direct && !tried && src["Bitrate"].as_i64().unwrap_or(0) <= most
            || !playback::can_stream("h264", profile)
        {
            return None;
        }
        let want = sound.or(src["DefaultAudioStreamIndex"].as_i64());
        // A sound that is not in it is no reason to play another language in its place
        match want {
            Some(n) => prepare::sounds(&m)
                .iter()
                .position(|x| *x as i64 == n)
                .map(Some),
            None => Some(None),
        }
    });
    let fine = direct && small.is_none();
    src["SupportsDirectPlay"] = fine.into();
    src["SupportsDirectStream"] = fine.into();
    if let Some(n) = sound.filter(|n| {
        i.probe
            .tracks
            .get(*n as usize)
            .is_some_and(|t| t.kind == "Audio")
    }) {
        src["DefaultAudioStreamIndex"] = n.into()
    }
    let ticket = new_ticket(&i.id, c);
    // Subtitle files are sent separately, in a format the player knows. The ticket opens them, so
    // the sign-in need not be in the address.
    let format = profile["SubtitleProfiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["Method"] == "External")
        .filter_map(|p| p["Format"].as_str())
        .find(|f| ["vtt", "srt", "subrip"].contains(f))
        .map_or("vtt", |f| if f == "vtt" { "vtt" } else { "srt" });
    let remembered = src["TrackChoices"]["Subtitle"]["Index"].as_i64();
    let list = src["MediaStreams"].as_array_mut().unwrap();
    // A player that reads the film itself finds the subtitles inside it, with their own look
    let inside = |t: &Track| {
        fine && profile["SubtitleProfiles"].as_array().into_iter().flatten().any(|p| p["Method"] == "Embed" && p["Format"].as_str().is_some_and(|f| match f { "srt" => "subrip", "ssa" => "ass", "vtt" => "webvtt", "pgs" => "pgssub", f => f } == t.codec) && playback::holds(&p["Container"], &i.probe.container))
    };
    for (n, t) in i
        .probe
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == "Subtitle" && !crate::embedded::text(&t.codec) && inside(t))
    {
        let at = list
            .iter()
            .position(|s| s["Index"].as_u64() > Some(n as u64))
            .unwrap_or(list.len());
        list.insert(at, dto::subtitle(t, dto::track(t, n)));
    }
    // Asked for, or remembered and there for this player
    let there = |n: &i64| *n < 0 || list.iter().any(|s| s["Index"] == *n);
    let words = number("SubtitleStreamIndex").or_else(|| remembered.filter(there));
    for s in list.iter_mut().filter(|s| s["Type"] == "Subtitle") {
        let own = s["Index"]
            .as_u64()
            .and_then(|n| i.probe.tracks.get(n as usize));
        if own.is_some_and(inside) {
            s["DeliveryMethod"] = "Embed".into();
            continue;
        }
        // Players choose how to draw by this name, and what is sent is plain text
        if own.is_some() {
            s["Codec"] = "subrip".into()
        }
        s["DeliveryMethod"] = "External".into();
        s["DeliveryUrl"] = format!(
            "/Videos/{}/{}/Subtitles/{}/0/Stream.{format}?PlaySessionId={ticket}",
            dashed(&i.id),
            i.id,
            s["Index"]
        )
        .into();
        s["IsExternalUrl"] = false.into();
    }
    src["DefaultSubtitleStreamIndex"] = words.unwrap_or(-1).into();
    // Whether the viewer may choose a smaller version, even if the film can be played as it is. A
    // field of our own: other apps pass over it.
    src["CanConvert"] = (!pack::is_list(&i.path)
        && crate::live::can(c.app, i)
        && playback::can_stream("h264", profile))
    .into();
    let mut fine = fine;
    if pack::is_list(&i.path) || small.is_some() {
        let sound = small.unwrap_or_else(|| sound.filter(|n| *n > 0).map(|n| n as usize - 1));
        let url = pack_address(c.app, i, &ticket, sound);
        let codec = if small.is_some() {
            "h264"
        } else {
            i.probe
                .tracks
                .iter()
                .find(|t| t.kind == "Video")
                .map_or("h264", |t| &t.codec)
        };
        // Which versions the player can show, it finds out itself. Only a codec it does not know at
        // all is refused here.
        fine = url.is_some() && playback::can_stream(codec, profile);
        src["SupportsDirectPlay"] = false.into();
        src["SupportsDirectStream"] = false.into();
        src["SupportsTranscoding"] = fine.into();
        src["TranscodingUrl"] = url.into();
        src["TranscodingSubProtocol"] = "hls".into();
        src["TranscodingContainer"] = "ts".into();
    }
    let mut why = "NoCompatibleStream";
    let mut never = None;
    // The last way: convert it while it is watched
    if !pack::is_list(&i.path)
        && small.is_none()
        && (!direct || tried)
        && playback::can_stream("h264", profile)
    {
        let sound = sound
            .or(src["DefaultAudioStreamIndex"].as_i64())
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| i.probe.tracks.get(*n).is_some_and(|t| t.kind == "Audio"));
        let device = c.me.as_ref().map_or("", |m| m.session.device_id.as_str());
        match crate::live::open(
            c.app,
            i,
            &c.token,
            device,
            &ticket,
            sound,
            most,
            number("StartTimeTicks").unwrap_or(0),
        ) {
            Ok(url) => {
                fine = true;
                for k in ["SupportsDirectPlay", "SupportsDirectStream"] {
                    src[k] = false.into()
                }
                src["SupportsTranscoding"] = true.into();
                src["TranscodingUrl"] = url.into();
                src["TranscodingSubProtocol"] = "hls".into();
                src["TranscodingContainer"] = "mp4".into();
            }
            // A film that failed once in the player is still offered as it is when nothing better
            // can be had
            Err(crate::live::No::Busy) => {
                fine = false;
                why = "RateLimitExceeded"
            }
            Err(crate::live::No::Never(x)) => {
                fine = fine && direct;
                never = Some(x)
            }
        }
    }
    // Said in place of "cannot play this film", where only the place of the chosen sound is in the
    // way
    let misplaced = chosen.filter(|_| !fine && why == "NoCompatibleStream" && !pack::is_list(&i.path)).and_then(|n| {
        let n = usize::try_from(n).ok()?;
        let at = usize::try_from(first.filter(|_| playback::can_play(i, profile, first))?).ok()?;
        let name = |n: usize| Some(dto::track(i.probe.tracks.get(n)?, n)["DisplayTitle"].as_str()?.to_string());
        playback::only_its_place(i, profile, n).then_some(())?;
        Some(format!("This device can only play the first sound of a film, and the chosen one ({}) is not the first. Choose the first one ({}), or watch in an app that can switch sounds.", name(n)?, name(at)?))
    });
    if !c.l.places {
        dto::hide_places(&mut src)
    }
    let mut o = json!({ "MediaSources": [src], "PlaySessionId": ticket });
    if !fine {
        o["ErrorCode"] = why.into()
    }
    // In words, for apps that show it: other apps pass over fields they do not know
    if let Some(x) = never.filter(|_| !fine) {
        o["ErrorText"] = {
            let heard = sound
                .or(o["MediaSources"][0]["DefaultAudioStreamIndex"].as_i64())
                .and_then(|n| usize::try_from(n).ok());
            format!(
                "This device cannot play {}, and the server cannot convert it: {x}.",
                playback::in_the_way(i, profile, heard).unwrap_or_else(|| kind_of(i, sound))
            )
        }
        .into()
    }
    if let Some(x) = misplaced {
        o["ErrorText"] = x.into()
    }
    o
}

/// "this film (HEVC 10-bit video, DTS sound)"
fn kind_of(i: &Item, sound: Option<i64>) -> String {
    let v = i
        .probe
        .tracks
        .iter()
        .find(|t| t.kind == "Video")
        .map(playback::name_of);
    let a = sound
        .and_then(|n| i.probe.tracks.get(usize::try_from(n).ok()?))
        .filter(|t| t.kind == "Audio")
        .or_else(|| {
            i.probe
                .tracks
                .iter()
                .find(|t| t.kind == "Audio" && t.default)
        })
        .or_else(|| i.probe.tracks.iter().find(|t| t.kind == "Audio"))
        .map(playback::name_of);
    let all: Vec<_> = v.into_iter().chain(a).collect();
    if all.is_empty() {
        "this film".into()
    } else {
        format!("this film ({})", all.join(", "))
    }
}

/// Of what an app says about the film it plays, only what somebody else may see. Whole waiting
/// lists stay out of memory.
fn slim(mut body: Value) -> Value {
    if let Some(o) = body.as_object_mut() {
        o.retain(|k, v| {
            k != "NowPlayingQueue"
                && !v.is_object()
                && !v.is_array()
                && v.as_str().is_none_or(|s| s.len() < 200)
        });
        while o.len() > 60 {
            let k = o.keys().next().unwrap().clone();
            o.remove(&k);
        }
    }
    body
}
fn report(c: &Ctx, me: &Caller, l: &Seen, step: &str) {
    let app = c.app;
    let now = now();
    let mut live = app.live.write().unwrap();
    let e = live.entry(c.token.clone()).or_default();
    let body = if c.body.is_object() {
        c.body.clone()
    } else {
        e.playing.clone().unwrap_or_default()
    };
    let Some(i) = body["ItemId"]
        .as_str()
        .and_then(norm_id)
        .and_then(|i| l.get(&i))
    else {
        e.playing = None;
        return;
    };
    let mut d = app.store.data(&me.user.id, &i.id);
    let mut disk = step != "progress";
    if step == "start" {
        d.count += 1;
        d.last_played = now
    }
    if let Some(p) = body["PositionTicks"]
        .as_i64()
        .filter(|_| step != "start" && body["Failed"] != true)
    {
        let (at, seen) = playback::progress(p, i.ticks());
        d.position = at;
        if seen {
            d.played = true
        }
        d.last_played = now;
    }
    // Position reports come every few seconds. Once a minute, and on pause, is enough for the disk.
    if step == "progress" && (now - e.saved > 60 * TICKS || body["IsPaused"] == true) {
        disk = true
    }
    if disk {
        e.saved = now
    }
    let shown = e
        .playing
        .as_ref()
        .is_some_and(|p| p["ItemId"] == body["ItemId"] && p["IsPaused"] == body["IsPaused"]);
    let was = e
        .playing
        .as_ref()
        .filter(|p| step != "start" && p["ItemId"] == body["ItemId"]);
    let chosen = crate::tracks::learn(&me.user, i, &mut d, &body, was);
    e.reported = now;
    e.address = c.addr.ip().to_canonical().to_string();
    e.playing = (step != "stop").then(|| slim(body));
    drop(live);
    app.store.set_data(&me.user.id, &i.id, d, disk || chosen);
    if step == "stop" {
        crate::live::stopped(app, &c.token, &i.id)
    }
    let title = i
        .series
        .as_deref()
        .and_then(|s| l.get(s))
        .map_or(i.name.clone(), |s| format!("{} - {}", s.name, i.name));
    if step == "start" {
        app.store.note(
            "VideoPlayback",
            &format!(
                "{} is playing {title} on {}",
                me.user.name, me.session.device
            ),
            "",
            &me.user.id,
            "Information",
        )
    }
    if step == "stop" {
        app.store.note(
            "VideoPlaybackStopped",
            &format!(
                "{} has finished playing {title} on {}",
                me.user.name, me.session.device
            ),
            "",
            &me.user.id,
            "Information",
        );
        let _ = changed(app, l, &me.user.id, i);
    }
    if !shown || step != "progress" {
        app.tell("Sessions", Value::Null)
    }
}

/// For the program that runs this module. Works only on the same device, with the token it was
/// given.
async fn module(c: &Ctx<'_>, m: &str, s: &[&str], raw: &[String]) -> Response {
    let (app, store) = (c.app, &c.app.store);
    if s == ["health"] {
        return ok(json!({ "ok": true }));
    }
    let given = c
        .parts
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
    if !c.addr.ip().to_canonical().is_loopback() || !fits {
        return missing();
    }
    let text = |k: &str| c.body[k].as_str().unwrap_or("").to_string();
    let say = |r: Result<(), String>| match r {
        Ok(()) => done(),
        Err(e) => reply(
            StatusCode::BAD_REQUEST,
            "application/json",
            json!({ "error": e }).to_string(),
        ),
    };
    match (m, s) {
        ("GET", ["status"]) => {
            let l = app.everything();
            let n = |k| l.items().filter(|i| i.kind == k).count();
            let playing: Vec<_> = store.sessions().iter().map(|x| dto::session(app, &l, x)).filter(|x| x.get("NowPlayingItem").is_some()).map(|x| json!({ "user": x["UserName"], "device": x["DeviceName"], "title": x["NowPlayingItem"]["Name"], "series": x["NowPlayingItem"]["SeriesName"], "paused": x["PlayState"]["IsPaused"] })).collect();
            let update = crate::update::show(app, None);
            let conf = app.config();
            ok(json!({ "name": conf.server_name, "version": env!("CARGO_PKG_VERSION"), "update": update, "port": conf.port, "upSeconds": (now() - app.started) / TICKS, "memoryBytes": memory(), "movies": n(Kind::Movie), "series": n(Kind::Series), "episodes": n(Kind::Episode), "users": store.users().len(), "administrator": store.has_administrator(), "playing": playing,
                "scan": { "running": app.scanning.load(std::sync::atomic::Ordering::Relaxed), "finishedAt": app.scanned.lock().unwrap().1 / (TICKS / 1000), "problems": l.told() }, "details": app.details.lock().unwrap().clone(), "waiting": store.waiting().len(), "signUp": { "open": conf.open_sign_up, "approval": conf.sign_up_approval, "allFolders": conf.sign_up_all_folders, "folders": conf.sign_up_folders }, "libraries": l.views().map(|v| json!({ "id": v.id, "name": v.name, "kind": v.collection, "path": v.path, "items": l.children(&v.id).count() })).collect::<Vec<_>>() }))
        }
        ("POST", ["scan"]) => { app.scan_all(); done() }
        ("POST", ["reload"]) => { let _one = app.changing.lock().unwrap(); say(app.reload()) }
        ("POST", ["settings"]) => { let (a, b) = (app.clone(), c.body.clone()); answer(tokio::task::spawn_blocking(move || crate::settings::change(&a, &b)).await) }
        ("POST", ["update"]) => { let a = app.clone(); answer(tokio::task::spawn_blocking(move || crate::update::check_by_hand(&a)).await) }
        ("GET", ["waiting"]) => ok(store.waiting().iter().map(|u| json!({ "id": u.id, "username": u.username, "name": u.name, "email": u.email, "since": u.waiting / (TICKS / 1000) })).collect::<Vec<_>>().into()),
        ("POST" | "DELETE", ["waiting", _]) => say(decide(c, m == "POST", &norm_id(&raw[1]).unwrap_or_default(), "The owner").map_err(|e| if e.is_empty() { "This person is no longer waiting.".into() } else { e })),
        ("POST", ["users", _, "folders"]) => say(store.edit(&norm_id(&raw[1]).unwrap_or_default(), |u, _| { u.folders = app.folders_in(&c.body, u.folders.take())?; Ok(()) }).map(|_| ())),
        ("GET", ["convert"]) | ("GET", ["convert", "next"]) => {
            let a = app.clone();
            let next = s.len() == 2;
            match tokio::task::spawn_blocking(move || prepare::look(&a.dir, &a.library(), &a.config().clone())).await { Ok((o, job)) => ok(if next { job.unwrap_or(Value::Null) } else { o }), _ => empty(StatusCode::INTERNAL_SERVER_ERROR) }
        }
        ("GET", ["live"]) => ok(crate::live::work(app)),
        ("POST", ["live", n]) => { if let Ok(n) = n.parse() { crate::live::ended(app, n, &c.body) } done() }
        ("POST", ["convert", "now"]) => { *app.converting.lock().unwrap() = c.body.clone(); done() }
        // The phone app shows the web app's settings to whoever holds the phone, as the first
        // administrator
        ("POST", ["sign-in"]) => {
            let Some(mut u) = store.users().into_iter().find(|u| u.admin) else { return say(Err("Create your user first.".into())) };
            let s = store.sign_in(&mut u, "This phone", "crabaret-app", brand::NAME, env!("CARGO_PKG_VERSION"));
            ok(json!({ "token": s.token, "user": u.id, "server": store.server_id, "name": app.config().server_name }))
        }
        ("POST", ["convert", _]) => {
            let (a, id, b) = (app.clone(), norm_id(&raw[1]).unwrap_or_default(), c.body.clone());
            say(tokio::task::spawn_blocking(move || prepare::result(&a.dir, &a.library(), &id, &b)).await.unwrap_or_else(|e| Err(e.to_string())))
        }
        ("DELETE", ["convert"]) => { let d = app.dir.clone(); say(tokio::task::spawn_blocking(move || prepare::clear(&d)).await.unwrap_or_else(|e| Err(e.to_string()))) }
        ("GET", ["metrics"]) => {
            let l = app.library();
            let plays: Vec<_> = store.activity().iter().filter(|a| a.kind == "VideoPlayback" && a.at > now() - 7 * 86_400 * TICKS).map(|a| a.at / (TICKS / 1000)).collect();
            let sizes: Vec<_> = l.views().map(|v| json!({ "name": v.name, "bytes": l.descendants(&v.id).iter().map(|i| i.size).sum::<u64>() })).collect();
            let mut m = crate::metrics::report();
            for (k, v) in [("plays", json!(plays)), ("storage", json!(sizes)), ("memoryBytes", json!(memory())), ("upSeconds", json!((now() - app.started) / TICKS))] { m[k] = v }
            ok(m)
        }
        ("GET", ["activity"]) => ok(store.activity().into_iter().take(50).map(|a| json!({ "at": a.at / (TICKS / 1000), "text": a.name, "severity": a.severity })).collect::<Vec<_>>().into()),
        ("GET", ["users"]) => ok(store.users().iter().map(|u| json!({ "id": u.id, "username": u.username, "name": u.name, "admin": u.admin, "allFolders": u.limits().is_none(), "folders": u.limits().unwrap_or(&[]), "lastLogin": u.last_login / (TICKS / 1000) })).collect::<Vec<_>>().into()),
        ("POST", ["users"]) => {
            let (a, n, name, mail, p) = (app.clone(), text("username"), text("name"), text("email"), text("password"));
            let admin = !store.has_administrator() || c.body["admin"] == true;
            match heavy(move || { a.store.add_user(&n, &name, &mail, &p, admin)?; if admin { crate::joining::close_set_up(&a) } Ok(()) }).await { Ok(x) => say(x), Err(r) => r }
        }
        ("DELETE", ["users", _]) => say(store.delete_user(&norm_id(&raw[1]).unwrap_or_default())),
        ("POST", ["users", _, "password"]) => {
            let Some(u) = store.user(&norm_id(&raw[1]).unwrap_or_default()) else { return missing() };
            let p = text("password");
            if let Err(e) = good_password(&p) { return say(Err(e)) }
            match heavy(move || hash(&p)).await { Ok(Ok(h)) => { if store.edit(&u.id, |u, _| { u.hash = h; Ok(()) }).is_err() { return missing() } store.end_sessions(&u.id, None); store.password_changed(&u); done() } _ => empty(StatusCode::INTERNAL_SERVER_ERROR) }
        }
        ("POST", ["stop"]) => { app.stop.notify_one(); done() }
        _ => missing(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn work_keeps_its_place_when_nobody_waits_for_it() {
        static ONE: Semaphore = Semaphore::const_new(1);
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let ((begun, begins), (go, goes)) =
                    (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
                let asked = work(ONE.acquire().await.unwrap(), move || {
                    begun.send(()).unwrap();
                    let _ = goes.recv();
                });
                // Whoever asked goes away while the work is under way
                assert!(tokio::time::timeout(Duration::from_millis(50), asked)
                    .await
                    .is_err());
                begins.recv_timeout(Duration::from_secs(10)).unwrap();
                assert_eq!(ONE.available_permits(), 0);
                go.send(()).unwrap();
                assert!(tokio::time::timeout(Duration::from_secs(10), ONE.acquire())
                    .await
                    .is_ok());
            });
    }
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
