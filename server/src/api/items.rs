//! Browsing: the libraries, lists of films and series, one item, search, genres and people.
use super::signed::{none, Signed};
use super::{no, Out};
use crate::dto::Want;
use crate::http::{done, empty, invalid, missing, ok, Query};
use crate::library::{Item, Kind};
use crate::util::{dashed, md5_hex, norm_id};
use crate::{dto, query, App};
use axum::http::StatusCode;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

// Handlers: each answers one line of the route table in api.rs

/// The libraries, as the first screen shows them
pub(super) fn views(r: &Signed) -> Out {
    let l = &r.l;
    let v: Vec<_> = l.views().collect();
    let n = v.len();
    let all = v
        .into_iter()
        .map(|i| dto::item(r.c.app, l, i, Some(&r.data), &Want::all()))
        .collect();
    Ok(ok(dto::page(all, n, 0)))
}

pub(super) fn grouping_options(r: &Signed) -> Out {
    let all: Vec<_> =
        r.l.views()
            .map(|v| json!({ "Name": v.name, "Id": v.id }))
            .collect();
    Ok(ok(all.into()))
}

/// How a list is sorted and shown, kept for each user and app. `page`: which list, from the
/// address.
pub(super) fn display_preferences(r: &Signed, m: &str, page: &str) -> Out {
    let c = r.c;
    let store = &c.app.store;
    let user = &r.user;
    let client: String = c.q.get("client").unwrap_or("").chars().take(60).collect();
    let key = format!(
        "{}:{}:{}",
        user.id,
        client,
        page.chars().take(100).collect::<String>()
    );
    if m == "POST" {
        if !c.body.is_object() {
            return no(invalid("body", ""));
        }
        return Ok(if store.set_pref(&user.id, &key, &c.body) {
            done()
        } else {
            empty(StatusCode::PAYLOAD_TOO_LARGE)
        });
    }
    let mut v = json!({
        "SortBy": "SortName",
        "RememberIndexing": false,
        "PrimaryImageHeight": 250,
        "PrimaryImageWidth": 250,
        "CustomPrefs": {},
        "ScrollDirection": "Horizontal",
        "ShowBackdrop": true,
        "RememberSorting": false,
        "SortOrder": "Ascending",
        "ShowSidebar": false,
    });
    if let Some(Value::Object(o)) = store.pref(&key) {
        v.as_object_mut().unwrap().extend(o)
    }
    v["Id"] = dashed(&norm_id(page).unwrap_or_else(|| md5_hex(page))).into();
    v["Client"] = client.into();
    Ok(ok(v))
}

/// The list behind most screens: the address says which items, in what order
pub(super) fn items(r: &Signed) -> Out {
    let q = &r.c.q;
    let inc = q.list("includeitemtypes");
    // Asking only for kinds this server does not have
    let known = |t: &String| Kind::ALL.iter().any(|k| k.name().eq_ignore_ascii_case(t));
    if !inc.is_empty() && !inc.iter().any(known) {
        return Ok(none());
    }
    Ok(r.list(query::select(&r.l, &r.data, q)))
}

pub(super) fn counts(r: &Signed) -> Out {
    let n = |k| r.l.items().filter(|i| i.kind == k).count();
    let (a, b, e) = (n(Kind::Movie), n(Kind::Series), n(Kind::Episode));
    let music = n(Kind::MusicVideo);
    // As in Jellyfin, home videos and folders have no number of their own, but count in all
    let other = n(Kind::Video) + n(Kind::Folder);
    Ok(ok(json!({
        "MovieCount": a,
        "SeriesCount": b,
        "EpisodeCount": e,
        "ArtistCount": 0,
        "ProgramCount": 0,
        "TrailerCount": 0,
        "SongCount": 0,
        "AlbumCount": 0,
        "MusicVideoCount": music,
        "BoxSetCount": 0,
        "BookCount": 0,
        "AudioBookCount": 0,
        "ItemCount": a + b + e + music + other,
    })))
}

