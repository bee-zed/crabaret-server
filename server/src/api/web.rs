//! The web app's files, served at /web/.
use crate::http::{empty, mime, missing, send_file, Send};
use crate::{platform, App};
use axum::http::request::Parts;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use std::path::PathBuf;

pub(super) async fn web(app: &App, parts: &Parts, raw: &[String]) -> Response {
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
pub(super) const MAY: &str = "\
    default-src 'self'; \
    script-src 'self' blob: 'wasm-unsafe-eval' https://www.gstatic.com https://www.youtube.com; \
    style-src 'self' 'unsafe-inline' https:; font-src 'self' data: https:; \
    img-src * data: blob:; media-src * data: blob:; connect-src * data: blob:; \
    worker-src 'self' blob:; frame-src 'self' https://www.youtube.com; object-src 'none'; \
    base-uri 'self'; form-action 'self'; frame-ancestors 'self'";
