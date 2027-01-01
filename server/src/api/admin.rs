//! For administrators: this server's settings, updates, and finding the right title by hand.
use super::signed::Signed;
use super::work::work;
use super::{no, Ctx, Out};
use crate::http::{done, empty, missing, ok, reply, Query};
use crate::library::{Kind, Library};
use crate::prepare;
use crate::util::norm_id;
use crate::{addon, cache, live, speeds, App};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
use tokio::sync::Semaphore;

// Handlers: each answers one line of the route table in api.rs

/// Which sites a film or series can be looked up on
pub(super) fn id_sites(r: &Signed, id: &str) -> Out {
    r.admin()?;
    let i = norm_id(id)
        .and_then(|i| r.l.get(&i))
        .ok_or_else(|| Some(missing()))?;
    let kind = match i.kind {
        Kind::Movie => "Movie",
        Kind::Series => "Series",
        _ => return Ok(ok(json!([]))),
    };
    Ok(ok(json!([
        { "Name": "TheMovieDb", "Key": "Tmdb", "Type": kind },
        { "Name": "IMDb", "Key": "Imdb", "Type": kind },
    ])))
}

/// What the folder itself says about an item, which nothing found online replaces
pub(super) fn own_fields(r: &Signed, id: &str) -> Out {
    r.admin()?;
    let i = norm_id(id)
        .and_then(|i| r.l.get(&i))
        .ok_or_else(|| Some(missing()))?;
    let below = r.l.descendants(&i.id).iter().any(|x| !x.own.is_empty());
    Ok(ok(json!({ "Fields": i.own, "Below": below })))
}

/// This server's own settings, or the folders that can be chosen
pub(super) async fn settings(r: &Signed<'_>, what: &str) -> Out {
    r.admin()?;
    let (a, what, path) = (
        r.c.app.clone(),
        what.to_string(),
        r.c.q.get("path").unwrap_or("").to_string(),
    );
    let asked = tokio::task::spawn_blocking(move || {
        if what == "settings" {
            Ok(crate::settings::show(&a))
        } else {
            crate::settings::folders(&a, &path)
        }
    });
    Ok(answer(asked.await))
}

pub(super) async fn change_settings(r: &Signed<'_>) -> Out {
    r.admin()?;
    let (a, b) = (r.c.app.clone(), r.c.body.clone());
    let changed = tokio::task::spawn_blocking(move || crate::settings::change(&a, &b));
    Ok(answer(changed.await))
}

/// How the converter is doing
pub(super) fn converter(r: &Signed) -> Out {
    r.admin()?;
    Ok(ok(converter_status(r.c.app)))
}

/// Looks for the converter and tries it again. The answer does not wait for that.
pub(super) fn test_converter(r: &Signed) -> Out {
    r.admin()?;
    let a = r.c.app.clone();
    let claim = claim_converter(&a, addon::Job::Testing)?;
    std::thread::spawn(move || addon::look_for_one(&a, claim));
    Ok(ok(converter_status(r.c.app)))
}

/// Downloads an FFmpeg for this computer. The answer does not wait for that.
pub(super) fn install_converter(r: &Signed) -> Out {
    r.admin()?;
    let a = r.c.app.clone();
    let claim = claim_converter(&a, addon::Job::Downloading)?;
    if a.converter.uses_included() {
        return no(refused(
            "The converter that came with the server is in use, so there is nothing to install.",
        ));
    }
    if !a.converter.can_install() {
        return no(refused(addon::sentence(addon::NO_BUILD)));
    }
    std::thread::spawn(move || addon::add_one(&a, claim));
    Ok(ok(converter_status(r.c.app)))
}

/// Removes the added FFmpeg. One that was on the computer already stays.
pub(super) async fn remove_converter(r: &Signed<'_>) -> Out {
    r.admin()?;
    let a = r.c.app.clone();
    let claim = claim_converter(&a, addon::Job::Removing)?;
    // It waits for FFmpeg to end, for the disk, and for the look at what is left
    let removed = tokio::task::spawn_blocking(move || {
        let configured = a.config().ffmpeg_path.clone();
        let path = std::env::var_os("PATH");
        let close = |folder: &Path| live::close_using(&a, folder);
        a.converter.remove(&configured, path.as_deref(), close)?;
        a.unfit.lock().unwrap().clear();
        drop(claim);
        Ok(converter_status(&a))
    });
    Ok(answer(removed.await))
}

/// Forgets how fast pictures were converted, so that every size is tried again
pub(super) fn forget_speeds(r: &Signed) -> Out {
    r.admin()?;
    r.c.app.speeds.forget();
    Ok(ok(converter_status(r.c.app)))
}

/// Takes the converter's work, or says why that cannot be had
fn claim_converter(app: &App, job: addon::Job) -> Result<addon::Claim, Option<Response>> {
    if cfg!(target_os = "android") {
        return no(refused(addon::sentence(addon::PHONE)));
    }
    app.converter.claim(job).or_else(|why| no(refused(why)))
}

/// Refused, with the reason in words
fn refused(why: impl Into<String>) -> Response {
    answer(Ok(Err(why.into())))
}