/// What was added last
pub(super) fn latest(r: &Signed) -> Out {
    let (q, l, data) = (&r.c.q, &r.l, &r.data);
    let parent = q.get("parentid").and_then(norm_id);
    let hide = q.flag("isplayed") == Some(false)
        || q.flag("isplayed").is_none()
            && r.user.config["HidePlayedInLatest"]
                .as_bool()
                .unwrap_or(true);
    let in_parent = |i: &Item| {
        parent
            .as_ref()
            .is_none_or(|p| i.view == *p || i.series.as_ref() == Some(p))
    };
    let mut v: Vec<&Item> = l
        .items()
        .filter(|i| !i.kind.folder() && in_parent(i) && !(hide && query::played(l, data, i)))
        .collect();
    v.sort_by_key(|i| std::cmp::Reverse(i.created));
    // Several new episodes of a series are shown as the series
    let mut count = std::collections::HashMap::new();
    v.iter()
        .filter_map(|i| i.series.as_ref())
        .for_each(|s| *count.entry(s.clone()).or_insert(0) += 1);
    let mut seen = HashSet::new();
    let v: Vec<_> = v
        .into_iter()
        .filter_map(|i| match &i.series {
            Some(s) if q.flag("groupitems") != Some(false) && count[s] > 1 => {
                seen.insert(s.clone()).then(|| l.get(s)).flatten()
            }
            _ => Some(i),
        })
        .take(r.limit.unwrap_or(20))
        .collect();
    let all: Vec<_> = v
        .into_iter()
        .map(|i| {
            let mut d = dto::item(r.c.app, l, i, Some(data), &r.want);
            if let Some(n) = count.get(&i.id) {
                d["ChildCount"] = (*n).into()
            }
            d
        })
        .collect();
    Ok(ok(all.into()))
}

/// What was started and not finished
pub(super) fn resume(r: &Signed) -> Out {
    let (q, l, data) = (&r.c.q, &r.l, &r.data);
    let parent = q.get("parentid").and_then(norm_id);
    let media = q.list("mediatypes");
    if !media.is_empty() && !media.iter().any(|m| m.eq_ignore_ascii_case("video")) {
        return Ok(none());
    }
    let started = |i: &Item| data.get(&i.id).is_some_and(|d| d.position > 0);
    let in_parent = |i: &Item| {
        parent
            .as_ref()
            .is_none_or(|p| i.view == *p || i.series.as_ref() == Some(p))
    };
    let mut v: Vec<&Item> = l.items().filter(|i| started(i) && in_parent(i)).collect();
    v.sort_by_key(|i| std::cmp::Reverse(data[&i.id].last_played));
    Ok(r.list(v))
}

pub(super) fn next_up(r: &Signed) -> Out {
    Ok(r.list(query::next_up(&r.l, &r.data, &r.c.q)))
}

pub(super) fn seasons(r: &Signed, id: &str) -> Out {
    let i = r.find(id)?;
    let mut v: Vec<_> =
        r.l.children(&i.id)
            .filter(|x| x.kind == Kind::Season)
            .collect();
    v.sort_by_key(|x| x.index);
    Ok(r.list(v))
}

pub(super) fn episodes(r: &Signed, id: &str) -> Out {
    let q = &r.c.q;
    let i = r.find(id)?;
    let mut v = r.l.episodes(&i.id);
    if let Some(x) = q.get("seasonid").and_then(norm_id) {
        v.retain(|e| e.season.as_deref() == Some(&x))
    }
    if let Some(n) = q.num("season").map_err(Some)? {
        v.retain(|e| e.parent_index == Some(n as i64))
    }
    if q.flag("ismissing") == Some(true) {
        v.clear()
    }
    if let Some(a) = q.get("adjacentto").and_then(norm_id) {
        let at = v.iter().position(|e| e.id == a);
        v = at
            .map(|n| v[n.saturating_sub(1)..(n + 2).min(v.len())].to_vec())
            .unwrap_or_default()
    }
    if let Some(a) = q.get("startitemid").and_then(norm_id) {
        let at = v.iter().position(|e| e.id == a).unwrap_or(0);
        v.drain(..at);
    }
    Ok(r.list(v))
}

/// The folder above all libraries
pub(super) fn root(r: &Signed) -> Out {
    Ok(ok(json!({
        "Name": "Media Folders",
        "ServerId": r.c.app.store.server_id,
        "Id": md5_hex("root"),
        "Type": "UserRootFolder",
        "IsFolder": true,
        "ChildCount": r.l.views().count(),
        "ImageTags": {},
        "BackdropImageTags": [],
    })))
}

