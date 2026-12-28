//! Posters and descriptions from The Movie Database (TMDb), with the owner's own key.
//! Only titles, years and TMDb numbers are sent. What the folders already say is never replaced.
use crate::{library::*, query::fold, store::Store, util::*, App};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{atomic::Ordering, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Found {
    pub title: Option<String>,
    pub original: Option<String>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub premiere: Option<i64>,
    pub rating: Option<f64>,
    pub official: Option<String>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    /// name, role, kind
    pub people: Vec<(String, String, String)>,
    pub ids: Vec<(String, String)>,
    /// file names in the pictures folder
    pub poster: Option<String>,
    pub backdrop: Option<String>,
    pub logo: Option<String>,
    /// An administrator has chosen this title, so the automatic search never picks another one
    pub chosen: bool,
    /// Something is still missing: to be looked up again. The pictures that are here stay.
    pub again: bool,
}
/// Adds what was found earlier to freshly scanned items, only where something is missing.
pub fn fill(items: &mut [Item], store: &Store) {
    for i in items.iter_mut() {
        i.own = [
            ("Name", i.named),
            ("Year", i.dated),
            ("Overview", i.overview.is_some()),
            ("Genres", !i.genres.is_empty()),
            ("People", !i.people.is_empty()),
            ("Poster", i.primary.is_some()),
            ("Backdrop", i.backdrop.is_some()),
            ("Logo", i.logo.is_some()),
        ]
        .into_iter()
        .filter(|x| x.1)
        .map(|x| x.0)
        .collect();
    }
    let all = store.details();
    if all.is_empty() {
        return;
    }
    for i in items {
        let Some((_, Some(f))) = all.get(&i.id) else {
            continue;
        };
        let f = f.clone();
        let pic = |n: Option<String>| n.and_then(|n| image(&store.pictures.join(n)));
        if let Some(t) = f.title.filter(|t| !i.named && !t.is_empty()) {
            if i.kind == Kind::Episode {
                i.name = t;
            } else {
                i.set_title(&t)
            }
        }
        i.original = i.original.take().or(f.original);
        i.overview = i.overview.take().or(f.overview);
        i.tagline = i.tagline.take().or(f.tagline);
        i.premiere = i.premiere.or(f.premiere);
        // The year in a file name belongs to the wrong title
        if f.chosen && !i.dated && i.premiere.is_some() {
            i.year = None
        }
        i.year = i
            .year
            .or_else(|| i.premiere.and_then(|p| iso(p)[..4].parse().ok()));
        i.rating = i.rating.or(f.rating);
        i.official = i.official.take().or(f.official);
        if i.genres.is_empty() {
            i.genres = f.genres
        }
        if i.studios.is_empty() {
            i.studios = f.studios
        }
        if i.people.is_empty() {
            i.people = f
                .people
                .into_iter()
                .map(|(name, role, kind)| Person { name, role, kind })
                .collect()
        }
        for (k, v) in f.ids {
            i.ids.entry(k).or_insert(v);
        }
        i.primary = i.primary.take().or_else(|| pic(f.poster));
        i.backdrop = i.backdrop.take().or_else(|| pic(f.backdrop));
        i.logo = i.logo.take().or_else(|| pic(f.logo));
    }
}

struct Tmdb {
    http: ureq::Agent,
    key: String,
    api: String,
    pictures: String,
    folder: PathBuf,
    until: Option<Instant>,
    mark: String,
}
/// Why it is no use going on
#[derive(Debug, PartialEq)]
pub enum Stop {
    NoKey,
    Key,
    Offline,
    Busy,
    Late,
    Disk(String),
}
impl Stop {
    /// In words. The key is never part of them.
    pub fn text(&self) -> String {
        match self {
            Stop::NoKey => {
                "This server has no key for The Movie Database. Add one in Settings, under \
                Libraries."
                    .into()
            }
            Stop::Key => "The Movie Database did not accept the key. Check it in Settings, under \
                Libraries."
                .into(),
            Stop::Offline => {
                "The Movie Database could not be reached. Check the server's internet \
                connection."
                    .into()
            }
            Stop::Busy => "The Movie Database is busy. Try again in a minute.".into(),
            Stop::Late => "The Movie Database took too long to answer. Try again.".into(),
            Stop::Disk(e) => format!("The server cannot save this: {e}"),
        }
    }
}
/// Miss = only this one failed
enum Fail {
    Stop(Stop),
    Miss,
}
impl From<Stop> for Fail {
    fn from(s: Stop) -> Self {
        Fail::Stop(s)
    }
}
type Res<T> = Result<T, Fail>;
fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}
fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}
fn names(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| text(&g["name"]))
        .collect()
}