fn converter_status(app: &App) -> Value {
    let mut status = app.converter.status(cfg!(target_os = "android"));
    // How fast this computer has converted pictures, by the height of their size
    let measured = app.converter.found().map_or_else(Vec::new, |found| {
        app.speeds.list(&found.identity, speeds::now_in_seconds())
    });
    status["Speeds"] = measured
        .into_iter()
        .map(|(height, speed, at, again)| {
            json!({
                "Height": height,
                "Speed": (speed * 100.0).round() / 100.0,
                "Measured": at,
                "TooSlow": again.is_some(),
                // Unix seconds: when the size is tried again, if it is too slow now
                "TriedAgain": again,
            })
        })
        .collect();
    status
}

/// What the cache holds
pub(super) async fn cache(r: &Signed<'_>) -> Out {
    r.admin()?;
    Ok(cache_report(r.c.app).await)
}

/// Empties the cache, or the part of it that the address names: `kind`, `owner`, `group`
pub(super) async fn empty_cache(r: &Signed<'_>) -> Out {
    r.admin()?;
    let filter = match cache_filter(&r.c.q) {
        Ok(f) => f,
        Err(why) => return no(refused(why)),
    };
    Ok(match r.c.app.cache.empty(filter).await {
        Ok(()) => cache_report(r.c.app).await,
        Err(why) => refused(why),
    })
}

pub(super) async fn pin_cached(r: &Signed<'_>, group: &str, pinned: bool) -> Out {
    r.admin()?;
    Ok(match r.c.app.cache.pin(group, pinned).await {
        Ok(()) => done(),
        Err(why) => refused(why),
    })
}

/// The cache's own report, with what only the rest of the server knows: which film each group is,
/// in words what its quality is, and what fills the cache here
async fn cache_report(app: &App) -> Response {
    let Some(report) = app.cache.report().await else {
        return empty(StatusCode::INTERNAL_SERVER_ERROR);
    };
    let library = app.library();
    let mut all = json!(report);
    for (group, told) in report.groups.iter().zip(
        all["Groups"]
            .as_array_mut()
            .expect("the groups of a report are a list"),
    ) {
        told["Name"] = json!(film_name(&library, &group.owner));
        let seen = cache::transcode::seen(&group.key);
        told["Width"] = json!(seen.as_ref().map(|s| s.width));
        told["Height"] = json!(seen.as_ref().map(|s| s.height));
        told["BitRate"] = json!(seen.as_ref().map(|s| s.bit_rate));
        told["HasSound"] = json!(seen.as_ref().map(|s| s.sound));
    }
    // Converting a picture fills it: the phone's chip, or an FFmpeg that can. Whether the owner has
    // converting switched off is in the settings.
    let filled_by = if app.control.is_some() {
        Some("phone")
    } else {
        live::converts_pictures(app).then_some("ffmpeg")
    };
    all["FilledBy"] = json!(filled_by);
    ok(all)
}

/// The item's name, an episode's after its series'. None when it is no longer in the library.
fn film_name(library: &Library, id: &str) -> Option<String> {
    let item = library.get(id)?;
    let series = item.series.as_deref().and_then(|s| library.get(s));
    Some(match series {
        Some(series) => format!("{} - {}", series.name, item.name),
        None => item.name.clone(),
    })
}

/// Anything that is not understood is refused: a slip must never empty more than was meant
fn cache_filter(q: &Query) -> Result<cache::Filter, String> {
    let mut filter = cache::Filter::default();
    for name in q.names() {
        // The sign-in may come in the address too
        if matches!(name, "apikey" | "api_key") {
            continue;
        }
        let value = q.get(name).ok_or_else(|| format!("{name} is empty."))?;
        let not_valid = || format!("{name} is not valid.");
        match name {
            "kind" if cache::KINDS.contains(&value) => filter.kind = Some(value.into()),
            "owner" => filter.owner = Some(norm_id(value).ok_or_else(not_valid)?),
            "group" => filter.group = Some(norm_id(value).ok_or_else(not_valid)?),
            "kind" => return Err(not_valid()),
            _ => return Err(format!("There is no {name} to empty by.")),
        }
    }
    Ok(filter)
}

pub(super) fn update(r: &Signed) -> Out {
    r.admin()?;
    Ok(ok(crate::update::show(r.c.app, None)))
}

pub(super) async fn check_update(r: &Signed<'_>) -> Out {
    r.admin()?;
    let a = r.c.app.clone();
    let checked = tokio::task::spawn_blocking(move || crate::update::check_by_hand(&a));
    Ok(answer(checked.await))
}

/// Removes the smaller versions that were made of films
pub(super) async fn delete_prepared(r: &Signed<'_>) -> Out {
    r.admin()?;
    // Otherwise the phone would begin again at once
    let a = r.c.app.clone();
    let cleared = tokio::task::spawn_blocking(move || {
        crate::settings::change(&a, &json!({ "prepare": false }))?;
        prepare::clear(&a.dir)?;
        Ok(json!({}))
    });
    Ok(answer(cleared.await))
}

pub(super) fn sorry(s: StatusCode, t: impl Into<String>) -> Response {
    reply(s, "text/plain", t.into())
}

pub(super) fn stopped(s: crate::details::Stop) -> Response {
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

pub(super) async fn identify(c: &Ctx<'_>, kind: &str) -> Response {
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
pub(super) async fn apply(c: &Ctx<'_>, id: &str) -> Response {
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

pub(super) fn answer(r: Result<Result<Value, String>, tokio::task::JoinError>) -> Response {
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