pub(super) fn suggestions(r: &Signed) -> Out {
    let mut v: Vec<_> =
        r.l.items()
            .filter(|i| i.kind == Kind::Movie || i.kind == Kind::Series)
            .collect();
    let mut random = Query::default();
    random.set("sortby", "Random".into());
    query::sort(&r.l, &r.data, &random, &mut v);
    Ok(r.list(v))
}

/// What a list can be narrowed down by. `old`: the answer of the older address, /Items/Filters.
pub(super) fn filters(r: &Signed, old: bool) -> Out {
    let q = &r.c.q;
    let mut one = Query::default();
    for k in ["parentid", "includeitemtypes"] {
        if q.get(k).is_some() {
            one.set(k, q.list(k).join(","))
        }
    }
    one.set("recursive", "true".into());
    let v = query::select(&r.l, &r.data, &one);
    // Every value that occurs, sorted, each one once
    let set = |f: &dyn Fn(&Item) -> Vec<String>| {
        let mut o: Vec<String> = v.iter().flat_map(|i| f(i)).collect();
        o.sort();
        o.dedup();
        o
    };
    let genres = set(&|i| i.genres.clone());
    // The languages of the sound or subtitle tracks
    let lang = |k: &'static str| {
        let languages = set(&move |i| {
            i.probe
                .tracks
                .iter()
                .filter(|t| t.kind == k)
                .filter_map(|t| t.lang.clone())
                .chain(
                    i.subs
                        .iter()
                        .filter(|_| k == "Subtitle")
                        .filter_map(|s| s.lang.clone()),
                )
                .collect()
        });
        languages
            .into_iter()
            .map(|c| json!({ "Name": format!("{} ({c})", dto::language(&c)), "Value": c }))
            .collect::<Vec<_>>()
    };
    let years: Vec<i64> = set(&|i| i.year.iter().map(|y| format!("{y:04}")).collect())
        .iter()
        .filter_map(|y| y.parse().ok())
        .collect();
    let mut o = json!({
        "Tags": set(&|i| i.tags.clone()),
        "OfficialRatings": set(&|i| i.official.iter().cloned().collect()),
        "Years": years,
    });
    if old {
        o["Genres"] = genres.into()
    } else {
        o["Genres"] = genres
            .iter()
            .map(|g| json!({ "Name": g, "Id": dto::named_id("Genre", g) }))
            .collect::<Vec<_>>()
            .into();
        o["AudioLanguages"] = lang("Audio").into();
        o["SubtitleLanguages"] = lang("Subtitle").into();
    }
    Ok(ok(o))
}

/// Genres, studios or people: all of them, or the one called `name`
pub(super) fn names(r: &Signed, what: &str, name: Option<&str>) -> Out {
    let q = &r.c.q;
    let app = r.c.app;
    let kind = match what {
        "genres" => "Genre",
        "studios" => "Studio",
        _ => "Person",
    };
    let mut from = Query::default();
    for k in ["parentid", "includeitemtypes"] {
        if q.get(k).is_some() {
            from.set(k, q.list(k).join(","))
        }
    }
    from.set("recursive", "true".into());
    let (yes, not) = (q.list("persontypes"), q.list("excludepersontypes"));
    let term = q.get("searchterm").map(query::fold);
    // Each name, with the number of items that have it
    let mut names = std::collections::BTreeMap::new();
    for i in query::select(&r.l, &r.data, &from) {
        let mut add = |n: &String| {
            if term
                .as_ref()
                .is_none_or(|t| query::fold(n).contains(t.trim()))
            {
                *names.entry(n.clone()).or_insert(0) += 1
            }
        };
        match kind {
            "Genre" => i.genres.iter().for_each(add),
            "Studio" => i.studios.iter().for_each(add),
            _ => i
                .people
                .iter()
                .filter(|p| (yes.is_empty() || yes.contains(&p.kind)) && !not.contains(&p.kind))
                .for_each(|p| add(&p.name)),
        }
    }
    if let Some(name) = name {
        let n = names
            .into_iter()
            .find(|n| n.0.eq_ignore_ascii_case(name))
            .ok_or_else(|| Some(missing()))?;
        return Ok(ok(by_name(app, kind, &n.0, n.1)));
    }
    let (v, n, st) = query::page(names.into_iter().collect(), r.start, r.limit);
    let all = v
        .into_iter()
        .map(|(n, k)| by_name(app, kind, &n, k))
        .collect();
    Ok(ok(dto::page(all, n, st)))
}

