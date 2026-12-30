//! Finding, filtering and ordering items.
use crate::{
    dto::{named_id, ARTIST},
    http::Query,
    library::*,
    store::UserData,
    util::*,
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};

pub type Data = HashMap<String, UserData>;
fn has(v: &[String], s: &str) -> bool {
    v.iter().any(|x| x.eq_ignore_ascii_case(s))
}
/// Lower case without accents, so that "amelie" finds "Amélie"
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            '’' => '\'',
            c => c,
        })
        .collect()
}
pub fn played(l: &Library, d: &Data, i: &Item) -> bool {
    match i.kind {
        Kind::Series | Kind::Season => {
            let mut e = l
                .descendants(&i.id)
                .into_iter()
                .filter(|e| e.kind == Kind::Episode)
                .peekable();
            e.peek().is_some() && e.all(|e| d.get(&e.id).is_some_and(|x| x.played))
        }
        // As in Jellyfin, a folder with no video in it has nothing left to watch
        Kind::Folder => l
            .descendants(&i.id)
            .into_iter()
            .filter(|v| !v.kind.folder())
            .all(|v| d.get(&v.id).is_some_and(|x| x.played)),
        _ => d.get(&i.id).is_some_and(|x| x.played),
    }
}
fn wanted(l: &Library, d: &Data, q: &Query, i: &Item) -> bool {
    let none = UserData::default();
    let u = d.get(&i.id).unwrap_or(&none);
    let any = |k: &str, by: char, f: &dyn Fn(&str) -> bool| {
        let v = q.split(k, by);
        v.is_empty() || v.iter().any(|x| f(x))
    };
    let ids = |k: &str| -> Vec<String> { q.id_list(k) };
    let inc = q.list("includeitemtypes");
    if !inc.is_empty() && !has(&inc, i.kind.name())
        || has(&q.list("excludeitemtypes"), i.kind.name())
    {
        return false;
    }
    let media = q.list("mediatypes");
    if !media.is_empty() && (i.kind.folder() || !has(&media, "Video")) {
        return false;
    }
    if let Some(t) = q.get("searchterm") {
        if !fold(&i.name).contains(fold(t).trim()) {
            return false;
        }
    }
    let first = |s: &str| i.sort.cmp(&s.to_lowercase());
    if q.get("namestartswith")
        .is_some_and(|s| !i.sort.starts_with(&s.to_lowercase()))
        || q.get("namestartswithorgreater")
            .is_some_and(|s| first(s).is_lt())
        || q.get("namelessthan").is_some_and(|s| first(s).is_ge())
    {
        return false;
    }
    let g = ids("genreids");
    let s = ids("studioids");
    let p = ids("personids");
    let a = ids("artistids");
    if !a.is_empty() && !i.artists.iter().any(|x| a.contains(&named_id(ARTIST, x)))
        || !g.is_empty() && !i.genres.iter().any(|x| g.contains(&named_id("Genre", x)))
        || !s.is_empty() && !i.studios.iter().any(|x| s.contains(&named_id("Studio", x)))
        || !p.is_empty()
            && !i
                .people
                .iter()
                .any(|x| p.contains(&named_id("Person", &x.name)))
    {
        return false;
    }
    if !any("genres", '|', &|x| has(&i.genres, x))
        || !any("studios", '|', &|x| has(&i.studios, x))
        || !any("tags", '|', &|x| has(&i.tags, x))
        || !any("officialratings", '|', &|x| {
            i.official.as_deref() == Some(x)
        })
        || !any("years", ',', &|x| {
            i.year.map(|y| y.to_string()).as_deref() == Some(x)
        })
    {
        return false;
    }
    if !any("person", '\0', &|x| {
        i.people.iter().any(|p| p.name.eq_ignore_ascii_case(x))
    }) {
        return false;
    }
    let lang = |k: &str, kind: &str| {
        any(k, ',', &|x| {
            i.probe
                .tracks
                .iter()
                .any(|t| t.kind == kind && t.lang.as_deref() == Some(x))
                || kind == "Subtitle" && i.subs.iter().any(|s| s.lang.as_deref() == Some(x))
        })
    };
    if !lang("audiolanguages", "Audio") || !lang("subtitlelanguages", "Subtitle") {
        return false;
    }
    let is = |k: &str, v: bool| q.flag(k).is_none_or(|w| w == v);
    // Jellyfin's four values; it drops any other word, and so no filter is left of those alone
    let types: Vec<String> = q
        .list("videotypes")
        .into_iter()
        .filter(|t| {
            ["videofile", "iso", "dvd", "bluray"]
                .iter()
                .any(|k| t.eq_ignore_ascii_case(k))
        })
        .collect();
    let of_a_type = |v: &Item| !v.kind.folder() && has(&types, crate::disc::video_type(&v.path));
    // As in Jellyfin, a folder or series is of a type if a video below it is
    if !types.is_empty()
        && !of_a_type(i)
        && !(i.kind.folder() && l.descendants(&i.id).into_iter().any(of_a_type))
    {
        return false;
    }
    let video = i.probe.tracks.iter().find(|t| t.kind == "Video");
    if q.flag("isplayed").is_some_and(|w| w != played(l, d, i))
        || !is("isfavorite", u.favorite)
        || !is("isfolder", i.kind.folder())
        || !is("ishd", video.is_some_and(|v| v.width >= 1200))
        || !is("is4k", video.is_some_and(|v| v.width >= 3000))
        || !is(
            "hassubtitles",
            !i.subs.is_empty()
                || i.probe
                    .tracks
                    .iter()
                    .any(|t| crate::embedded::text(&t.codec)),
        )
        || !is("hasoverview", i.overview.is_some())
        || !is("hastmdbid", i.ids.contains_key("Tmdb"))
        || !is("hasimdbid", i.ids.contains_key("Imdb"))
        || !is("ismissing", false)
        || !is("isunaired", false)
        // None of these is recorded: no item has one
        || !is("is3d", false)
        || !is("hastrailer", false)
        || !is("hasspecialfeature", false)
        || !is("hasthemesong", false)
        || !is("hasthemevideo", false)
        || !is("ismovie", i.kind == Kind::Movie)
        || !is("isseries", i.kind == Kind::Series)
    {
        return false;
    }
    for f in q.list("filters") {
        if !match f.to_lowercase().as_str() {
            "isplayed" => played(l, d, i),
            "isunplayed" => !played(l, d, i),
            "isfavorite" | "isfavoriteorlikes" | "likes" => u.favorite,
            "isresumable" => u.position > 0,
            "isfolder" => i.kind.folder(),
            "isnotfolder" => !i.kind.folder(),
            _ => true,
        } {
            return false;
        }
    }
    let num = |k: &str| q.get(k).and_then(|v| v.parse::<f64>().ok());
    if num("mincommunityrating").is_some_and(|m| i.rating.unwrap_or(0.0) < m)
        || num("mincriticrating").is_some_and(|m| i.critic.unwrap_or(0.0) < m)
        || num("parentindexnumber").is_some_and(|n| i.parent_index != Some(n as i64))
        || num("indexnumber").is_some_and(|n| i.index != Some(n as i64))
    {
        return false;
    }
    let date = |k: &str| q.get(k).and_then(parse_date);
    if date("minpremieredate").is_some_and(|m| i.premiere.is_none_or(|p| p < m))
        || date("maxpremieredate").is_some_and(|m| i.premiere.is_none_or(|p| p > m))
    {
        return false;
    }
    any("imagetypes", ',', &|x| match x.to_lowercase().as_str() {
        "primary" => i.primary.is_some(),
        "backdrop" => i.backdrop.is_some(),
        "logo" => i.logo.is_some(),
        "thumb" => i.thumb.is_some(),
        _ => false,
    }) && any("seriesstatus", ',', &|x| {
        i.kind == Kind::Series && x.eq_ignore_ascii_case("Ended")
    })
}
impl Query {
    /// Ids, separated by commas or bars, in one form
    fn id_list(&self, k: &str) -> Vec<String> {
        self.list(k)
            .iter()
            .flat_map(|v| v.split('|'))
            .filter_map(norm_id)
            .collect()
    }
}
fn order(l: &Library, d: &Data, key: &str, a: &Item, b: &Item) -> Ordering {
    let u = |i: &Item| d.get(&i.id).cloned().unwrap_or_default();
    let f = |x: Option<f64>, y: Option<f64>| x.unwrap_or(-1.0).total_cmp(&y.unwrap_or(-1.0));
    let series = |i: &Item| {
        i.series
            .as_deref()
            .and_then(|s| l.get(s))
            .map_or_else(|| i.sort.clone(), |s| s.sort.clone())
    };
    match key {
        "datecreated" | "datelastcontentadded" => a.created.cmp(&b.created),
        "premieredate" => a.premiere.cmp(&b.premiere).then(a.year.cmp(&b.year)),
        "productionyear" => a.year.cmp(&b.year),
        "communityrating" => f(a.rating, b.rating),
        "criticrating" => f(a.critic, b.critic),
        "runtime" => a.ticks().cmp(&b.ticks()),
        "dateplayed" | "seriesdateplayed" => u(a).last_played.cmp(&u(b).last_played),
        "playcount" => u(a).count.cmp(&u(b).count),
        "officialrating" => a.official.cmp(&b.official),
        "isfavoriteorliked" => u(b).favorite.cmp(&u(a).favorite),
        "isfolder" => b.kind.folder().cmp(&a.kind.folder()),
        "isplayed" => played(l, d, a).cmp(&played(l, d, b)),
        "isunplayed" => played(l, d, b).cmp(&played(l, d, a)),
        "indexnumber" => a.index.cmp(&b.index),
        "parentindexnumber" | "airedepisodeorder" => {
            (a.parent_index, a.index, a.day_order()).cmp(&(b.parent_index, b.index, b.day_order()))
        }
        "seriessortname" => series(a).cmp(&series(b)),
        "studio" => a.studios.first().cmp(&b.studios.first()),
        "sortname" | "name" | "default" => a.sort.cmp(&b.sort),
        _ => Ordering::Equal,
    }
}
pub fn sort(l: &Library, d: &Data, q: &Query, v: &mut [&Item]) {
    let keys: Vec<String> = q
        .list("sortby")
        .iter()
        .take(10)
        .map(|s| s.to_lowercase())
        .collect();
    if keys.first().is_some_and(|k| k == "random") {
        let seed = random_hex(8);
        v.sort_by_cached_key(|i| md5_hex(&format!("{seed}{}", i.id)));
        return;
    }
    let dirs = q.list("sortorder");
    let desc: Vec<bool> = (0..keys.len().max(1))
        .map(|n| {
            dirs.get(n)
                .or(dirs.last())
                .is_some_and(|s| s.to_lowercase().starts_with("desc"))
        })
        .collect();
    if keys.is_empty() {
        if let Some(t) = q.get("searchterm").map(fold) {
            v.sort_by_cached_key(|i| (!fold(&i.name).starts_with(&t), i.sort.clone()));
        }
        return;
    }
    v.sort_by(|a, b| {
        keys.iter()
            .enumerate()
            .map(|(n, k)| {
                let o = order(l, d, k, a, b);
                if desc[n] {
                    o.reverse()
                } else {
                    o
                }
            })
            .find(|o| o.is_ne())
            .unwrap_or_else(|| a.sort.cmp(&b.sort))
    });
}
/// Everything that matches, in order, before paging.
pub fn select<'a>(l: &'a Library, d: &Data, q: &Query) -> Vec<&'a Item> {
    let ids = q.id_list("ids");
    let mut v: Vec<&Item> = if !ids.is_empty() {
        ids.iter().filter_map(|i| l.get(i)).collect()
    } else {
        let deep = q.flag("recursive") == Some(true) || q.get("searchterm").is_some();
        match q.get("parentid").and_then(norm_id) {
            Some(p) if l.get(&p).is_some() => {
                if deep {
                    l.descendants(&p)
                } else {
                    l.children(&p).collect()
                }
            }
            // A genre, studio or person can also be the parent
            Some(p) if named(l, &p).is_some() => l.items().filter(|i| holds(i, &p)).collect(),
            Some(_) => vec![],
            None if deep => l.items().filter(|i| i.kind != Kind::View).collect(),
            None => l.views().collect(),
        }
    };
    let not: HashSet<String> = q.id_list("excludeitemids").into_iter().collect();
    v.retain(|i| !not.contains(&i.id) && wanted(l, d, q, i));
    if ids.is_empty() || q.get("sortby").is_some() {
        if q.get("sortby").is_none() && q.get("searchterm").is_none() {
            v.sort_by(|a, b| a.sort.cmp(&b.sort))
        }
        sort(l, d, q, &mut v);
    }
    if let Some(a) = q.get("adjacentto").and_then(norm_id) {
        let at = v.iter().position(|i| i.id == a);
        v = at
            .map(|n| v[n.saturating_sub(1)..(n + 2).min(v.len())].to_vec())
            .unwrap_or_default();
    }
    v
}
fn holds(i: &Item, id: &str) -> bool {
    i.genres.iter().any(|g| named_id("Genre", g) == id)
        || i.studios.iter().any(|g| named_id("Studio", g) == id)
        || i.people.iter().any(|p| named_id("Person", &p.name) == id)
        || i.artists.iter().any(|a| named_id(ARTIST, a) == id)
}
/// The kind and name behind the id of a genre, studio, person or artist
pub fn named(l: &Library, id: &str) -> Option<(&'static str, String)> {
    l.items().find_map(|i| {
        i.genres
            .iter()
            .find(|g| named_id("Genre", g) == id)
            .map(|g| ("Genre", g.clone()))
            .or_else(|| {
                i.studios
                    .iter()
                    .find(|g| named_id("Studio", g) == id)
                    .map(|g| ("Studio", g.clone()))
            })
            .or_else(|| {
                i.people
                    .iter()
                    .find(|p| named_id("Person", &p.name) == id)
                    .map(|p| ("Person", p.name.clone()))
            })
            .or_else(|| {
                i.artists
                    .iter()
                    .find(|a| named_id(ARTIST, a) == id)
                    .map(|a| (ARTIST, a.clone()))
            })
    })
}
pub fn page<T>(v: Vec<T>, start: Option<usize>, limit: Option<usize>) -> (Vec<T>, usize, usize) {
    let (n, s) = (v.len(), start.unwrap_or(0));
    (
        v.into_iter()
            .skip(s)
            .take(limit.filter(|l| *l > 0).unwrap_or(usize::MAX))
            .collect(),
        n,
        s,
    )
}
/// The episode to watch next in each series, most recently watched series first.
pub fn next_up<'a>(l: &'a Library, d: &Data, q: &Query) -> Vec<&'a Item> {
    let only = q.get("seriesid").and_then(norm_id);
    let cutoff = q.get("nextupdatecutoff").and_then(parse_date).unwrap_or(0);
    let resumable = q.flag("enableresumable").unwrap_or(true);
    let parent = q.get("parentid").and_then(norm_id);
    let mut v: Vec<(i64, &Item)> = l
        .items()
        .filter(|s| {
            s.kind == Kind::Series
                && only.as_ref().is_none_or(|o| *o == s.id)
                && parent.as_ref().is_none_or(|p| *p == s.view || *p == s.id)
        })
        .filter_map(|s| {
            let eps = l.episodes(&s.id);
            let get = |e: &Item| d.get(&e.id).cloned().unwrap_or_default();
            let last = eps
                .iter()
                .rposition(|e| get(e).played && e.parent_index != Some(0));
            let when = eps.iter().map(|e| get(e).last_played).max().unwrap_or(0);
            if only.is_none() && (last.is_none() && !(resumable && when > 0) || when < cutoff) {
                return None;
            }
            let next = eps[last.map_or(0, |n| n + 1)..]
                .iter()
                .find(|e| !get(e).played && (last.is_none() || e.parent_index != Some(0)))?;
            if !resumable && get(next).position > 0 {
                return None;
            }
            Some((when, *next))
        })
        .collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.0));
    v.into_iter().map(|x| x.1).collect()
}
pub fn similar<'a>(l: &'a Library, i: &Item) -> Vec<&'a Item> {
    let common = |a: &[String], b: &[String]| a.iter().filter(|x| has(b, x)).count();
    let mut v: Vec<(usize, &Item)> = l
        .items()
        .filter(|o| o.kind == i.kind && o.id != i.id)
        .map(|o| {
            (
                common(&i.genres, &o.genres) * 10
                    + common(&i.tags, &o.tags) * 5
                    + common(&i.studios, &o.studios) * 3
                    + i.people
                        .iter()
                        .filter(|p| o.people.iter().any(|x| x.name == p.name))
                        .count()
                        * 5,
                o,
            )
        })
        .filter(|x| x.0 > 0)
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.sort.cmp(&b.1.sort)));
    v.into_iter().map(|x| x.1).collect()
}

