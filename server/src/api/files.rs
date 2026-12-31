//! Sending what is on disk: films, subtitles, pictures, and films that are cut into pieces.
use super::tickets::{new_ticket, ticket_fits};
use super::work::work;
use super::Ctx;
use crate::disc;
use crate::http::{
    empty, mime, missing, reply, send_bytes, send_file, send_open, unauthorized, Send,
};
use crate::library::{ext, Item};
use crate::util::{dashed, log, norm_id, tick};
use crate::{pack, prepare, subtitles, App};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::Response;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Semaphore;

pub(super) async fn media_file(c: &Ctx<'_>, s: &[&str]) -> Option<Response> {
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
                    b.and_then(|b| subtitles::write(&subtitles::read(&b, None), &format))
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
                subtitles::write(&subtitles::read(&b, sub.lang.as_deref()), &format)
                    .map_or_else(missing, |(k, t)| reply(StatusCode::OK, k, t)),
            );
        }
        _ => return None,
    };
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
        let name = i.path.file_name().unwrap_or_default().to_string_lossy();
        match disc::title(&i.path) {
            Some(title) => format!("{title}.{}", ext(&i.path)),
            None => name.into_owned(),
        }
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
pub(super) async fn opened(app: &Arc<App>, p: &std::path::Path) -> Option<tokio::fs::File> {
    let (a, p) = (app.clone(), p.to_path_buf());
    tokio::task::spawn_blocking(move || a.open(&p))
        .await
        .ok()
        .flatten()
        .map(Into::into)
}

/// A text file as a whole, up to 10 MB
pub(super) async fn small(f: Option<tokio::fs::File>) -> Option<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let (f, mut b) = (f?, vec![]);
    if !f.metadata().await.ok()?.is_file() {
        return None;
    }
    f.take((10 << 20) + 1).read_to_end(&mut b).await.ok()?;
    (b.len() <= 10 << 20).then_some(b)
}

/// The film in pieces: either it came that way, or a smaller version was prepared
/// A list during which the server has died is not read here either.
pub(super) fn pack_path(app: &App, i: &Item) -> Option<PathBuf> {
    if pack::is_list(&i.path) {
        (!app.library().left.contains(&i.path)).then(|| i.path.clone())
    } else {
        prepare::ready(&app.dir, i)
    }
}

pub(super) fn pack_address(
    app: &App,
    i: &Item,
    ticket: &str,
    sound: Option<usize>,
) -> Option<String> {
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
pub(super) async fn pack_file(c: &Ctx<'_>, i: &Item, name: &str) -> Response {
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

/// A poster or background picture of an item. No sign-in is asked for here: the request's library
/// was chosen by the tag in the address (see `route`).
pub(super) async fn picture(c: &Ctx<'_>, id: &str, kind: &str) -> Response {
    let i = norm_id(id).and_then(|i| c.l.get(&i));
    let x = i.and_then(|i| match kind {
        "primary" => i.primary.as_ref(),
        "backdrop" => i.backdrop.as_ref(),
        "logo" => i.logo.as_ref(),
        "thumb" => i.thumb.as_ref(),
        _ => None,
    });
    let Some(x) = x else { return missing() };
    let asked = c.q.get("tag").and_then(|t| t.split('-').next());
    let cache = if asked == Some(&x.tag) {
        "private, max-age=31536000, immutable"
    } else {
        "private, max-age=3600"
    };
    let Some(f) = opened(c.app, &x.path).await else {
        return missing();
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

/// A list or a piece of a film that is cut into pieces: /Videos/{id}/pack/{ticket}/...
/// The ticket in the address stands in for a sign-in.
pub(super) async fn pack_piece(c: &Ctx<'_>, method: &str, id: &str, raw: &[String]) -> Response {
    let film = norm_id(id).filter(|i| ticket_fits(&raw[3], i, tick()));
    match film.and_then(|i| c.l.get(&i).cloned()) {
        Some(i) if method == "GET" => pack_file(c, &i, &raw[4..].join("/")).await,
        _ => unauthorized(),
    }
}

/// How a piece of a converted film is sent, wherever it comes from
fn as_piece<'a>(c: &'a Ctx<'_>) -> Send<'a> {
    Send {
        method: &c.parts.method,
        headers: &c.parts.headers,
        cache: "no-store",
        kind: Some("video/mp4"),
        download: None,
        still: None,
    }
}
/// A list or a piece of a film that is converted while it is watched:
/// /Videos/{id}/live/{ticket}/...
pub(super) async fn live_piece(c: &Ctx<'_>, method: &str, id: &str, raw: &[String]) -> Response {
    if method != "GET"
        || !norm_id(id).is_some_and(|i| ticket_fits(&raw[3], &i, tick()) && c.l.get(&i).is_some())
    {
        return unauthorized();
    }
    match crate::live::get(c.app, &raw[3], &raw[4]).await {
        crate::live::Answer::List(t) => reply(StatusCode::OK, "application/vnd.apple.mpegurl", t),
        crate::live::Answer::File(p) => send_file(&p, as_piece(c)).await,
        crate::live::Answer::Stored(file, p) => send_open(file, &p, as_piece(c)).await,
        crate::live::Answer::Held(bytes) => send_bytes(&bytes, as_piece(c)),
        crate::live::Answer::Missing => missing(),
        crate::live::Answer::Late => empty(StatusCode::SERVICE_UNAVAILABLE),
        crate::live::Answer::Broken => empty(StatusCode::INTERNAL_SERVER_ERROR),
    }
}