/// Films here have no theme songs or videos. These are the two shapes apps expect.
pub(super) fn theme_media(id: &str) -> Out {
    let e = json!({ "OwnerId": id, "Items": [], "TotalRecordCount": 0, "StartIndex": 0 });
    Ok(ok(json!({
        "ThemeVideosResult": e,
        "ThemeSongsResult": e,
        "SoundtrackSongsResult": e,
    })))
}

pub(super) fn themes(id: &str) -> Out {
    Ok(ok(json!({
        "OwnerId": id,
        "Items": [],
        "TotalRecordCount": 0,
        "StartIndex": 0,
    })))
}

/// There is no live television here
pub(super) fn live_tv() -> Out {
    Ok(ok(json!({
        "Services": [],
        "IsEnabled": false,
        "EnabledUsers": [],
    })))
}

pub(super) fn search_hints(r: &Signed) -> Out {
    let l = &r.l;
    let mut one = r.c.q.clone();
    one.set("recursive", "true".into());
    let (v, n, _) = query::page(query::select(l, &r.data, &one), r.start, r.limit);
    let hints: Vec<_> = v
        .iter()
        .map(|i| {
            let mut h = json!({
                "ItemId": i.id,
                "Id": i.id,
                "Name": i.name,
                "Type": i.kind.name(),
                "IsFolder": i.kind.folder(),
                "MediaType": if i.kind.folder() { "Unknown" } else { "Video" },
                "RunTimeTicks": i.ticks(),
                "Artists": [],
            });
            if let Some(p) = &i.primary {
                h["PrimaryImageTag"] = l.tag(p).into()
            }
            if let Some(y) = i.year {
                h["ProductionYear"] = y.into()
            }
            h
        })
        .collect();
    Ok(ok(json!({ "SearchHints": hints, "TotalRecordCount": n })))
}

/// One item with all there is to say about it
pub(super) fn item(r: &Signed, id: &str) -> Out {
    let Some(id) = norm_id(id) else {
        return no(invalid("itemId", id));
    };
    let (app, l) = (r.c.app, &r.l);
    Ok(match (l.get(&id), query::named(l, &id)) {
        (Some(i), _) => ok(dto::item(app, l, i, Some(&r.data), &Want::all())),
        (None, Some((k, n))) => ok(by_name(app, k, &n, 0)),
        _ => missing(),
    })
}

/// The folders an item is in, nearest first
pub(super) fn ancestors(r: &Signed, id: &str) -> Out {
    let l = &r.l;
    let mut v = vec![];
    let mut i = r.find(id)?;
    while let Some(p) = l.get(&i.parent) {
        v.push(dto::item(r.c.app, l, p, Some(&r.data), &Want::all()));
        i = p
    }
    Ok(ok(v.into()))
}

pub(super) fn similar(r: &Signed, id: &str) -> Out {
    let Some(i) = norm_id(id).and_then(|i| r.l.get(&i)) else {
        return Ok(none());
    };
    Ok(r.list(query::similar(&r.l, i)))
}

/// Which pictures an item has
pub(super) fn image_list(r: &Signed, id: &str) -> Out {
    let l = &r.l;
    let i = r.find(id)?;
    let pictures = [
        ("Primary", &i.primary),
        ("Backdrop", &i.backdrop),
        ("Logo", &i.logo),
        ("Thumb", &i.thumb),
    ];
    let mut v = json!(pictures
        .iter()
        .filter_map(|(k, x)| {
            x.as_ref().map(|x| {
                json!({
                    "ImageType": k,
                    "ImageTag": l.tag(x),
                    "Path": x.path.to_string_lossy(),
                    "Height": 0,
                    "Width": 0,
                    "Size": 0,
                })
            })
        })
        .collect::<Vec<_>>());
    if !l.places {
        v.as_array_mut()
            .unwrap()
            .iter_mut()
            .for_each(dto::hide_places)
    }
    Ok(ok(v))
}

pub(super) fn by_name(app: &App, kind: &str, name: &str, n: usize) -> Value {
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
            json!({
                "PlaybackPositionTicks": 0,
                "PlayCount": 0,
                "IsFavorite": false,
                "Played": false,
                "Key": format!("{kind}-{name}"),
                "ItemId": id,
            }),
        ),
    ] {
        m.insert(k.into(), v);
    }
    if n > 0 {
        m.insert("ChildCount".into(), n.into());
    }
    Value::Object(m)
}
