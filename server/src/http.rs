//! Requests and replies: letter case, lists, sign-in headers, files with byte ranges.
use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::Response,
};
use bytes::Bytes;
use futures_util::stream;
use percent_encoding::percent_decode_str;
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

pub fn decode(s: &str) -> String {
    percent_decode_str(&s.replace('+', "%20"))
        .decode_utf8_lossy()
        .into_owned()
}
/// Query parameters. Names match whatever their letter case.
#[derive(Default, Clone)]
pub struct Query(HashMap<String, Vec<String>>);
impl Query {
    pub fn parse(s: &str) -> Self {
        // Some clients encode the whole query as one piece
        let whole;
        let s = if !s.contains('=') && s.to_ascii_lowercase().contains("%3d") {
            whole = percent_decode_str(s).decode_utf8_lossy().into_owned();
            &whole
        } else {
            s
        };
        let mut m: HashMap<String, Vec<String>> = HashMap::new();
        for p in s.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            m.entry(decode(k).to_lowercase())
                .or_default()
                .push(decode(v));
        }
        Self(m)
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0
            .get(k)?
            .first()
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    }
    /// The names given, in lower case
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }
    pub fn set(&mut self, k: &str, v: String) {
        self.0.insert(k.into(), vec![v]);
    }
    /// Repeated, or one value split on commas
    pub fn list(&self, k: &str) -> Vec<String> {
        self.split(k, ',')
    }
    pub fn split(&self, k: &str, by: char) -> Vec<String> {
        self.0
            .get(k)
            .into_iter()
            .flatten()
            .flat_map(|v| v.split(by))
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect()
    }
    pub fn flag(&self, k: &str) -> Option<bool> {
        self.get(k).and_then(|v| v.to_lowercase().parse().ok())
    }
    /// Err for something that is not a number
    pub fn num(&self, k: &str) -> Result<Option<usize>, Response> {
        self.get(k)
            .map(|v| {
                v.parse::<i64>()
                    .map(|n| n.max(0) as usize)
                    .map_err(|_| invalid(k, v))
            })
            .transpose()
    }
}

/// Client="Web", Device="Phone", Token="..."
pub fn auth_parts(h: &HeaderMap) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(v) = h
        .get(header::AUTHORIZATION)
        .and_then(|v| std::str::from_utf8(v.as_bytes()).ok())
    else {
        return out;
    };
    let Some((scheme, rest)) = v.split_once(' ') else {
        return out;
    };
    if !scheme.eq_ignore_ascii_case("MediaBrowser") {
        return out;
    }
    let (mut quoted, mut start) = (false, 0);
    let mut parts = vec![];
    for (i, c) in rest.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => {
                parts.push(&rest[start..i]);
                start = i + 1
            }
            _ => {}
        }
    }
    parts.push(&rest[start..]);
    for p in parts {
        if let Some((k, v)) = p.split_once('=') {
            out.insert(k.trim().to_lowercase(), decode(v.trim().trim_matches('"')));
        }
    }
    out
}

/// One of the values an app names itself with, cut to the length that is kept. None when it is
/// absent or empty.
pub fn auth_part(auth: &HashMap<String, String>, k: &str) -> Option<String> {
    auth.get(k)
        .filter(|v| !v.is_empty())
        .map(|v| v.chars().take(200).collect())
}

pub fn reply(status: StatusCode, kind: &str, body: impl Into<Body>) -> Response {
    let mut r = Response::new(body.into());
    *r.status_mut() = status;
    if let Ok(v) = HeaderValue::from_str(kind) {
        r.headers_mut().insert(header::CONTENT_TYPE, v);
    }
    r
}
pub fn empty(status: StatusCode) -> Response {
    let mut r = Response::new(Body::empty());
    *r.status_mut() = status;
    r
}
pub fn ok(v: Value) -> Response {
    reply(
        StatusCode::OK,
        "application/json; charset=utf-8",
        v.to_string(),
    )
}
pub fn done() -> Response {
    empty(StatusCode::NO_CONTENT)
}
pub fn missing() -> Response {
    problem(
        StatusCode::NOT_FOUND,
        "Not Found",
        "https://tools.ietf.org/html/rfc9110#section-15.5.5",
        None,
    )
}
pub fn forbidden() -> Response {
    empty(StatusCode::FORBIDDEN)
}
pub fn unauthorized() -> Response {
    empty(StatusCode::UNAUTHORIZED)
}
pub fn invalid(field: &str, value: &str) -> Response {
    problem(
        StatusCode::BAD_REQUEST,
        "One or more validation errors occurred.",
        "https://tools.ietf.org/html/rfc9110#section-15.5.1",
        Some(json!({ field: [format!("The value '{value}' is not valid.")] })),
    )
}
fn problem(s: StatusCode, title: &str, kind: &str, errors: Option<Value>) -> Response {
    let mut v = json!({ "type": kind, "title": title, "status": s.as_u16() });
    if let Some(e) = errors {
        v["errors"] = e
    }
    reply(s, "application/json; charset=utf-8", v.to_string())
}