#[cfg(test)]
mod tests {
    use crate::testapi::Server;

    /// A film, a film on a disc, and home videos: a folder with a disc in it, one without, and one
    /// with no video at all.
    async fn server() -> Server {
        Server::new(
            &[
                "f/Plain (2001).mp4",
                "f/Disc (2002)/BDMV/STREAM/00000.m2ts",
                "h/With/Copy/BDMV/STREAM/00000.m2ts",
                "h/Without/clip.mp4",
                "h/None/text.txt",
            ],
            &[("Films", "movies", "f"), ("Home", "homevideos", "h")],
        )
        .await
    }
    /// The names of all items that `query` leaves
    async fn names(s: &Server, query: &str) -> Vec<String> {
        let v = s.get(&format!("/Items?recursive=true&{query}")).await;
        let mut names: Vec<String> = v["Items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["Name"].as_str().unwrap().into())
            .collect();
        assert_eq!(v["TotalRecordCount"], names.len(), "{query}");
        names.sort();
        names
    }
    const ALL: [&str; 7] = ["Copy", "Disc", "None", "Plain", "With", "Without", "clip"];

    #[tokio::test]
    async fn nothing_has_3d_a_trailer_extras_or_a_theme() {
        let s = server().await;
        assert_eq!(names(&s, "").await, ALL);
        for name in [
            "Is3D",
            "HasTrailer",
            "HasSpecialFeature",
            "HasThemeSong",
            "HasThemeVideo",
        ] {
            assert_eq!(names(&s, &format!("{name}=true")).await, [""; 0], "{name}");
            assert_eq!(names(&s, &format!("{name}=false")).await, ALL, "{name}");
        }
    }

    #[tokio::test]
    async fn video_types() {
        let s = server().await;
        let discs = ["Copy", "Disc", "With"];
        let files = ["Plain", "Without", "clip"];
        let both = ["Copy", "Disc", "Plain", "With", "Without", "clip"];
        for (query, left) in [
            ("VideoTypes=Bluray", &discs[..]),
            ("videotypes=BLURAY", &discs),
            ("VideoTypes=VideoFile", &files),
            ("VideoTypes=Dvd", &[]),
            ("VideoTypes=Iso", &[]),
            ("VideoTypes=Dvd,Iso", &[]),
            ("VideoTypes=Dvd,BluRay", &discs),
            ("VideoTypes=Bluray,VideoFile", &both),
            ("VideoTypes=Bluray&VideoTypes=VideoFile", &both),
            ("VideoTypes=", &ALL),
            ("VideoTypes=Betamax", &ALL),
        ] {
            assert_eq!(names(&s, query).await, left, "{query}");
        }
        // The answers call a disc's film a plain file too, until it is decided whether to say BluRay
        let v = s
            .get("/Items?recursive=true&includeItemTypes=Movie,Video&fields=MediaSources")
            .await;
        for i in v["Items"].as_array().unwrap() {
            assert_eq!(i["VideoType"], "VideoFile", "{i}");
            assert_eq!(i["MediaSources"][0]["VideoType"], "VideoFile", "{i}");
        }
    }
}