impl Tmdb {
    fn get(&self, path: &str) -> Res<Value> {
        let b = self.fetch(&format!("{}{path}", self.api), true, 8 << 20)?;
        serde_json::from_slice(&b).map_err(|_| Fail::Miss)
    }
    fn fetch(&self, url: &str, secret: bool, most: u64) -> Res<Vec<u8>> {
        // Somebody who waits for an answer gets it soon. The automatic search has time.
        for wait in if self.until.is_some() {
            [1, 0].iter()
        } else {
            [2, 10, 0].iter()
        }
        .copied()
        {
            let left = match self.until {
                Some(u) => u
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(10)),
                None => Duration::from_secs(30),
            };
            if left.is_zero() {
                return Err(Stop::Late.into());
            }
            // The short kind of key goes in the address, the long kind in a header
            let long = self.key.len() > 40;
            let mut r = if secret && !long {
                self.http.get(format!(
                    "{url}{}api_key={}",
                    if url.contains('?') { '&' } else { '?' },
                    enc(&self.key)
                ))
            } else {
                self.http.get(url)
            };
            if secret && long {
                r = r.header("Authorization", format!("Bearer {}", self.key))
            }
            // The address may hold the key, so errors are described without it
            let mut a = r
                .config()
                .timeout_global(Some(left))
                .build()
                .call()
                .map_err(|_| {
                    Fail::Stop(if self.until.is_some_and(|u| Instant::now() >= u) {
                        Stop::Late
                    } else {
                        Stop::Offline
                    })
                })?;
            match a.status().as_u16() {
                200 => {
                    return a
                        .body_mut()
                        .with_config()
                        .limit(most)
                        .read_to_vec()
                        .map_err(|_| Fail::Miss)
                }
                401 | 403 if secret => return Err(Stop::Key.into()),
                429 | 500..=599 if wait > 0 => std::thread::sleep(Duration::from_secs(wait)),
                429 | 500..=599 => return Err(Stop::Busy.into()),
                _ => return Err(Fail::Miss),
            }
        }
        Err(Fail::Miss)
    }
    /// Saves a picture and returns its file name
    fn picture(&self, item: &str, kind: &str, path: &Value, size: &str) -> Res<Option<String>> {
        let Some(p) = path
            .as_str()
            .filter(|p| p.starts_with('/') && !p[1..].contains('/'))
        else {
            return Ok(None);
        };
        let ext = match p.rsplit('.').next() {
            Some("png") => "png",
            Some("jpg") => "jpg",
            _ => return Ok(None),
        };
        let b = match self.fetch(&format!("{}/{size}{p}", self.pictures), false, 10 << 20) {
            Ok(b) => b,
            Err(Fail::Miss) => return Ok(None),
            Err(e) => return Err(e),
        };
        if !(b.starts_with(b"\xff\xd8") || b.starts_with(b"\x89PNG")) {
            return Ok(None);
        }
        let name = format!("{item}-{kind}{}.{ext}", self.mark);
        let new = self.folder.join(format!("{name}.new"));
        std::fs::write(&new, b)
            .and_then(|_| std::fs::rename(new, self.folder.join(&name)))
            .map_err(|e| Stop::Disk(e.to_string()))?;
        Ok(Some(name))
    }
    fn number(&self, i: &Item, kind: &str) -> Res<Option<i64>> {
        if let Some(n) = i.ids.get("Tmdb").and_then(|n| n.parse().ok()) {
            return Ok(Some(n));
        }
        let year = if kind == "movie" {
            "primary_release_year"
        } else {
            "first_air_date_year"
        };
        let ask = |y: Option<i64>| {
            self.get(&format!(
                "/search/{kind}?query={}{}",
                enc(i.title()),
                y.map(|y| format!("&{year}={y}")).unwrap_or_default()
            ))
        };
        let mut n = best(&ask(i.year)?, i.title(), i.year);
        if n.is_none() && i.year.is_some() {
            n = best(&ask(None)?, i.title(), i.year)
        }
        Ok(n)
    }
    /// `old`: what is kept from before: the chosen number, and pictures
    fn title(&self, i: &Item, old: &Found) -> Res<Option<(i64, Found)>> {
        let film = i.kind == Kind::Movie;
        let chosen = if old.chosen { old.number() } else { None };
        let Some(n) = chosen.map_or_else(
            || self.number(i, if film { "movie" } else { "tv" }),
            |n| Ok(Some(n)),
        )?
        else {
            return Ok(None);
        };
        let path = if film {
            format!(
                "/movie/{n}?append_to_response=credits,release_dates,images&\
                include_image_language=en,null"
            )
        } else {
            format!(
                "/tv/{n}?append_to_response=credits,content_ratings,images,external_ids&\
                include_image_language=en,null"
            )
        };
        let v = self.get(&path)?;
        let mut f = Found {
            chosen: old.chosen,
            ..describe(&v, film)
        };
        f.ids.push(("Tmdb".into(), n.to_string()));
        let pic = |own: &str, old: &Option<String>, kind: &str, path: &Value, size: &str| {
            if i.own.contains(&own) {
                Ok(None)
            } else if old.is_some() {
                Ok(old.clone())
            } else {
                self.picture(&i.id, kind, path, size)
            }
        };
        // Without its pictures a choice still counts. They follow with the next automatic search.
        let mut all = || -> Res<()> {
            f.poster = pic("Poster", &old.poster, "poster", &v["poster_path"], "w500")?;
            f.backdrop = pic(
                "Backdrop",
                &old.backdrop,
                "backdrop",
                &v["backdrop_path"],
                "w1280",
            )?;
            f.logo = pic(
                "Logo",
                &old.logo,
                "logo",
                &v["images"]["logos"][0]["file_path"],
                "w500",
            )?;
            Ok(())
        };
        match all() {
            Err(Fail::Stop(s))
                if !old.chosen || matches!(s, Stop::Disk(_)) || self.until.is_none() =>
            {
                return Err(s.into())
            }
            Err(_) => f.again = true,
            Ok(()) => {}
        }
        Ok(Some((n, f)))
    }
}
impl Found {
    fn number(&self) -> Option<i64> {
        self.ids
            .iter()
            .find(|(k, _)| k == "Tmdb")
            .and_then(|(_, n)| n.parse().ok())
    }
    /// Only the pictures, for what is looked up again
    fn pictures(&self) -> Found {
        Found {
            poster: self.poster.clone(),
            backdrop: self.backdrop.clone(),
            logo: self.logo.clone(),
            again: true,
            ..Default::default()
        }
    }
    fn files(&self) -> impl Iterator<Item = &String> {
        [&self.poster, &self.backdrop, &self.logo]
            .into_iter()
            .flatten()
    }
}
/// `limit`: seconds, for somebody who waits for the answer
fn tmdb(app: &App, key: &str, limit: Option<u64>, mark: String) -> Tmdb {
    static HTTP: OnceLock<ureq::Agent> = OnceLock::new();
    let http = HTTP
        .get_or_init(|| {
            #[allow(deprecated)]
            // the smaller of the two encryption libraries; the other one would double the size of
            // the program
            let _ = rustls::crypto::ring::default_provider().install_default();
            ureq::Agent::config_builder()
                .timeout_global(Some(Duration::from_secs(30)))
                .http_status_as_error(false)
                .max_idle_connections(3)
                .max_idle_age(Duration::from_secs(20))
                .user_agent("media-server")
                .build()
                .new_agent()
        })
        .clone();
    let from = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let _ = std::fs::create_dir_all(&app.store.pictures);
    Tmdb {
        http,
        key: key.into(),
        api: from("TMDB_API", "https://api.themoviedb.org/3"),
        pictures: from("TMDB_PICTURES", "https://image.tmdb.org/t/p"),
        folder: app.store.pictures.clone(),
        until: limit.map(|s| Instant::now() + Duration::from_secs(s)),
        mark,
    }
}
fn key(app: &App) -> Result<String, Stop> {
    Some(app.config().tmdb_key.trim().to_string())
        .filter(|k| !k.is_empty())
        .ok_or(Stop::NoKey)
}