pub fn mime(p: &Path) -> &'static str {
    match p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "mp4" | "m4v" => "video/mp4",
        "mkv" => "video/x-matroska",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "ts" | "m2ts" | "mts" => "video/mp2t",
        "mpg" | "mpeg" | "vob" => "video/mpeg",
        "divx" => "video/x-msvideo",
        "asf" => "video/x-ms-asf",
        "wmv" => "video/x-ms-wmv",
        "ogv" => "video/ogg",
        "flv" => "video/x-flv",
        "3gp" => "video/3gpp",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "gif" => "image/gif",
        "ico" => "image/x-icon",
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "txt" => "text/plain; charset=utf-8",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "vtt" => "text/vtt; charset=utf-8",
        "srt" => "application/x-subrip; charset=utf-8",
        _ => "application/octet-stream",
    }
}
/// The part of a file a Range header asks for. Err = outside the file. None = send everything.
pub fn range(h: Option<&str>, len: u64) -> Result<Option<(u64, u64)>, ()> {
    let Some(r) = h.and_then(|h| h.trim().strip_prefix("bytes=")) else {
        return Ok(None);
    };
    if r.contains(',') {
        return Ok(None);
    }
    let Some((a, b)) = r.split_once('-') else {
        return Ok(None);
    };
    let (a, b) = (a.trim(), b.trim());
    let (from, to) = if a.is_empty() {
        let Ok(n) = b.parse::<u64>() else {
            return Ok(None);
        };
        if n == 0 {
            return Err(());
        }
        (len.saturating_sub(n), len.saturating_sub(1))
    } else {
        let Ok(a) = a.parse::<u64>() else {
            return Ok(None);
        };
        let to = if b.is_empty() {
            u64::MAX
        } else {
            match b.parse() {
                Ok(b) => b,
                Err(_) => return Ok(None),
            }
        };
        if to < a {
            return Ok(None);
        }
        (a, to.min(len.saturating_sub(1)))
    };
    if from >= len {
        Err(())
    } else {
        Ok(Some((from, to)))
    }
}
pub struct Send<'a> {
    pub method: &'a Method,
    pub headers: &'a HeaderMap,
    pub cache: &'static str,
    pub kind: Option<&'static str>,
    pub download: Option<String>,
    pub still: Option<Still>,
}
/// Whether the rest of a file may still be sent
pub type Still = Box<dyn FnMut() -> bool + std::marker::Send>;
pub async fn send_file(path: &Path, o: Send<'_>) -> Response {
    let Ok(f) = tokio::fs::File::open(path).await else {
        return missing();
    };
    send_open(f, path, o).await
}
/// The status and headers for something of `len` bytes, with what of it is to be sent: from and up
/// to. None when nothing is: the app has it already, asked for what is not there, or wants to know
/// about it only.
fn head_of(etag: &str, len: u64, kind: &str, o: &Send<'_>) -> (Response, Option<(u64, u64)>) {
    let head = |k| o.headers.get(k).and_then(|v: &HeaderValue| v.to_str().ok());
    let mut r = Response::new(Body::empty());
    let set = |r: &mut Response, k: header::HeaderName, v: &str| {
        if let Ok(v) = HeaderValue::from_str(v) {
            r.headers_mut().insert(k, v);
        }
    };
    set(&mut r, header::ETAG, etag);
    set(&mut r, header::CACHE_CONTROL, o.cache);
    if head(header::IF_NONE_MATCH).is_some_and(|v| {
        v.split(',')
            .any(|v| v.trim().trim_start_matches("W/") == etag)
    }) {
        *r.status_mut() = StatusCode::NOT_MODIFIED;
        return (r, None);
    }
    set(&mut r, header::ACCEPT_RANGES, "bytes");
    set(&mut r, header::CONTENT_TYPE, kind);
    if let Some(n) = &o.download {
        set(
            &mut r,
            header::CONTENT_DISPOSITION,
            &format!(
                "attachment; filename*=UTF-8''{}",
                percent_encoding::utf8_percent_encode(n, percent_encoding::NON_ALPHANUMERIC)
            ),
        );
    }
    let wanted = head(header::RANGE).filter(|_| head(header::IF_RANGE).is_none_or(|v| v == etag));
    let (from, to) = match range(wanted, len) {
        Err(()) => {
            set(&mut r, header::CONTENT_RANGE, &format!("bytes */{len}"));
            *r.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            return (r, None);
        }
        Ok(None) => (0, len),
        Ok(Some((a, b))) => {
            *r.status_mut() = StatusCode::PARTIAL_CONTENT;
            set(
                &mut r,
                header::CONTENT_RANGE,
                &format!("bytes {a}-{b}/{len}"),
            );
            (a, b + 1)
        }
    };
    set(&mut r, header::CONTENT_LENGTH, &(to - from).to_string());
    let body = (o.method != Method::HEAD).then_some((from, to));
    (r, body)
}
/// Sends what is held in memory, with the headers a file would have
pub fn send_bytes(bytes: &[u8], o: Send<'_>) -> Response {
    // A file's tag is made of its time and size. Here the content itself is at hand.
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    std::hash::Hasher::write(&mut hash, bytes);
    let len = bytes.len() as u64;
    let etag = format!("\"{:x}-{len:x}\"", std::hash::Hasher::finish(&hash));
    let kind = o.kind.unwrap_or("application/octet-stream");
    let (mut r, body) = head_of(&etag, len, kind, &o);
    if let Some((from, to)) = body {
        let part = Bytes::copy_from_slice(&bytes[from as usize..to as usize]);
        crate::metrics::sent(part.len() as u64);
        *r.body_mut() = Body::from(part);
    }
    r
}
/// Streams a file without holding it in memory.
pub async fn send_open(mut f: tokio::fs::File, path: &Path, o: Send<'_>) -> Response {
    let Ok(m) = f.metadata().await else {
        return missing();
    };
    if !m.is_file() {
        return missing();
    }
    let len = m.len();
    let etag = format!(
        "\"{:x}-{len:x}\"",
        m.modified().map(crate::util::to_ticks).unwrap_or(0)
    );
    let kind = o.kind.unwrap_or_else(|| mime(path));
    let (mut r, body) = head_of(&etag, len, kind, &o);
    let Some((from, to)) = body else {
        return r;
    };
    if from > 0 && f.seek(std::io::SeekFrom::Start(from)).await.is_err() {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    }
    // 256 KB at a time: few wake-ups, little memory
    *r.body_mut() = Body::from_stream(stream::unfold(
        (f, to - from, o.still),
        |(mut f, left, mut still)| async move {
            if left == 0 {
                return None;
            }
            if still.as_mut().is_some_and(|s| !s()) {
                return Some((
                    Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
                    (f, 0, None),
                ));
            }
            let mut b = bytes::BytesMut::with_capacity(left.min(256 * 1024) as usize);
            match (&mut f).take(left.min(256 * 1024)).read_buf(&mut b).await {
                Ok(0) => Some((
                    Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
                    (f, 0, None),
                )),
                Ok(n) => {
                    crate::metrics::sent(n as u64);
                    Some((
                        Ok::<Bytes, std::io::Error>(b.freeze()),
                        (f, left - n as u64, still),
                    ))
                }
                Err(e) => Some((Err(e), (f, 0, None))),
            }
        },
    ));
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        assert_eq!(range(None, 10), Ok(None));
        assert_eq!(range(Some("bytes=0-"), 10), Ok(Some((0, 9))));
        assert_eq!(range(Some("bytes=2-4"), 10), Ok(Some((2, 4))));
        assert_eq!(range(Some("bytes=5-99"), 10), Ok(Some((5, 9))));
        assert_eq!(range(Some("bytes=-3"), 10), Ok(Some((7, 9))));
        assert_eq!(range(Some("bytes=-30"), 10), Ok(Some((0, 9))));
        assert_eq!(range(Some("bytes=10-"), 10), Err(()));
        assert_eq!(range(Some("bytes=0-"), 0), Err(()));
        assert_eq!(range(Some("bytes=x-"), 10), Ok(None));
    }
    #[test]
    fn queries_and_headers() {
        let q = Query::parse("LIMIT=3&fields=A,B&Fields=C&name=The+Kid%21");
        assert_eq!(
            (
                q.num("limit").ok().flatten(),
                q.list("fields"),
                q.get("name")
            ),
            (
                Some(3),
                vec!["A".to_string(), "B".into(), "C".into()],
                Some("The Kid!")
            )
        );
        assert_eq!(Query::parse("a%3D1%26b%3D2").get("b"), Some("2"));
        let mut h = HeaderMap::new();
        h.insert(
            "authorization",
            "MediaBrowser Client=\"My, App\", Token=\"abc\", Device=\"a%20b\""
                .parse()
                .unwrap(),
        );
        let a = auth_parts(&h);
        assert_eq!(
            (
                a["client"].as_str(),
                a["token"].as_str(),
                a["device"].as_str()
            ),
            ("My, App", "abc", "a b")
        );
    }
}