/// What somebody looks for: a number counts more than a name
#[derive(Default)]
pub struct Wish {
    pub film: bool,
    pub name: String,
    pub year: Option<i64>,
    pub tmdb: Option<i64>,
    pub imdb: Option<String>,
}
/// Titles to choose from, in the form Jellyfin uses. Takes 20 seconds at most.
pub fn search(app: &App, w: &Wish) -> Result<Vec<Value>, Stop> {
    let t = tmdb(app, &key(app)?, Some(20), String::new());
    let kind = if w.film { "movie" } else { "tv" };
    let list = |r: Res<Value>, k: &str| match r {
        Ok(v) => Ok(v[k].as_array().cloned().unwrap_or_default()),
        Err(Fail::Miss) => Ok(vec![]),
        Err(Fail::Stop(s)) => Err(s),
    };
    let found = if let Some(n) = w.tmdb {
        match t.get(&format!("/{kind}/{n}")) {
            Ok(v) => vec![v],
            Err(Fail::Miss) => vec![],
            Err(Fail::Stop(s)) => return Err(s),
        }
    } else if let Some(i) = &w.imdb {
        list(
            t.get(&format!("/find/{}?external_source=imdb_id", enc(i))),
            &format!("{kind}_results"),
        )?
    } else {
        let ask = |y: Option<i64>| {
            list(
                t.get(&format!(
                    "/search/{kind}?query={}{}",
                    enc(&w.name),
                    y.map(|y| format!(
                        "&{}={y}",
                        if w.film {
                            "primary_release_year"
                        } else {
                            "first_air_date_year"
                        }
                    ))
                    .unwrap_or_default()
                )),
                "results",
            )
        };
        let v = ask(w.year)?;
        // A wrong year is a common reason for looking
        if v.is_empty() && w.year.is_some() {
            ask(None)?
        } else {
            v
        }
    };
    Ok(found
        .iter()
        .take(20)
        .filter_map(|r| {
            let day = text(&r["release_date"])
                .or(text(&r["first_air_date"]))
                .and_then(|d| parse_date(&d));
            let mut o = json!({
                "Name": text(&r["title"]).or(text(&r["name"]))?,
                "ProviderIds": { "Tmdb": r["id"].as_i64()?.to_string() },
                "SearchProviderName": "TheMovieDb",
            });
            if let Some(d) = day {
                o["PremiereDate"] = iso(d).into();
                o["ProductionYear"] = iso(d)[..4].parse::<i64>().ok().into()
            }
            if let Some(x) = text(&r["overview"]) {
                o["Overview"] = x.into()
            }
            // Through this server, so that a viewer's browser asks nothing of anybody else
            if let Some(p) = r["poster_path"]
                .as_str()
                .and_then(|p| p.strip_prefix('/'))
                .filter(|p| file(p))
            {
                o["ImageUrl"] = format!("/Crabaret/Found/{}-{p}", seal(app, p)).into()
            }
            Some(o)
        })
        .collect())
}
fn file(p: &str) -> bool {
    p.len() < 100
        && p.rsplit_once('.').is_some_and(|(a, e)| {
            !a.is_empty()
                && a.chars().all(|c| c.is_ascii_alphanumeric())
                && ["jpg", "png"].contains(&e)
        })
}
fn seal(app: &App, p: &str) -> String {
    crate::util::seal(&app.store.picture_key, &format!("found:{p}"))
}
/// A small picture of a search result, only for addresses that this server has given out. Nothing
/// is kept.
pub fn preview(app: &App, name: &str) -> Option<(&'static str, Vec<u8>)> {
    let (s, p) = name.split_once('-')?;
    if !file(p) || seal(app, p) != s {
        return None;
    }
    let t = tmdb(app, "", Some(10), String::new());
    let b = t
        .fetch(&format!("{}/w185/{p}", t.pictures), false, 2 << 20)
        .ok()?;
    let kind = if b.starts_with(b"\xff\xd8") {
        "image/jpeg"
    } else if b.starts_with(b"\x89PNG") {
        "image/png"
    } else {
        return None;
    };
    Some((kind, b))
}
/// Makes title number `n` the right one for this film or series. The details are on disk
/// afterwards, and the folders have to be read again. Seasons and episodes are left to the
/// automatic search, which goes by the new number. None: there is no such title.
pub fn choose(app: &App, id: &str, n: i64, replace: bool) -> Result<Option<Vec<PathBuf>>, Stop> {
    let l = app.library();
    let Some(i) = l.get(id) else { return Ok(None) };
    let t = tmdb(app, &key(app)?, Some(25), format!("-{}", random_hex(4)));
    let before = app.store.detail(id).unwrap_or_default();
    let mut old = Found {
        chosen: true,
        ids: vec![("Tmdb".into(), n.to_string())],
        ..Default::default()
    };
    if !replace {
        (old.poster, old.backdrop, old.logo) = (
            before.poster.clone(),
            before.backdrop.clone(),
            before.logo.clone(),
        )
    }
    let f = match t.title(i, &old) {
        Ok(Some((_, f))) => f,
        Ok(None) | Err(Fail::Miss) => return Ok(None),
        Err(Fail::Stop(s)) => return Err(s),
    };
    let all = app.store.details();
    let below: Vec<_> = l
        .descendants(id)
        .into_iter()
        .map(|x| {
            (
                x.id.clone(),
                all.get(&x.id)
                    .and_then(|d| d.1.as_ref())
                    .filter(|_| !replace)
                    .map(Found::pictures),
            )
        })
        .collect();
    app.store
        .choose(id, &f, &below)
        .map_err(|e| Stop::Disk(e.to_string()))?;
    Ok(Some(
        before
            .files()
            .filter(|p| !f.files().any(|x| x == *p))
            .map(|p| t.folder.join(p))
            .collect(),
    ))
}
fn plain(s: &str) -> String {
    fold(s).chars().filter(|c| c.is_alphanumeric()).collect()
}
/// A result counts when its title is the same, or when title and year are close. A wrong poster is
/// worse than none.
fn best(v: &Value, name: &str, year: Option<i64>) -> Option<i64> {
    let want = plain(name);
    let list = v["results"].as_array()?;
    let of = |r: &Value| -> (bool, bool, bool) {
        let t: Vec<String> = ["title", "name", "original_title", "original_name"]
            .iter()
            .filter_map(|k| r[k].as_str())
            .map(plain)
            .collect();
        let y = r["release_date"]
            .as_str()
            .or(r["first_air_date"].as_str())
            .and_then(|d| d.get(..4)?.parse::<i64>().ok());
        (
            t.contains(&want),
            t.iter().any(|t| {
                !want.is_empty()
                    && !t.is_empty()
                    && (t.contains(&want) || want.contains(t.as_str()))
            }),
            year.is_none() || y.zip(year).is_some_and(|(a, b)| (a - b).abs() <= 1),
        )
    };
    list.iter()
        .find(|r| {
            let (same, _, y) = of(r);
            same && y
        })
        .or_else(|| {
            list.iter().find(|r| {
                let (_, near, y) = of(r);
                near && y && year.is_some()
            })
        })
        .and_then(|r| r["id"].as_i64())
}
fn describe(v: &Value, film: bool) -> Found {
    let rating = if film {
        v["release_dates"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["iso_3166_1"] == "US")
            .and_then(|r| {
                r["release_dates"]
                    .as_array()?
                    .iter()
                    .find_map(|d| text(&d["certification"]))
            })
    } else {
        v["content_ratings"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["iso_3166_1"] == "US")
            .and_then(|r| text(&r["rating"]))
    };
    let mut people: Vec<_> = v["credits"]["cast"]
        .as_array()
        .into_iter()
        .flatten()
        .take(20)
        .filter_map(|p| {
            Some((
                text(&p["name"])?,
                text(&p["character"]).unwrap_or_default(),
                "Actor".to_string(),
            ))
        })
        .collect();
    people.extend(
        v["credits"]["crew"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some((
                    text(&p["name"])?,
                    String::new(),
                    match p["job"].as_str()? {
                        "Director" => "Director",
                        "Writer" | "Screenplay" => "Writer",
                        _ => return None,
                    }
                    .to_string(),
                ))
            }),
    );
    Found {
        title: text(&v["title"]).or(text(&v["name"])),
        original: text(&v["original_title"]).or(text(&v["original_name"])),
        overview: text(&v["overview"]),
        tagline: text(&v["tagline"]),
        premiere: text(&v["release_date"])
            .or(text(&v["first_air_date"]))
            .and_then(|d| parse_date(&d)),
        rating: v["vote_average"].as_f64().filter(|r| *r > 0.0),
        official: rating,
        genres: names(&v["genres"]),
        studios: names(if film {
            &v["production_companies"]
        } else {
            &v["networks"]
        }),
        people,
        ids: text(&v["imdb_id"])
            .or(text(&v["external_ids"]["imdb_id"]))
            .map(|i| ("Imdb".to_string(), i))
            .into_iter()
            .collect(),
        ..Default::default()
    }
}

pub fn run(app: &App, key: &str, show: &dyn Fn()) {
    let t = tmdb(app, key, None, String::new());
    let say = |done: usize, total: usize, problem: &str| {
        *app.details.lock().unwrap() = json!({ "done": done, "total": total, "problem": problem })
    };
    let l = app.library();
    let known = app.store.details();
    // Forget what belonged to files that are gone, but not when a folder could not be read
    if l.problems.is_empty() {
        for (i, (_, f)) in known
            .iter()
            .filter(|(i, (_, f))| l.get(i).is_none() && !f.as_ref().is_some_and(|f| f.chosen))
        {
            app.store.forget_details(i);
            for p in f.iter().flat_map(|f| f.files()) {
                let _ = std::fs::remove_file(t.folder.join(p));
            }
        }
    }
    // Not found before: ask again after a week
    let new = |i: &Item| match known.get(&i.id) {
        Some((_, Some(f))) => f.again,
        Some((at, None)) => {
            (i.overview.is_none() || i.primary.is_none()) && now() - at > 7 * 86_400 * TICKS
        }
        None => i.overview.is_none() || i.primary.is_none(),
    };
    let work: Vec<&Item> = l
        .items()
        .filter(|i| match i.kind {
            Kind::Movie => new(i),
            Kind::Series => new(i) || l.descendants(&i.id).into_iter().any(new),
            _ => false,
        })
        .collect();
    if work.is_empty() {
        say(0, 0, "");
        return;
    }
    log(format!("looking up {} titles online", work.len()));
    let mut shown = std::time::Instant::now();
    let mut found = 0;
    for (n, i) in work.iter().enumerate() {
        say(n, work.len(), "");
        let seen = app.store.choices.load(Ordering::SeqCst);
        let old = app
            .store
            .detail(&i.id)
            .filter(|f| f.chosen || f.again)
            .unwrap_or_default();
        let one = || -> Res<bool> {
            let Some((id, f)) = t.title(i, &old)? else {
                app.store.save_details(&i.id, None, seen);
                return Ok(false);
            };
            if new(i) && !app.store.save_details(&i.id, Some(&f), seen) {
                return Ok(false);
            }
            if i.kind == Kind::Series {
                for s in l.children(&i.id).filter(|s| s.kind == Kind::Season) {
                    season(app, &t, &l, s, id, &new, seen)?
                }
            }
            Ok(true)
        };
        match one() {
            Ok(true) => found += 1,
            Ok(false) => {}
            // A choice stays, even if the title is gone from the database
            Err(Fail::Miss) => {
                app.store.save_details(
                    &i.id,
                    old.chosen
                        .then(|| Found {
                            again: false,
                            ..old.clone()
                        })
                        .as_ref(),
                    seen,
                );
            }
            Err(Fail::Stop(m)) => {
                let m = m.text();
                log(&m);
                show();
                say(n, work.len(), &m);
                return;
            }
        }
        if shown.elapsed() > Duration::from_secs(10) {
            show();
            shown = std::time::Instant::now()
        }
    }
    log(format!("found {found} of {} titles online", work.len()));
    show();
    say(work.len(), work.len(), "");
}
fn season(
    app: &App,
    t: &Tmdb,
    l: &Library,
    s: &Item,
    series: i64,
    new: &dyn Fn(&Item) -> bool,
    seen: u64,
) -> Res<()> {
    let eps: Vec<&Item> = l.children(&s.id).filter(|e| new(e)).collect();
    if eps.is_empty() && !new(s) {
        return Ok(());
    }
    let v = match t.get(&format!("/tv/{series}/season/{}", s.index.unwrap_or(1))) {
        Ok(v) => v,
        Err(Fail::Miss) => Value::Null,
        Err(e) => return Err(e),
    };
    let pic = |i: &Item, path: &Value, size: &str| {
        if i.own.contains(&"Poster") {
            Ok(None)
        } else if let Some(p) = app
            .store
            .detail(&i.id)
            .filter(|f| f.again)
            .and_then(|f| f.poster)
        {
            Ok(Some(p))
        } else {
            t.picture(&i.id, "poster", path, size)
        }
    };
    if new(s) {
        let f = Found {
            overview: text(&v["overview"]),
            poster: pic(s, &v["poster_path"], "w500")?,
            ..Default::default()
        };
        app.store
            .save_details(&s.id, (!v.is_null()).then_some(&f), seen);
    }
    for e in eps {
        let Some(x) = v["episodes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|x| x["episode_number"].as_i64() == e.index && e.index.is_some())
        else {
            app.store.save_details(&e.id, None, seen);
            continue;
        };
        let f = Found {
            title: text(&x["name"]),
            overview: text(&x["overview"]),
            premiere: text(&x["air_date"]).and_then(|d| parse_date(&d)),
            rating: x["vote_average"].as_f64().filter(|r| *r > 0.0),
            poster: pic(e, &x["still_path"], "w300")?,
            ..Default::default()
        };
        app.store.save_details(&e.id, Some(&f), seen);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picks_the_right_title() {
        let v = json!({
            "results": [
                { "id": 1, "title": "Metropolis", "release_date": "2001-05-26" },
                { "id": 2, "title": "Metropolis", "release_date": "1927-02-06" },
                { "id": 3, "title": "Metropolis Now", "release_date": "1950-01-01" },
            ],
        });
        assert_eq!(best(&v, "metropolis", Some(1927)), Some(2));
        assert_eq!(best(&v, "Metropolis", Some(1960)), None);
        assert_eq!(best(&v, "Metropolis", None), Some(1));
        assert_eq!(best(&v, "Something else", None), None);
        assert_eq!(
            best(
                &json!({
                    "results": [
                        {
                            "id": 9,
                            "title": "Agent 327: Operation Barbershop",
                            "release_date": "2017-05-12",
                        },
                    ],
                }),
                "Agent 327 Operation Barbershop",
                Some(2017)
            ),
            Some(9)
        );
    }
}
