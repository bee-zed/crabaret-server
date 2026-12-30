//! Finds films and series in folders. Names and layout follow the usual Jellyfin and Kodi
//! conventions.
use crate::{
    config::LibraryConfig,
    disc::{self, Disc},
    guard::{Marks, TWICE},
    numbers::{self, Found},
    pack,
    probe::{self, Probe},
    seasons,
    skipped::skipped,
    store::Store,
    util::*,
};
use quick_xml::{events::Event, Reader};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    View,
    Movie,
    Series,
    Season,
    Episode,
    /// A folder of a library of home videos or music videos, shown as it is
    Folder,
    Video,
    MusicVideo,
}
impl Kind {
    /// Every kind there is
    pub const ALL: [Kind; 8] = [
        Kind::View,
        Kind::Movie,
        Kind::Series,
        Kind::Season,
        Kind::Episode,
        Kind::Folder,
        Kind::Video,
        Kind::MusicVideo,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Kind::View => "CollectionFolder",
            Kind::Movie => "Movie",
            Kind::Series => "Series",
            Kind::Season => "Season",
            Kind::Episode => "Episode",
            Kind::Folder => "Folder",
            Kind::Video => "Video",
            Kind::MusicVideo => "MusicVideo",
        }
    }
    pub fn folder(self) -> bool {
        matches!(
            self,
            Kind::View | Kind::Series | Kind::Season | Kind::Folder
        )
    }
}
#[derive(Clone, Debug)]
pub struct Image {
    pub path: PathBuf,
    pub tag: String,
}
#[derive(Clone, Debug, Default)]
pub struct Person {
    pub name: String,
    pub role: String,
    pub kind: String,
}
#[derive(Clone, Debug)]
pub struct Subtitle {
    pub path: PathBuf,
    pub lang: Option<String>,
    pub forced: bool,
    pub title: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub sort: String,
    pub path: PathBuf,
    /// All folders of a library, for a View. `path` is the first one.
    pub folders: Vec<PathBuf>,
    pub parent: String,
    pub view: String,
    pub series: Option<String>,
    pub season: Option<String>,
    pub index: Option<i64>,
    pub index_end: Option<i64>,
    pub parent_index: Option<i64>,
    pub year: Option<i64>,
    pub premiere: Option<i64>,
    pub original: Option<String>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub genres: Vec<String>,
    pub studios: Vec<String>,
    pub tags: Vec<String>,
    pub people: Vec<Person>,
    /// Of a music video
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub official: Option<String>,
    pub rating: Option<f64>,
    pub critic: Option<f64>,
    pub ids: BTreeMap<String, String>,
    pub created: i64,
    pub size: u64,
    pub probe: Probe,
    pub subs: Vec<Subtitle>,
    pub primary: Option<Image>,
    pub backdrop: Option<Image>,
    pub logo: Option<Image>,
    pub thumb: Option<Image>,
    /// "movies" or "tvshows", for a View
    pub collection: String,
    /// The name came from an .nfo file, so nothing found online replaces it
    pub named: bool,
    /// The year came from an .nfo file, not from a file name
    pub dated: bool,
    /// What the folder itself says, which nothing found online replaces
    pub own: Vec<&'static str>,
    /// Which disc of its film this is, such as "Disc 2". It ends the name that is shown.
    pub disc: Option<String>,
}
impl Item {
    pub fn new(kind: Kind, path: &Path, name: String, parent: &str, view: &str) -> Self {
        Self {
            id: md5_hex(&format!("{}:{}", kind.name(), path.display())),
            kind,
            sort: sort_name(&name),
            name,
            path: path.into(),
            folders: vec![],
            parent: parent.into(),
            view: view.into(),
            series: None,
            season: None,
            index: None,
            index_end: None,
            parent_index: None,
            year: None,
            premiere: None,
            original: None,
            overview: None,
            tagline: None,
            genres: vec![],
            studios: vec![],
            tags: vec![],
            people: vec![],
            artists: vec![],
            album: None,
            official: None,
            rating: None,
            critic: None,
            ids: BTreeMap::new(),
            created: 0,
            size: 0,
            probe: Probe::default(),
            subs: vec![],
            primary: None,
            backdrop: None,
            logo: None,
            thumb: None,
            collection: String::new(),
            named: false,
            dated: false,
            own: vec![],
            disc: None,
        }
    }
    /// The id of the folder it lies in; a folder lies in itself
    fn home(&self) -> &String {
        if self.kind == Kind::View {
            &self.id
        } else {
            &self.view
        }
    }
    /// Names it `title`, followed by which disc it is where it is one of a film's discs
    pub fn set_title(&mut self, title: &str) {
        self.name = match &self.disc {
            Some(disc) => format!("{title} - {disc}"),
            None => title.to_string(),
        };
        self.sort = sort_name(&self.name);
    }
    /// The name without the disc: what the film is called, and what to look for online
    pub fn title(&self) -> &str {
        self.disc
            .as_ref()
            .and_then(|d| self.name.strip_suffix(d.as_str())?.strip_suffix(" - "))
            .unwrap_or(&self.name)
    }
    /// The day of an episode without a number, as of a daily show
    fn day(&self) -> Option<i64> {
        self.premiere.filter(|_| self.index.is_none())
    }
    /// What puts such episodes in the order of their days. One without a day comes last.
    pub fn day_order(&self) -> i64 {
        self.day().unwrap_or(i64::MAX)
    }
    pub fn ticks(&self) -> i64 {
        (self.probe.seconds * TICKS as f64) as i64
    }
}
/// A finished scan. Replaced as a whole, so readers never wait for a scan.
#[derive(Default)]
pub struct Library {
    items: Vec<Arc<Item>>,
    /// The same films once more, from a folder inside or around the first one. For people who may
    /// see only that other folder.
    twins: Vec<Arc<Item>>,
    index: HashMap<String, usize>,
    children: HashMap<String, Vec<usize>>,
    /// folders that could not be read
    pub problems: Vec<String>,
    /// files that were not read, because the server died while it read them before
    pub left: HashSet<PathBuf>,
    /// some of them only once: another scan with `last` is to read those now
    pub later: bool,
}
impl Library {
    /// A library of just these, for tests of what reads one
    #[cfg(test)]
    pub fn of(items: Vec<Item>) -> Library {
        Library::finish(items.into_iter().map(Arc::new).collect(), vec![], vec![])
    }
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().map(|i| &**i)
    }
    /// Every picture of everything, also of what only some people see: posters first, as they are
    /// what lists show most
    pub fn pictures(&self) -> impl Iterator<Item = &Image> {
        let all = || self.items.iter().chain(&self.twins);
        all()
            .filter_map(|i| i.primary.as_ref())
            .chain(all().filter_map(|i| i.backdrop.as_ref()))
            .chain(all().filter_map(|i| i.thumb.as_ref()))
            .chain(all().filter_map(|i| i.logo.as_ref()))
    }
    /// What a scan would have found with these folders alone. Everything else is not in it, under
    /// no id and in no list.
    pub fn only(&self, folders: &[String]) -> Library {
        let mut ids = HashSet::new();
        let v = self
            .items
            .iter()
            .chain(&self.twins)
            .filter(|i| folders.contains(i.home()) && ids.insert(i.id.clone()))
            .cloned()
            .collect();
        Library::finish(v, vec![], vec![])
    }
    /// The folders that hold this
    pub fn homes(&self, id: &str) -> Vec<String> {
        self.items
            .iter()
            .chain(&self.twins)
            .filter(|i| i.id == id)
            .map(|i| i.home().clone())
            .collect()
    }
    pub fn get(&self, id: &str) -> Option<&Item> {
        self.index.get(id).map(|i| &*self.items[*i])
    }
    pub fn children(&self, id: &str) -> impl Iterator<Item = &Item> {
        self.children
            .get(id)
            .into_iter()
            .flatten()
            .map(|i| &*self.items[*i])
    }
    pub fn descendants(&self, id: &str) -> Vec<&Item> {
        let (mut out, mut todo) = (vec![], vec![id]);
        while let Some(i) = todo.pop() {
            for c in self.children(i) {
                out.push(c);
                todo.push(&c.id);
            }
        }
        out
    }
    /// Whether `i` is somewhere in the library, series or folder with the id `id`
    pub fn within(&self, i: &Item, id: &str) -> bool {
        i.view == id
            || i.series.as_deref() == Some(id)
            || std::iter::successors(self.get(&i.parent), |p| self.get(&p.parent))
                .any(|p| p.id == id)
    }
    /// The number of things that the settings screens give for a library: what lies directly in
    /// it, and for home videos and music videos every video in it, however deep
    pub fn number_in(&self, view: &str) -> usize {
        let folders = self
            .get(view)
            .is_some_and(|v| matches!(v.collection.as_str(), "homevideos" | "musicvideos"));
        match folders {
            true => self
                .descendants(view)
                .iter()
                .filter(|i| !i.kind.folder())
                .count(),
            false => self.children(view).count(),
        }
    }
    pub fn views(&self) -> impl Iterator<Item = &Item> {
        self.items().filter(|i| i.kind == Kind::View)
    }
    /// Episodes of a series in watching order; specials last.
    pub fn episodes(&self, series: &str) -> Vec<&Item> {
        let mut v: Vec<_> = self
            .items()
            .filter(|i| i.kind == Kind::Episode && i.series.as_deref() == Some(series))
            .collect();
        v.sort_by_key(|e| {
            (
                e.parent_index.unwrap_or(i64::MAX).wrapping_sub(1) as u64,
                e.index,
                e.day_order(),
            )
        });
        v
    }
    /// What the owner should know about the last scan
    pub fn told(&self) -> Vec<String> {
        let left = |p: &PathBuf| {
            format!(
                "{} (left alone, because the server stopped twice while reading it; scan \
                again to try once more)",
                p.display()
            )
        };
        let mut v: Vec<_> = self.left.iter().filter(|_| !self.later).map(left).collect();
        v.sort();
        self.problems.iter().cloned().chain(v).collect()
    }
    fn finish(items: Vec<Arc<Item>>, twins: Vec<Arc<Item>>, problems: Vec<String>) -> Self {
        let mut l = Library {
            problems,
            twins,
            ..Default::default()
        };
        for (n, i) in items.iter().enumerate() {
            l.index.insert(i.id.clone(), n);
            l.children.entry(i.parent.clone()).or_default().push(n);
        }
        l.items = items;
        l
    }
}

const VIDEO: &[&str] = &[
    "mp4", "m4v", "mkv", "webm", "mov", "avi", "ts", "m2ts", "mpg", "mpeg", "wmv", "flv", "ogv",
    "3gp", "mts", "divx", "asf", "vob",
];
/// Folders of these names hold extras and are skipped, except directly in a folder of the library,
/// where Jellyfin takes them for folders like any other (CoreResolutionIgnoreRule)
const EXTRAS: &[&str] = &[
    "extras",
    "trailers",
    "featurettes",
    "behind the scenes",
    "deleted scenes",
    "interviews",
    "scenes",
    "shorts",
    "samples",
    "sample",
    "extra",
    "other",
    "clips",
    "theme-music",
    "backdrops",
];
fn is_extras(folder: &Path) -> bool {
    EXTRAS.contains(&file(folder).to_lowercase().as_str())
}
/// How far below a library's folder films and home videos are looked for
const DEEPEST: usize = 6;
pub(crate) fn ext(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
fn stem(p: &Path) -> String {
    p.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}
pub(crate) fn file(p: &Path) -> String {
    p.file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}
pub(crate) struct Dir {
    pub files: Vec<PathBuf>,
    pub dirs: Vec<PathBuf>,
}
pub(crate) fn list(d: &Path) -> std::io::Result<Dir> {
    let (mut files, mut dirs) = (vec![], vec![]);
    let mut entries: Vec<_> = fs::read_dir(d)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .collect();
    if entries.iter().any(|p| file(p) == ".ignore") {
        entries.clear();
    }
    entries.sort();
    for p in entries {
        let name = file(&p);
        if name.starts_with('.') || skipped(&name) {
            continue;
        }
        // Follows links to files, but not links to folders, which could go round in a circle
        match fs::symlink_metadata(&p) {
            Ok(m) if crate::platform::hidden(&m) => {}
            Ok(m) if m.is_dir() => dirs.push(p),
            Ok(m) if m.is_file() || (m.is_symlink() && p.is_file()) => files.push(p),
            _ => {}
        }
    }
    Ok(Dir { files, dirs })
}
/// A menu or a part of a DVD: VIDEO_TS.VOB, VTS_01_1.VOB, and whatever else lies in VIDEO_TS. Not a
/// film of its own.
fn of_a_disc(p: &Path, stem: &str) -> bool {
    let part = stem.strip_prefix("vts_").is_some_and(
        |n| matches!(n.as_bytes(), [a, b, b'_', c] if [a, b, c].iter().all(|x| x.is_ascii_digit())),
    );
    ext(p) == "vob"
        && (part
            || stem == "video_ts"
            || p.parent()
                .is_some_and(|d| file(d).eq_ignore_ascii_case("video_ts")))
}
fn is_video(p: &Path) -> bool {
    let s = stem(p).to_lowercase();
    VIDEO.contains(&ext(p).as_str())
        && !of_a_disc(p, &s)
        && s != "sample"
        && ![
            "-trailer",
            ".trailer",
            "-sample",
            ".sample",
            "-featurette",
            "-behindthescenes",
            "-deleted",
            "-interview",
            "-scene",
            "-short",
        ]
        .iter()
        .any(|x| s.ends_with(x))
}

/// "Metropolis (1927) [1080p]" -> ("Metropolis", 1927)
pub fn title_year(s: &str) -> (String, Option<i64>) {
    let mut found = None;
    for (i, _) in s
        .char_indices()
        .filter(|x| matches!(x.1, '(' | '[' | '.' | ' ' | '_'))
    {
        let rest = &s[i + 1..];
        let Some(y) = rest
            .get(..4)
            .and_then(|y| y.parse::<i64>().ok())
            .filter(|y| (1870..=2100).contains(y) && !rest.starts_with('+'))
        else {
            continue;
        };
        let end = rest[4..].chars().next();
        if i > 0 && end.is_none_or(|c| matches!(c, ')' | ']' | '.' | ' ' | '_')) {
            found = Some((i, y));
        }
    }
    let raw = found.map_or(s, |(i, _)| &s[..i]);
    let raw = match raw.find('[') {
        Some(i) if i > 0 => &raw[..i],
        _ => raw,
    };
    let mut t = raw.to_string();
    if !t.contains(' ') {
        t = t.replace(['.', '_'], " ");
    }
    if found.is_none() {
        let l = t.to_lowercase();
        if let Some(i) = [
            " 1080p", " 720p", " 2160p", " 480p", " bluray", " web-dl", " webrip", " x264",
            " x265", " hdtv",
        ]
        .iter()
        .filter_map(|w| l.find(w))
        .min()
        {
            t = t.get(..i).unwrap_or(&t).to_string();
        }
    }
    let t = t
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '.' | '_'))
        .to_string();
    (
        if t.is_empty() { s.trim().into() } else { t },
        found.map(|x| x.1),
    )
}
/// The year Jellyfin reads in the name of a music video's file or folder (the CleanDateTimes of
/// NamingOptions.cs, written anew; MusicVideo.cs asks for it): 19xx or 20xx with something before
/// it, not run on into more digits and not the start of a written date. The name keeps it.
/// Films have their own rules (`title_year`), which differ.
fn year_in_name(name: &str) -> Option<i64> {
    let c: Vec<char> = name.chars().collect();
    let at = |i: usize| c.get(i).copied().unwrap_or('\0');
    let digit = |i: usize| at(i).is_ascii_digit();
    let between = |x: char| "_.()[]-".contains(x);
    // What the name before the year may not end in. A space may.
    let no_end = |x: char| between(x) || x == ',';
    let not_in_a_word = |i: usize| i < c.len() && !at(i).is_alphanumeric() && at(i) != '_';
    let year = |p: usize| {
        let written =
            matches!((at(p), at(p + 1)), ('1', '9') | ('2', '0')) && digit(p + 2) && digit(p + 3);
        let a_date = not_in_a_word(p + 4)
            && digit(p + 5)
            && digit(p + 6)
            && not_in_a_word(p + 7)
            && digit(p + 8)
            && digit(p + 9);
        (written && !digit(p + 4) && !a_date)
            .then(|| c[p..p + 4].iter().collect::<String>().parse::<i64>().ok())?
    };
    // At least two signs of a name stand before what separates it from the year
    let tight = |p: usize| p >= 3 && between(at(p - 1)) && !no_end(at(p - 2));
    let loose = |p: usize| {
        (2..p)
            .rev()
            .take_while(|&k| at(k) == ' ' || between(at(k)))
            .any(|k| !no_end(at(k - 1)))
    };
    // A year right after a bracket, a dot and the like goes before one after a space; of
    // several alike, the last
    let last =
        |good: &dyn Fn(usize) -> bool| (0..c.len()).rev().filter(|&p| good(p)).find_map(year);
    last(&tight).or_else(|| last(&loose))
}
/// Which episode this is. `st` is the file's name without its ending, `told_by` its path in the
/// library, and `around` the folder it lies in, if that is not the series' own folder.
fn which_episode(st: &str, told_by: &str, around: Option<&str>) -> Option<Found> {
    let plain = |(season, episode, end)| Found::Number {
        season: Some(season),
        episode,
        end,
    };
    // A download such as "Show.S01E02.720p/abc.mkv" says it in the folder's name alone
    episode_numbers(st)
        .map(plain)
        .or_else(|| numbers::read(told_by))
        .or_else(|| around.and_then(episode_numbers).map(plain))
}
/// The season of the folder `name`, inside a folder of season `above`. The nearest folder that
/// says one wins. Below the series folder's own folders only plain season folders say one, as
/// Jellyfin's wider reading would take "Show - 05", a folder for one episode, for season 5.
fn folder_season(name: &str, series: &str, above: Option<i64>, direct: bool) -> Option<i64> {
    if direct {
        return seasons::number(name, series).or(above);
    }
    let wider = || seasons::number(name, series);
    seasons::as_before(name).or(above).or_else(wider)
}
/// Whether the folder of a disc, `depth` below the series folder, is one episode. Directly in the
/// series folder, Jellyfin takes a folder for a season unless its name says season and episode.
/// `season`: what the folder's name would say as a season folder.
fn is_one_episode(season: Option<i64>, told: &Found, depth: usize) -> bool {
    match depth {
        0 => false,
        1 => {
            let both = matches!(
                told,
                Found::Number {
                    season: Some(_),
                    ..
                }
            );
            both && season.is_none()
        }
        _ => true,
    }
}
/// "/Show/Season 1/01.mkv": the path from the folder that holds the series folder `root`, and
/// `ending` after it. What lies above the library says nothing about an episode.
fn in_library(p: &Path, root: &Path, ending: &str) -> String {
    let above = root.parent().unwrap_or(root);
    let parts: Vec<_> = p.strip_prefix(above).unwrap_or(p).iter().collect();
    let parts: Vec<_> = parts.iter().map(|x| x.to_string_lossy()).collect();
    format!("/{}{ending}", parts.join("/"))
}
/// Season, first episode, last episode: S01E02, s1e2-e3, 1x02
pub fn episode_numbers(s: &str) -> Option<(i64, i64, Option<i64>)> {
    let b = s.to_ascii_lowercase().into_bytes();
    let num = |mut i: usize| {
        let a = i;
        while i < b.len() && b[i].is_ascii_digit() && i - a < 4 {
            i += 1
        }
        (i > a).then(|| {
            (
                std::str::from_utf8(&b[a..i])
                    .unwrap()
                    .parse::<i64>()
                    .unwrap(),
                i,
            )
        })
    };
    for i in 0..b.len() {
        let start = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if !start {
            continue;
        }
        let sxe = (b[i] == b's')
            .then(|| num(i + 1))
            .flatten()
            .and_then(|(s, mut j)| {
                while j < b.len() && matches!(b[j], b' ' | b'.' | b'_' | b'-') {
                    j += 1
                }
                (b.get(j) == Some(&b'e'))
                    .then(|| num(j + 1))
                    .flatten()
                    .map(|(e, k)| (s, e, k))
            });
        let x = num(i).and_then(|(s, j)| {
            (s < 100 && b.get(j) == Some(&b'x'))
                .then(|| num(j + 1))
                .flatten()
                .filter(|(e, k)| *e < 1000 && !b.get(*k).is_some_and(|c| c.is_ascii_alphanumeric()))
                .map(|(e, k)| (s, e, k))
        });
        if let Some((s, e, k)) = sxe.or(x) {
            let mut last = None;
            if b.get(k) == Some(&b'-') {
                let j = if b.get(k + 1) == Some(&b'e') {
                    k + 2
                } else {
                    k + 1
                };
                last = num(j)
                    .filter(|(n, m)| {
                        *n > e
                            && *n < e + 20
                            && !b.get(*m).is_some_and(|c| c.is_ascii_alphanumeric())
                    })
                    .map(|x| x.0);
            } else if b.get(k) == Some(&b'e') {
                last = num(k + 1).map(|x| x.0).filter(|n| *n > e);
            }
            return Some((s, e, last));
        }
    }
    None
}
pub fn image(p: &Path) -> Option<Image> {
    let m = fs::metadata(p).ok()?;
    let t = m.modified().map(to_ticks).unwrap_or(0);
    Some(Image {
        path: p.into(),
        tag: md5_hex(&format!("{}:{t}:{}", p.display(), m.len())),
    })
}
/// First picture among `files` whose name is one of `names`
fn pick(files: &[PathBuf], names: &[String]) -> Option<Image> {
    names
        .iter()
        .find_map(|n| {
            files.iter().find(|f| {
                matches!(ext(f).as_str(), "jpg" | "jpeg" | "png" | "webp")
                    && stem(f).eq_ignore_ascii_case(n)
            })
        })
        .and_then(|p| image(p))
}
fn art(i: &mut Item, files: &[PathBuf], prefix: Option<&str>, shared: bool) {
    let names = |v: &[&str]| -> Vec<String> {
        let mut o: Vec<String> = prefix
            .iter()
            .flat_map(|p| v.iter().map(move |n| format!("{p}-{n}")))
            .collect();
        if shared {
            o.extend(v.iter().map(|s| s.to_string()))
        }
        o
    };
    let mut poster = names(&["poster", "folder", "cover", "movie", "show"]);
    poster.extend(prefix.map(String::from));
    i.primary = pick(files, &poster);
    i.backdrop = pick(files, &names(&["backdrop", "fanart", "background", "art"]));
    i.logo = pick(files, &names(&["logo", "clearlogo"]));
    i.thumb = pick(files, &names(&["landscape", "thumb"]));
}
/// The names that Jellyfin takes for the poster of a plain folder, and of a video
const FOLDER_PICTURES: [&str; 4] = ["poster", "folder", "cover", "default"];
const VIDEO_PICTURES: [&str; 5] = ["poster", "folder", "cover", "default", "movie"];
/// The names a poster may have, the one that counts first: the item's own name, then the usual
/// names after it ("Name-poster"), and these alone where the folder is the item's own
fn picture_names(own: &str, alone: bool, usual: &[&str]) -> Vec<String> {
    let mut v = vec![own.to_string()];
    v.extend(usual.iter().map(|n| format!("{own}-{n}")));
    if alone {
        v.extend(usual.iter().map(|n| n.to_string()))
    }
    v
}
/// What may stand between a film's name and the rest of a subtitle's name
const APART: [char; 4] = ['.', '-', '_', ' '];
fn subtitles(video: &Path, files: &[PathBuf]) -> Vec<Subtitle> {
    let s = stem(video);
    // Beside a list such as master.m3u8 every subtitle file belongs to the film: en.srt,
    // Film.en.srt
    let any = pack::is_list(video) && pack::plain_name(&s);
    files
        .iter()
        .filter(|f| matches!(ext(f).as_str(), "srt" | "vtt"))
        .filter_map(|f| {
            let t = stem(f);
            let rest = match t.strip_prefix(&s) {
                Some(r) => r,
                None if any => &t,
                None => return None,
            };
            if !any && !rest.is_empty() && !rest.starts_with(APART) {
                return None;
            }
            // "Film 2.en.srt" is for "Film 2" where that is here too, not for "Film"
            let longer = |v: &PathBuf| {
                let o = stem(v);
                o.len() > s.len()
                    && o.starts_with(&s)
                    && t.strip_prefix(&o)
                        .is_some_and(|r| r.is_empty() || r.starts_with(APART))
                    && is_video(v)
            };
            if !any && !rest.is_empty() && files.iter().any(longer) {
                return None;
            }
            let (mut lang, mut forced, mut title) = (None, false, None);
            for w in rest.split(['.', '_']).filter(|w| !w.is_empty()) {
                match w.to_lowercase().as_str() {
                    "forced" => forced = true,
                    "default" | "sdh" | "cc" | "hi" => title = Some(w.to_uppercase()),
                    l if (2..=3).contains(&l.len())
                        && l.bytes().all(|b| b.is_ascii_lowercase()) =>
                    {
                        lang = Some(three_letters(l))
                    }
                    _ => title = Some(w.into()),
                }
            }
            Some(Subtitle {
                path: f.clone(),
                lang,
                forced,
                title,
            })
        })
        .collect()
}
pub fn three_letters(l: &str) -> String {
    match l {
        "en" => "eng",
        "fr" => "fra",
        "de" => "deu",
        "es" => "spa",
        "it" => "ita",
        "pt" => "por",
        "nl" => "nld",
        "sv" => "swe",
        "da" => "dan",
        "no" => "nor",
        "fi" => "fin",
        "pl" => "pol",
        "ru" => "rus",
        "ja" => "jpn",
        "zh" => "zho",
        "ko" => "kor",
        "ar" => "ara",
        "tr" => "tur",
        "cs" => "ces",
        "el" => "ell",
        "he" => "heb",
        "hi" => "hin",
        "hu" => "hun",
        "ro" => "ron",
        "uk" => "ukr",
        "sw" => "swa",
        "vi" => "vie",
        "id" => "ind",
        x => x,
    }
    .into()
}
/// Kodi-style .nfo files beside the video
fn nfo(i: &mut Item, files: &[PathBuf], names: &[&str]) {
    let Some(p) = names.iter().find_map(|n| {
        files
            .iter()
            .find(|f| ext(f) == "nfo" && stem(f).eq_ignore_ascii_case(n))
    }) else {
        return;
    };
    let Some(text) = fs::metadata(p)
        .ok()
        .filter(|m| m.len() < 4 << 20)
        .and_then(|_| fs::read(p).ok())
    else {
        return;
    };
    let text = String::from_utf8_lossy(&text);
    let mut r = Reader::from_str(&text);
    let (mut path, mut value, mut attr): (Vec<String>, String, String) =
        (vec![], String::new(), String::new());
    let mut actor = Person::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(s)) => {
                if path.len() > 64 {
                    break;
                }
                path.push(String::from_utf8_lossy(s.name().as_ref()).to_lowercase());
                attr = s
                    .attributes()
                    .flatten()
                    .find(|a| a.key.as_ref() == b"type")
                    .map(|a| String::from_utf8_lossy(&a.value).to_lowercase())
                    .unwrap_or_default();
                value.clear();
            }
            Ok(Event::Text(t)) => value.push_str(&t.decode().unwrap_or_default()),
            Ok(Event::CData(t)) => value.push_str(&String::from_utf8_lossy(&t)),
            Ok(Event::GeneralRef(g)) => match g.resolve_char_ref() {
                Ok(Some(c)) => value.push(c),
                _ => value.push_str(match g.as_ref() {
                    b"amp" => "&",
                    b"lt" => "<",
                    b"gt" => ">",
                    b"quot" => "\"",
                    b"apos" => "'",
                    _ => "",
                }),
            },
            Ok(Event::End(_)) => {
                let v: String = value.trim().chars().take(20_000).collect();
                let tag = path.pop().unwrap_or_default();
                let up = path.last().map(String::as_str).unwrap_or("");
                if path.len() == 1 && tag == "actor" {
                    let mut a = std::mem::take(&mut actor);
                    a.kind = "Actor".into();
                    if !a.name.is_empty() {
                        i.people.push(a)
                    }
                } else if up == "actor" {
                    match tag.as_str() {
                        "name" => actor.name = v,
                        "role" => actor.role = v,
                        _ => {}
                    }
                } else if path.len() == 1 && !v.is_empty() {
                    match tag.as_str() {
                        // A season's place in the list is its number, not its name, and the
                        // specials are always called so, as in Jellyfin
                        "title" | "name" | "localtitle" | "seasonname"
                            if i.kind == Kind::Season =>
                        {
                            if i.index != Some(0) {
                                i.name = v;
                                i.named = true
                            }
                        }
                        "title" => {
                            i.sort = sort_name(&v);
                            i.name = v;
                            i.named = true
                        }
                        "sorttitle" => i.sort = sort_name(&v),
                        "originaltitle" => i.original = Some(v),
                        "plot" => i.overview = Some(v),
                        "tagline" => i.tagline = Some(v),
                        "year" => {
                            if let Ok(y) = v.parse() {
                                i.year = Some(y);
                                i.dated = true
                            }
                        }
                        "premiered" | "aired" | "releasedate" => {
                            if let Some(d) = parse_date(&v) {
                                i.premiere = Some(d);
                                i.dated = true
                            }
                        }
                        "mpaa" => i.official = Some(v),
                        "rating" => i.rating = v.replace(',', ".").parse().ok(),
                        "criticrating" => i.critic = v.parse().ok(),
                        "genre" => i.genres.extend(v.split('/').map(|g| g.trim().to_string())),
                        "studio" => i.studios.push(v),
                        "tag" => i.tags.push(v),
                        // One element for each artist, and nothing is split
                        "artist" if i.kind == Kind::MusicVideo => i.artists.push(v),
                        "album" if i.kind == Kind::MusicVideo => i.album = Some(v),
                        "director" | "credits" | "writer" => i.people.push(Person {
                            name: v,
                            role: String::new(),
                            kind: if tag == "director" {
                                "Director"
                            } else {
                                "Writer"
                            }
                            .into(),
                        }),
                        "season" if i.kind == Kind::Episode => {
                            i.parent_index = v.parse().ok().or(i.parent_index)
                        }
                        "episode" if i.kind == Kind::Episode => {
                            i.index = v.parse().ok().or(i.index)
                        }
                        "tmdbid" => {
                            i.ids.insert("Tmdb".into(), v);
                        }
                        "imdbid" | "imdb_id" => {
                            i.ids.insert("Imdb".into(), v);
                        }
                        "uniqueid" if matches!(attr.as_str(), "tmdb" | "imdb" | "tvdb") => {
                            i.ids.insert(
                                match attr.as_str() {
                                    "tmdb" => "Tmdb",
                                    "imdb" => "Imdb",
                                    _ => "Tvdb",
                                }
                                .into(),
                                v,
                            );
                        }
                        _ => {}
                    }
                } else if up == "rating" && tag == "value" && i.rating.is_none() {
                    i.rating = v.parse().ok();
                }
                value.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    // Nothing real comes near this
    let short = |s: &mut String| {
        if let Some((n, _)) = s.char_indices().nth(500) {
            s.truncate(n)
        }
    };
    i.people.truncate(500);
    for p in &mut i.people {
        short(&mut p.name);
        short(&mut p.role)
    }
    for l in [&mut i.genres, &mut i.studios, &mut i.tags] {
        l.truncate(200);
        l.iter_mut().for_each(short)
    }
    for s in [&mut i.name, &mut i.sort] {
        short(s)
    }
    i.artists.truncate(50);
    i.artists.iter_mut().for_each(short);
    let mut seen = HashSet::new();
    i.artists.retain(|a| seen.insert(a.to_lowercase()));
    for s in [&mut i.original, &mut i.official, &mut i.album]
        .into_iter()
        .flatten()
    {
        short(s)
    }
    i.ids.values_mut().for_each(short);
    let mut seen = HashSet::new();
    i.genres
        .retain(|g| !g.is_empty() && seen.insert(g.to_lowercase()));
    seen.clear();
    i.studios.retain(|g| seen.insert(g.to_lowercase()));
    if i.year.is_none() {
        i.year = i.premiere.and_then(|p| iso(p)[..4].parse().ok())
    }
}

/// Whether a folder of a mixed library is a series (SeriesResolver.cs)
fn is_a_series(dir: &Path) -> bool {
    let Ok(d) = list(dir) else {
        return false;
    };
    let name = file(dir);
    d.files
        .iter()
        .any(|f| file(f).eq_ignore_ascii_case("tvshow.nfo"))
        || d.dirs
            .iter()
            .any(|f| seasons::in_mixed(&file(f), &name) && !f.join(".ignore").exists())
}

/// What a home video or music video takes from inside its file where nothing has said it: no .nfo
/// file, and for a music video's year no name either.
/// The year and day in Jellyfin's order (FFProbeVideoInfo.cs): a tag, else the day the file was
/// made, unless that contradicts the year. A music video's artists and album as well. Films, series
/// and episodes are not given any of this.
fn from_file(i: &mut Item) {
    let year_of = |t: i64| iso(t)[..4].parse::<i64>().ok();
    let tags = &i.probe.tags;
    i.year = i.year.or(tags.year).or_else(|| tags.date.and_then(year_of));
    i.premiere = i.premiere.or(tags.date).or_else(|| {
        tags.created
            .filter(|&made| i.year.is_none_or(|y| year_of(made) == Some(y)))
    });
    i.year = i.year.or_else(|| i.premiere.and_then(year_of));
    if i.kind == Kind::MusicVideo {
        if i.artists.is_empty() {
            i.artists = tags.artists.clone()
        }
        i.album = i.album.take().or_else(|| tags.album.clone())
    }
}

/// One series: the folders that hold it, at most one from each folder of the library
struct Show {
    /// The name its folders have, in small letters, and the year where one of them says it
    name: String,
    year: Option<i64>,
    /// Which folders of the library `dirs` come from
    from: Vec<usize>,
    dirs: Vec<PathBuf>,
}

struct Scan<'a> {
    old: HashMap<String, (String, Probe)>,
    new: Vec<(String, String, Probe)>,
    seen: HashSet<String>,
    items: Vec<Item>,
    problems: Vec<String>,
    stop: &'a dyn Fn() -> bool,
    store: &'a Store,
    /// Files during which the server died before. `last`: also those are read where that has
    /// happened only once.
    hard: Marks,
    last: bool,
    left: HashSet<PathBuf>,
    later: bool,
    saved: std::time::Instant,
    /// What is known of the lists in the folder that is being looked at
    packs: HashMap<PathBuf, Probe>,
    /// The folders of a mixed library that are series, and so not looked into for films
    serials: HashSet<PathBuf>,
}
/// What holds for all of one library whose folders are shown as they are
struct Folders<'a> {
    view: &'a str,
    /// What a video in them is
    kind: Kind,
    /// The library's own folders
    roots: &'a [PathBuf],
}
/// What lies around a disc's folder
#[derive(Clone, Copy, PartialEq, Eq)]
enum Inside {
    /// The disc's folder is the library's own
    Nothing,
    /// It lies directly in the library
    Library,
    /// It lies in a folder of the library, which may be the film's
    AFolder,
}
/// A file that is an episode, and what its names say about it
struct EpisodeFile<'a> {
    /// What gives it its id: the file itself, or the folder of a disc
    key: &'a Path,
    /// The file that plays
    path: PathBuf,
    /// Its name without the ending
    st: &'a str,
    /// Which episode that says it is
    told: Option<Found>,
    /// The season of the folder it lies in
    season: Option<i64>,
}
/// The state of a file. The number at the front goes up when more is read from a file, so that
/// known films are read again. AVI and transport streams have a number of their own: when only
/// their reader learns more, the others need not be read again.
fn stamp(path: &Path, m: &fs::Metadata) -> String {
    let number = match ext(path).as_str() {
        "avi" | "divx" | "ts" | "m2ts" | "mts" => 5,
        _ => 6,
    };
    format!(
        "{number}:{}:{}",
        m.modified().map(to_ticks).unwrap_or(0),
        m.len()
    )
}
impl<'a> Scan<'a> {
    fn new(store: &'a Store, last: bool, stop: &'a dyn Fn() -> bool) -> Self {
        let now = Self::marks(store);
        let (hard, new) = store.reading.marks(now.clone(), crate::util::now());
        for p in new {
            log(format!(
                "from now on {p} is left alone: the server stopped twice while reading it"
            ));
            store.note(
                "FileSkipped",
                &format!(
                    "{} is left alone: the server stopped twice while reading it. Scan again to \
                try once more.",
                    file(Path::new(&p))
                ),
                &p,
                crate::api::NOBODY,
                "Warning",
            );
        }
        let s = Self {
            old: store.probes(),
            new: vec![],
            seen: HashSet::new(),
            items: vec![],
            problems: vec![],
            stop,
            store,
            hard,
            last,
            left: HashSet::new(),
            later: false,
            saved: std::time::Instant::now(),
            packs: HashMap::new(),
            serials: HashSet::new(),
        };
        if s.hard != now {
            s.keep()
        }
        s
    }
    fn marks(store: &Store) -> Marks {
        store
            .meta("hard")
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
    fn keep(&self) {
        self.store.set_meta(
            "hard",
            (!self.hard.is_empty())
                .then(|| serde_json::to_string(&self.hard).unwrap())
                .as_deref(),
        )
    }
    /// Reads a file and notes which one first, see `guard`. None: it is left alone, or this program
    /// has made a mistake with it. A file during which the server died once is read after all
    /// others, so that they are safe by then, whatever the reason was.
    fn careful<T>(&mut self, path: &Path, stamp: &str, read: impl FnOnce() -> T) -> Option<T> {
        let (key, stamp) = (
            path.display().to_string(),
            format!("{}:{stamp}", env!("CARGO_PKG_VERSION")),
        );
        let times = self
            .hard
            .get(&key)
            .filter(|h| h.0 == stamp)
            .map_or(0, |h| h.1);
        if times >= TWICE || times > 0 && !self.last {
            self.left.insert(path.into());
            self.later |= times < TWICE;
            return None;
        }
        self.store.reading.begin(&key, &stamp);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read))
            .map_err(|_| log(format!("cannot read {key}: a mistake in this program")))
            .ok();
        self.store.reading.end();
        if self.hard.remove(&key).is_some() {
            self.keep()
        }
        r
    }
    /// The folders were read to the end. Files that are gone need no mark.
    fn done(&mut self) {
        let n = self.hard.len();
        self.hard.retain(|p, _| Path::new(p).exists());
        if self.hard.len() != n {
            self.keep()
        }
    }
    /// Whether a folder of a library can be read and holds anything at all. If not, its drive or
    /// memory card is most likely out: many systems leave an empty folder in its place. Jellyfin
    /// leaves such a folder out of its scan too (IsLibraryFolderAccessible). It counts as a
    /// problem, so that nothing that was made for its films is cleared away meanwhile.
    fn there(&mut self, d: &Path) -> bool {
        let problem = match fs::read_dir(d).map(|mut e| e.next().is_none()) {
            Ok(false) => return true,
            Ok(true) => "is empty. If it is on a card or drive, check that it is there".into(),
            Err(x) => x.to_string(),
        };
        self.problems.push(format!("{}: {problem}", d.display()));
        false
    }
    fn list(&mut self, d: &Path) -> Dir {
        list(d).unwrap_or_else(|x| {
            self.problems.push(format!("{}: {x}", d.display()));
            Dir {
                files: vec![],
                dirs: vec![],
            }
        })
    }
    /// Takes films that are cut into pieces for one film each, and hides the pieces
    fn whole(&mut self, d: Dir) -> (Dir, Vec<PathBuf>) {
        let lists: Vec<_> = d
            .files
            .iter()
            .filter(|f| pack::is_list(f))
            .cloned()
            .collect();
        if lists.is_empty() {
            let v = d.files.iter().filter(|f| is_video(f)).cloned().collect();
            return (d, v);
        }
        self.packs.clear();
        let (mut parts, mut good, mut bad) = (HashSet::new(), vec![], false);
        for l in lists {
            let base = l.parent().unwrap_or(Path::new("")).to_path_buf();
            let stamp = fs::metadata(&l).map(|m| stamp(&l, &m)).unwrap_or_default();
            match self
                .careful(&l, &stamp, || pack::read(&l))
                .unwrap_or_else(|| Err("it cannot be read".into()))
            {
                // It stays in the library, without details. Which pieces are its own is not known
                // then, so all that look like some are hidden.
                Err(_) if self.left.contains(&l) => {
                    bad = true;
                    parts.extend(d.dirs.iter().filter(|x| pieces(x)).cloned());
                    good.push((l, true))
                }
                Ok(k) => {
                    let own = file(&l);
                    // The first part of the path is enough: a piece in this folder, or the folder
                    // with the pieces
                    parts.extend(
                        k.files
                            .iter()
                            .filter(|f| **f != own)
                            .filter_map(|f| f.split('/').next())
                            .map(|f| base.join(f)),
                    );
                    good.push((
                        l.clone(),
                        k.files.iter().any(|f| *f != own && f.ends_with(".m3u8")),
                    ));
                    self.packs.insert(l, k.probe);
                }
                Err(x) => {
                    bad = true;
                    log(format!("left out {}: {x}", l.display()))
                }
            }
        }
        // What can be read comes first, HLS before DASH, and a list of versions before a single
        // version
        good.retain(|g| !parts.contains(&g.0));
        good.sort_by_key(|g| (self.left.contains(&g.0), ext(&g.0) == "mpd", !g.1));
        let mut names = HashSet::new();
        good.retain(|g| {
            let s = stem(&g.0).to_lowercase();
            names.insert(if pack::plain_name(&s) {
                String::new()
            } else {
                s
            })
        });
        let hide = |f: &PathBuf| {
            parts.contains(f)
                || pack::is_list(f)
                || (bad && matches!(ext(f).as_str(), "ts" | "m4s"))
        };
        let d = Dir {
            files: d.files.into_iter().filter(|f| !hide(f)).collect(),
            dirs: d.dirs.into_iter().filter(|f| !parts.contains(f)).collect(),
        };
        let v = d
            .files
            .iter()
            .filter(|f| is_video(f))
            .cloned()
            .chain(good.into_iter().map(|g| g.0))
            .collect();
        (d, v)
    }
    /// Takes a BDMV folder out of `d`, so that nothing in it is listed by the usual way, and says
    /// what it is: a film's disc or a camcorder's card.
    fn disc(&mut self, d: &mut Dir) -> Option<Disc> {
        let at = d.dirs.iter().position(|x| disc::is_bdmv(x))?;
        let bdmv = d.dirs.remove(at);
        disc::read(&bdmv).unwrap_or_else(|x| {
            self.problems.push(format!("{}: {x}", bdmv.display()));
            None
        })
    }
    /// The disc in folder `dir` as one film, with `d` holding what is beside it. Its id comes from
    /// the folder, so that it stays when another stream is the largest one, and each disc of a
    /// film has its own. `inside`: the folder around `dir` is in the library, not the library
    /// itself, so it may be the film's own.
    fn disc_film(&mut self, dir: &Path, stream: PathBuf, d: &Dir, inside: Inside, view: &str) {
        let folder = file(dir);
        let around = dir.parent().filter(|_| inside == Inside::AFolder);
        let mark = disc::mark(&folder);
        // The folder around it is the film's where the disc's own says only which disc it is, or
        // names the same film
        let films = around.filter(|a| {
            mark.as_ref().is_some_and(|(before, _)| {
                let same = title_year(before).0.to_lowercase();
                before.is_empty() || same == title_year(&file(a)).0.to_lowercase()
            })
        });
        // Which name the film has: without a film's folder, "Disc 1" is all there is
        let (name, disc) = match (&mark, films) {
            (Some(("", disc)), Some(film)) => (file(film), Some(disc.clone())),
            (Some((before, disc)), _) if !before.is_empty() => {
                (before.to_string(), Some(disc.clone()))
            }
            _ => (folder.clone(), None),
        };
        let (title, year) = title_year(&name);
        let mut i = Item::new(Kind::Movie, dir, title.clone(), view, view);
        i.year = year;
        i.disc = disc;
        i.set_title(&title);
        i.path = stream;
        self.video(&mut i, &d.files);
        // Subtitles beside BDMV have the disc folder's name, not the stream's
        i.subs = subtitles(&dir.join(format!("{folder}.m2ts")), &d.files);
        // The disc's own pictures and .nfo come first, then the film's
        let mut beside = d.files.clone();
        beside.extend(films.map(|f| self.list(f).files).unwrap_or_default());
        art(&mut i, &beside, Some(&name), inside != Inside::Nothing);
        let film = films.map(file).unwrap_or_default();
        let names = [folder.as_str(), name.as_str(), "movie", film.as_str()];
        nfo(
            &mut i,
            &beside,
            &names[..if inside == Inside::Nothing { 1 } else { 4 }],
        );
        if i.named {
            // The .nfo file names the film, not the disc
            let (title, sort) = (i.name.clone(), i.sort.clone());
            i.set_title(&title);
            if sort != sort_name(&title) {
                i.sort = format!("{sort} {}", sort_name(i.disc.as_deref().unwrap_or("")));
            }
        }
        self.items.push(i);
    }
    /// For Film (2020)/hls/master.m3u8: the folder that has the film's name
    fn home(v: &Path, root: &Path) -> Option<PathBuf> {
        if !pack::is_list(v) || !pack::plain_name(&stem(v)) {
            return None;
        }
        let mut d = v.parent()?;
        while d != root && pack::plain_name(&file(d)) {
            d = d.parent()?
        }
        (d != root).then(|| d.to_path_buf())
    }
    fn video(&mut self, i: &mut Item, files: &[PathBuf]) {
        let key = i.path.display().to_string();
        if let Ok(m) = fs::metadata(&i.path) {
            let t = m.modified().map(to_ticks).unwrap_or(0);
            i.size = m.len();
            i.created = m.created().map(to_ticks).unwrap_or(t).max(t);
            let stamp = stamp(&i.path, &m);
            i.probe = match self.old.get(&key) {
                Some((s, p)) if *s == stamp => p.clone(),
                _ => {
                    let path = i.path.clone();
                    // A list was read a moment ago, or there was a reason not to
                    let p = if pack::is_list(&path) {
                        self.packs.remove(&path)
                    } else {
                        self.careful(&path, &stamp, || probe::probe(&path))
                    };
                    if let Some(p) = &p {
                        self.new.push((key.clone(), stamp, p.clone()))
                    }
                    // Kept as it goes, so that a scan that is cut short does not begin from nothing
                    if self.new.len() >= 1000 || self.saved.elapsed().as_secs() >= 10 {
                        self.store.save_probes(&self.new, &[]);
                        self.new.clear();
                        self.saved = std::time::Instant::now()
                    }
                    p.unwrap_or_else(|| Probe {
                        container: ext(&path),
                        ..Default::default()
                    })
                }
            };
        }
        if i.probe.size > 0 {
            i.size = i.probe.size
        }
        self.seen.insert(key);
        i.subs = subtitles(&i.path, files);
    }
    fn movie(&mut self, v: &Path, name: &str, d: &Dir, alone: bool, view: &str) {
        let (title, year) = title_year(name);
        let mut i = Item::new(Kind::Movie, v, title, view, view);
        i.year = year;
        let s = stem(v);
        self.video(&mut i, &d.files);
        art(&mut i, &d.files, Some(&s), alone);
        let names = [s.as_str(), "movie", name];
        nfo(&mut i, &d.files, if alone { &names } else { &names[..1] });
        self.items.push(i);
    }
    fn movies(&mut self, dir: &Path, view: &str, depth: usize) {
        if (self.stop)() {
            return;
        }
        let mut d = self.list(dir);
        match self.disc(&mut d) {
            Some(Disc::Film(stream)) => {
                let inside = match depth {
                    0 => Inside::Nothing,
                    1 => Inside::Library,
                    _ => Inside::AFolder,
                };
                self.disc_film(dir, stream, &d, inside, view);
                // The whole folder is this film. Only at the top of a library may others lie
                // beside it.
                if depth > 0 {
                    return;
                }
            }
            // The recordings, two folders down, and nothing else of the card
            Some(Disc::Camera(stream)) if depth < 5 => self.movies(&stream, view, depth + 2),
            _ => {}
        }
        let (d, mut vids) = self.whole(d);
        let mut root = dir;
        for _ in 0..depth {
            root = root.parent().unwrap_or(root)
        }
        vids.retain(|v| {
            let Some(h) = Self::home(v, root) else {
                return true;
            };
            if h == dir {
                self.movie(v, &file(&h), &d, true, view)
            } else {
                let up = self.list(&h);
                self.movie(v, &file(&h), &up, true, view)
            }
            false
        });
        if depth > 0 && vids.len() == 1 {
            let folder = file(dir);
            // A folder named after the film is the better name, but not a folder such as "Comedy"
            let own = title_year(&folder).1.is_some()
                || stem(&vids[0])
                    .to_lowercase()
                    .starts_with(&folder.to_lowercase());
            let name = if own { folder } else { stem(&vids[0]) };
            self.movie(&vids[0], &name, &d, own, view);
        } else {
            for v in &vids {
                self.movie(v, &stem(v), &d, false, view)
            }
        }
        if depth < DEEPEST {
            for s in d.dirs.iter().filter(|s| depth == 0 || !is_extras(s)) {
                if !self.serials.contains(s) {
                    self.movies(s, view, depth + 1)
                }
            }
        }
    }
    /// A kind that was written into the settings file by hand, or by a newer version: nothing in it
    /// is read, as taking it for films would show it wrongly
    fn unknown_library(&mut self, name: &str, kind: &str) {
        self.problems.push(format!(
            "{name}: the kind of library \"{kind}\" is not known, so nothing in it was read"
        ));
    }
    /// Folders as they are, and every video in them under the name of its file: home videos and
    /// music videos
    fn folder_library(&mut self, folders: &[PathBuf], view: &str, kind: Kind) {
        let of = Folders {
            view,
            kind,
            roots: folders,
        };
        for folder in folders {
            if self.there(folder) {
                let mut d = self.list(folder);
                // A disc at the top of a library is one video, beside which others may lie
                let recordings = match self.disc(&mut d) {
                    Some(Disc::Film(stream)) => {
                        self.folder_disc(folder, stream, &d, view, &of);
                        None
                    }
                    Some(Disc::Camera(stream)) => Some(stream),
                    None => None,
                };
                let (d, vids) = self.whole(d);
                self.folder_contents((d, vids), recordings, view, &of, 0);
            }
        }
    }
    /// What lies in a folder `depth` below one of the library's own folders, with its videos.
    /// `recordings`: where those of a camcorder's card are, which are shown in the folder that
    /// holds the card. Videos and folders belong to `parent`.
    fn folder_contents(
        &mut self,
        (d, vids): (Dir, Vec<PathBuf>),
        recordings: Option<PathBuf>,
        parent: &str,
        of: &Folders,
        depth: usize,
    ) {
        if (self.stop)() {
            return;
        }
        // As in Jellyfin, a picture called poster.jpg is the video's where there is only one
        let alone = depth > 0 && vids.len() == 1;
        for v in &vids {
            self.folder_video(v, &d.files, alone, parent, of);
        }
        if let Some(stream) = recordings {
            let card = self.list(&stream);
            let (card, vids) = self.whole(card);
            for v in &vids {
                self.folder_video(v, &card.files, false, parent, of);
            }
        }
        if depth >= DEEPEST {
            return;
        }
        for folder in d.dirs {
            // One of the library's own folders inside another one is read for itself, and a
            // folder that is to be ignored is not shown as an empty one
            if (depth == 0 || !is_extras(&folder))
                && !of.roots.contains(&folder)
                && !folder.join(".ignore").exists()
            {
                self.shown_folder(&folder, parent, of, depth + 1);
            }
        }
    }
    fn shown_folder(&mut self, dir: &Path, parent: &str, of: &Folders, depth: usize) {
        if (self.stop)() {
            return;
        }
        let mut d = self.list(dir);
        let recordings = match self.disc(&mut d) {
            // A film's disc is one video in place of its folder
            Some(Disc::Film(stream)) => return self.folder_disc(dir, stream, &d, parent, of),
            Some(Disc::Camera(stream)) => Some(stream),
            None => None,
        };
        let (d, vids) = self.whole(d);
        // A folder with one music video and no folder of its own is not shown: the video takes
        // its place, with the folder's pictures, under its own file's name (MovieResolver.cs,
        // FindMovie). Folders of extras and ignored ones do not count.
        if of.kind == Kind::MusicVideo
            && recordings.is_none()
            && vids.len() == 1
            && !d
                .dirs
                .iter()
                .any(|f| !is_extras(f) && !f.join(".ignore").exists())
        {
            return self.folder_video(&vids[0], &d.files, true, parent, of);
        }
        let name = file(dir);
        let mut folder = Item::new(Kind::Folder, dir, name.clone(), parent, of.view);
        art(&mut folder, &d.files, Some(&name), true);
        folder.primary = pick(&d.files, &picture_names(&name, true, &FOLDER_PICTURES));
        let from = self.items.len();
        self.folder_contents((d, vids), recordings, &folder.id, of, depth);
        // As a series: as new as the newest in it
        let newest = self.items[from..].iter().map(|i| i.created).max();
        folder.created = newest.unwrap_or_else(|| {
            fs::metadata(dir)
                .and_then(|m| m.modified())
                .map(to_ticks)
                .unwrap_or(0)
        });
        self.items.push(folder);
    }
    /// The disc in folder `dir` as one video
    fn folder_disc(&mut self, dir: &Path, stream: PathBuf, d: &Dir, parent: &str, of: &Folders) {
        let name = file(dir);
        let mut i = Item::new(of.kind, dir, name.clone(), parent, of.view);
        i.path = stream;
        self.video(&mut i, &d.files);
        i.subs = subtitles(&dir.join(format!("{name}.m2ts")), &d.files);
        art(&mut i, &d.files, Some(&name), true);
        nfo(&mut i, &d.files, &[&name]);
        if of.kind == Kind::MusicVideo && !of.roots.iter().any(|r| r == dir) {
            i.year = i.year.or_else(|| year_in_name(&name));
        }
        from_file(&mut i);
        self.items.push(i);
    }
    fn folder_video(
        &mut self,
        v: &Path,
        files: &[PathBuf],
        alone: bool,
        parent: &str,
        of: &Folders,
    ) {
        let s = stem(v);
        // master.m3u8 says nothing: the folder that holds it does
        let name = match v.parent() {
            Some(dir) if pack::is_list(v) && pack::plain_name(&s) => file(dir),
            _ => s.clone(),
        };
        // Jellyfin reads a music video's year from its name, and where it is alone in its folder
        // from the folder's. A home video's name says nothing.
        let in_name = (of.kind == Kind::MusicVideo)
            .then(|| {
                year_in_name(&name).or_else(|| year_in_name(&file(v.parent()?)).filter(|_| alone))
            })
            .flatten();
        let mut i = Item::new(of.kind, v, name, parent, of.view);
        self.video(&mut i, files);
        art(&mut i, files, Some(&s), alone);
        i.primary = pick(files, &picture_names(&s, alone, &VIDEO_PICTURES));
        nfo(&mut i, files, &[&s]);
        // After the .nfo file, which goes first, and before the file's own date
        i.year = i.year.or(in_name);
        from_file(&mut i);
        self.items.push(i);
    }
    /// Films and series side by side, decided for each folder that lies directly in the library:
    /// with a tvshow.nfo or a season folder in it, it is a series, as in a series library.
    /// Everything else is read as in a film library, so names of episodes alone make no series.
    fn mixed_library(&mut self, folders: &[PathBuf], view: &mut Item) {
        let mut files = vec![];
        let mut shows: Vec<Show> = vec![];
        for (folder, path) in folders.iter().enumerate() {
            if !self.there(path) {
                continue;
            }
            let d = self.list(path);
            for x in d.dirs {
                if is_a_series(&x) {
                    self.serials.insert(x.clone());
                    self.gather(&mut shows, folder, x)
                }
            }
            files.extend(d.files);
            self.movies(path, &view.id, 0);
        }
        self.serials.clear();
        for x in shows {
            self.series(&x.dirs, &view.id)
        }
        art(view, &files, None, true);
    }
    fn film_library(&mut self, folders: &[PathBuf], view: &str) {
        for folder in folders {
            if self.there(folder) {
                self.movies(folder, view, 0);
            }
        }
    }
    fn series_library(&mut self, folders: &[PathBuf], view: &mut Item) {
        // The pictures of all folders together, so that the first folder that has one wins
        let mut files = vec![];
        let mut shows: Vec<Show> = vec![];
        for (folder, path) in folders.iter().enumerate() {
            if !self.there(path) {
                continue;
            }
            let d = self.list(path);
            for x in d.dirs {
                self.gather(&mut shows, folder, x)
            }
            files.extend(d.files);
        }
        for x in shows {
            self.series(&x.dirs, &view.id)
        }
        art(view, &files, None, true);
    }
    /// The ids that the folder's own tvshow.nfo gives
    fn own_ids(&self, dir: &Path) -> BTreeMap<String, String> {
        let mut i = Item::new(Kind::Series, dir, String::new(), "", "");
        // A folder that cannot be read is reported when it is scanned
        let files = list(dir).map(|d| d.files).unwrap_or_default();
        nfo(&mut i, &files, &["tvshow"]);
        i.ids
    }
    /// Puts the series folder `dir`, found in folder number `folder` of the library, with the same
    /// series from an earlier folder: same name, and no different year or number in an .nfo file.
    /// Within one folder of the library, each folder stays a series of its own. Where several
    /// could be meant, the one with the same year is, and without such a one it stays apart.
    fn gather(&self, shows: &mut Vec<Show>, folder: usize, dir: PathBuf) {
        let (title, year) = title_year(&file(&dir));
        let name = title.to_lowercase();
        let fits: Vec<usize> = (0..shows.len())
            .filter(|&n| {
                let s = &shows[n];
                s.name == name
                    && !s.from.contains(&folder)
                    && (s.year.is_none() || year.is_none() || s.year == year)
                    && !s.dirs.contains(&dir)
                    && {
                        let new = self.own_ids(&dir);
                        !s.dirs.iter().any(|d| {
                            let old = self.own_ids(d);
                            new.iter().any(|(k, v)| old.get(k).is_some_and(|o| o != v))
                        })
                    }
            })
            .collect();
        let meant = fits
            .iter()
            .find(|&&n| shows[n].year == year)
            .or(match fits.as_slice() {
                [only] => Some(only),
                _ => None,
            });
        match meant {
            Some(&n) => {
                let s = &mut shows[n];
                s.year = s.year.or(year);
                s.from.push(folder);
                s.dirs.push(dir);
            }
            None => shows.push(Show {
                name,
                year,
                from: vec![folder],
                dirs: vec![dir],
            }),
        }
    }
    /// One episode of what `found` says, with `files` beside it
    fn episode(&mut self, found: EpisodeFile, files: &[PathBuf], view: &str) -> Item {
        let EpisodeFile {
            key,
            path,
            st,
            told,
            season: n,
        } = found;
        let mut e = Item::new(Kind::Episode, key, String::new(), "", view);
        e.path = path;
        match told {
            Some(Found::Number {
                season,
                episode,
                end,
            }) => (e.parent_index, e.index, e.index_end) = (season, Some(episode), end),
            Some(Found::Date(day, year)) => (e.premiere, e.year) = (Some(day), Some(year)),
            None => {}
        }
        e.parent_index = e.parent_index.or(n).or(Some(1));
        // Only S01E02 and 1x02 give an episode another name than its file's. In a name without
        // them, the "x" of "1920x1080" would be taken for one.
        e.name = match episode_numbers(st) {
            Some(_) => episode_title(st).or(e.index.map(|x| format!("Episode {x}"))),
            None => None,
        }
        .unwrap_or_else(|| st.to_string());
        self.video(&mut e, files);
        if disc::title(&e.path).is_some() {
            // Subtitles beside BDMV have the folder's name, not the stream's
            e.subs = subtitles(&key.join(format!("{st}.m2ts")), files);
        }
        art(&mut e, files, Some(st), false);
        e.primary = e.primary.or(e.thumb.take());
        nfo(&mut e, files, &[st]);
        let day = e
            .day()
            .map(|d| format!("{} - ", &iso(d)[..10]))
            .unwrap_or_default();
        e.sort = format!(
            "{:05} - {:05} - {day}{}",
            e.parent_index.unwrap_or(0),
            e.index.unwrap_or(0),
            e.name.to_lowercase()
        );
        e
    }
    /// One series from its folders. The first one gives the series and its seasons their ids.
    fn series(&mut self, dirs: &[PathBuf], view: &str) {
        let dir = dirs[0].as_path();
        // What lies in the series folders themselves, the first one's first
        let mut beside = vec![];
        for d in dirs {
            beside.extend(self.list(d).files);
        }
        let (title, year) = title_year(&file(dir));
        let mut s = Item::new(Kind::Series, dir, title, view, view);
        s.year = year.or_else(|| dirs.iter().find_map(|d| title_year(&file(d)).1));
        art(&mut s, &beside, None, true);
        nfo(&mut s, &beside, &["tvshow"]);
        let mut found: Vec<(Item, Option<i64>, PathBuf)> = vec![];
        // The last one is looked at first, so the first folder goes in last
        let mut folders: Vec<_> = dirs
            .iter()
            .rev()
            .map(|d| (d.clone(), None, 0, d.as_path()))
            .collect();
        while let Some((p, n, depth, root)) = folders.pop() {
            if (self.stop)() {
                return;
            }
            let mut d = self.list(&p);
            let found_disc = self.disc(&mut d);
            if let Some(Disc::Film(stream)) = &found_disc {
                // A disc in a series is one episode, if its folder's name says which, as in
                // Jellyfin. Without that it might hold several, and its recordings are listed below.
                let st = file(&p);
                let told = which_episode(&st, &in_library(&p, root, ".mp4"), None);
                // Only what Jellyfin takes for a season folder: "S01E03" is none
                let season = seasons::as_jellyfin(&st, &file(root));
                // "Disc 2" of a season's box holds several episodes. Its number is the disc's, not
                // an episode's, so its recordings are listed below like those of an unnamed disc.
                let of_a_box = disc::mark(&st).is_some();
                if !of_a_box
                    && told
                        .as_ref()
                        .is_some_and(|t| is_one_episode(season, t, depth))
                {
                    // The season is that of the folder around it, not a number in its own name
                    let around = p.parent().unwrap_or(dir);
                    let n = (depth > 1)
                        .then(|| {
                            let series = file(root);
                            let above = around.parent().filter(|_| depth > 2).map(file);
                            let above = above.and_then(|a| seasons::number(&a, &series));
                            folder_season(&file(around), &series, above, depth == 2)
                        })
                        .flatten();
                    let disc = EpisodeFile {
                        key: &p,
                        path: stream.clone(),
                        st: &st,
                        told,
                        season: n,
                    };
                    let e = self.episode(disc, &d.files, view);
                    found.push((e, n, around.to_path_buf()));
                    continue;
                }
            }
            // Read like the files of any folder, two further down, so that none is out of reach
            let clips = match &found_disc {
                Some(Disc::Camera(stream)) => Some(stream.as_path()),
                Some(Disc::Film(stream)) => stream.parent(),
                None => None,
            };
            // Down to a disc in a folder of a season ("Season 1/Disc 2"); nothing is looked for
            // below the recordings themselves
            if let Some(clips) = clips.filter(|_| depth <= 2) {
                folders.push((clips.to_path_buf(), n, depth + 2, root))
            }
            let (d, vids) = self.whole(d);
            for v in &vids {
                let home = Self::home(v, root);
                let (st, told_by) = match &home {
                    Some(h) => (file(h), in_library(h, root, ".mp4")),
                    None => (stem(v), in_library(v, root, "")),
                };
                let around = v.parent().filter(|&x| x != root).map(file);
                // Read for numbers, "00000" would move a disc in "Season 2" to the specials
                let told_by = if disc::is_stream(v) { "" } else { &told_by };
                let told = which_episode(&st, told_by, around.as_deref());
                let one = EpisodeFile {
                    key: v,
                    path: v.clone(),
                    st: &st,
                    told,
                    season: n,
                };
                let e = self.episode(one, &d.files, view);
                found.push((e, n, p.clone()));
            }
            if depth < 3 {
                for q in d.dirs.iter().filter(|q| !is_extras(q)) {
                    let season = folder_season(&file(q), &file(root), n, depth == 0);
                    folders.push((q.clone(), season, depth + 1, root))
                }
            }
        }
        if found.is_empty() {
            return;
        }
        let mut seasons: BTreeMap<i64, Item> = BTreeMap::new();
        // The folders that are a season's own, of which there may be one in each series folder
        let mut homes: BTreeMap<i64, Vec<PathBuf>> = BTreeMap::new();
        for (mut e, folder, p) in found {
            let n = e.parent_index.unwrap_or(1);
            if folder == Some(n) {
                let of_it = homes.entry(n).or_default();
                if !of_it.contains(&p) {
                    of_it.push(p.clone())
                }
            }
            let season = seasons.entry(n).or_insert_with(|| {
                let own = folder == Some(n);
                let at = if own {
                    p.clone()
                } else {
                    dir.join(format!("season-{n}"))
                };
                let mut x = Item::new(
                    Kind::Season,
                    &at,
                    if n == 0 {
                        "Specials".into()
                    } else {
                        format!("Season {n}")
                    },
                    &s.id,
                    view,
                );
                x.id = md5_hex(&format!("Season:{}:{n}", dir.display()));
                x.sort = format!("{n:05}");
                (x.index, x.series, x.year) = (Some(n), Some(s.id.clone()), None);
                x
            });
            season.created = season.created.max(e.created);
            season.premiere = match (season.premiere, e.premiere) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            s.created = s.created.max(e.created);
            (e.parent, e.series, e.season) = (
                season.id.clone(),
                Some(s.id.clone()),
                Some(season.id.clone()),
            );
            self.items.push(e);
        }
        for (n, x) in &mut seasons {
            let in_its_folders: Vec<_> = homes
                .get(n)
                .into_iter()
                .flatten()
                .flat_map(|p| list(p).map(|d| d.files).unwrap_or_default())
                .collect();
            art(x, &in_its_folders, None, true);
            season_text(x, homes.get(n).map_or(&[], Vec::as_slice), dirs, *n);
            let tag = if *n == 0 {
                "season-specials-poster".into()
            } else {
                format!("season{n:02}-poster")
            };
            x.primary = x.primary.take().or_else(|| pick(&beside, &[tag]));
        }
        if s.premiere.is_none() {
            s.premiere = seasons
                .values()
                .filter(|x| x.index != Some(0))
                .filter_map(|x| x.premiere)
                .min()
        }
        self.items.extend(seasons.into_values());
        self.items.push(s);
    }
}
/// season.nfo in the folder of season `n`. `homes` are the folders in which its episodes lie, which
/// may be below the season's own folder, and `dirs` the folders of the series.
fn season_text(season: &mut Item, homes: &[PathBuf], dirs: &[PathBuf], n: i64) {
    let files: Vec<_> = homes
        .iter()
        .map(|p| {
            p.ancestors()
                .take_while(|a| !dirs.iter().any(|d| d == a))
                .filter(|a| {
                    let series = dirs.iter().find(|d| a.starts_with(d));
                    let series = series.map(|d| file(d)).unwrap_or_default();
                    seasons::number(&file(a), &series) == Some(n)
                })
                .last()
                .unwrap_or(p)
        })
        .flat_map(|p| list(p).map(|d| d.files).unwrap_or_default())
        .collect();
    let of_episodes = season.premiere;
    season.premiere = None;
    nfo(season, &files, &["season"]);
    // As in Jellyfin, the date of the first episode counts more than the one in the file
    if let Some(d) = of_episodes {
        season.premiere = Some(d);
        if season.year.is_some() {
            season.year = iso(d)[..4].parse().ok()
        }
    }
}
/// "Show S01E02 The Long Night" -> "The Long Night"
fn episode_title(s: &str) -> Option<String> {
    let l = s.to_lowercase();
    let at = l
        .char_indices()
        .filter(|x| x.1 == 'e' || x.1 == 'x')
        .find(|(i, _)| {
            *i > 0
                && l.as_bytes()[i - 1].is_ascii_digit()
                && l.as_bytes().get(i + 1).is_some_and(u8::is_ascii_digit)
        })?
        .0;
    let rest = s.get(at + 1..)?;
    let rest = rest
        .trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '-' | 'e' | 'E'))
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '.' | '_'));
    let t = title_year(rest).0;
    (t.len() > 1
        && !["720p", "1080p", "2160p", "hdtv", "webrip"]
            .iter()
            .any(|w| t.to_lowercase().starts_with(w)))
    .then_some(t)
}

/// Whether a folder holds pieces of a film, or another list of them
fn pieces(d: &Path) -> bool {
    fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| matches!(ext(&e.path()).as_str(), "ts" | "m4s") || pack::is_list(&e.path()))
}
/// Reads all folders. `stop` ends it early. A folder that cannot be read is reported, never treated
/// as emptied, and so is a folder of a library that is empty: see `Scan::there`.
/// `last`: see `Library::later`.
pub fn scan(
    libs: &[LibraryConfig],
    store: &Store,
    last: bool,
    stop: &dyn Fn() -> bool,
) -> Option<Library> {
    let mut s = Scan::new(store, last, stop);
    for l in libs {
        let mut v = Item::new(Kind::View, l.path(), l.name.clone(), "root", "");
        v.id = l.id.clone();
        v.folders = l.paths.clone();
        v.collection = l.kind.clone();
        let id = v.id.clone();
        let from = s.items.len();
        match l.kind.as_str() {
            "movies" => s.film_library(&l.paths, &id),
            "tvshows" => s.series_library(&l.paths, &mut v),
            "homevideos" => s.folder_library(&l.paths, &id, Kind::Video),
            "musicvideos" => s.folder_library(&l.paths, &id, Kind::MusicVideo),
            "mixed" => s.mixed_library(&l.paths, &mut v),
            other => s.unknown_library(&l.name, other),
        }
        v.created = s.items[from..].iter().map(|i| i.created).max().unwrap_or(0);
        s.items.push(v);
        if stop() {
            return None;
        }
    }
    s.done();
    let gone: Vec<_> = if s.problems.is_empty() {
        s.old
            .keys()
            .filter(|k| !s.seen.contains(*k))
            .cloned()
            .collect()
    } else {
        vec![]
    };
    store.save_probes(&s.new, &gone);
    crate::details::fill(&mut s.items, store);
    // Two libraries may overlap: the first of each counts
    let mut ids = HashSet::new();
    let (items, twins) = s
        .items
        .into_iter()
        .map(Arc::new)
        .partition(|i| ids.insert(i.id.clone()));
    Some(Library {
        left: s.left,
        later: s.later,
        ..Library::finish(items, twins, s.problems)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A library as the settings would have it
    fn library_of(name: &str, kind: &str, paths: &[PathBuf]) -> LibraryConfig {
        let mut l = [LibraryConfig {
            id: String::new(),
            name: name.into(),
            kind: kind.into(),
            paths: paths.to_vec(),
        }];
        crate::config::give_ids(&mut l);
        let [l] = l;
        l
    }
    #[test]
    fn names() {
        for (s, t, y) in [
            ("Metropolis (1927)", "Metropolis", Some(1927)),
            ("The.General.1926.1080p.BluRay", "The General", Some(1926)),
            (
                "2001 A Space Odyssey (1968)",
                "2001 A Space Odyssey",
                Some(1968),
            ),
            ("1917 (2019) [4K]", "1917", Some(2019)),
            ("1917", "1917", None),
            ("Blade Runner 2049 (2017)", "Blade Runner 2049", Some(2017)),
            ("Amélie (2001)", "Amélie", Some(2001)),
            (
                "Agent 327 Operation Barbershop (2017)",
                "Agent 327 Operation Barbershop",
                Some(2017),
            ),
            ("[é", "[é", None),
        ] {
            assert_eq!(title_year(s), (t.to_string(), y), "{s}");
        }
    }
    #[test]
    fn episodes() {
        for (s, r) in [
            ("Show S01E02", Some((1, 2, None))),
            ("show.s1e2-e3.720p", Some((1, 2, Some(3)))),
            ("Show 1x04 Name", Some((1, 4, None))),
            ("Show - S02 E10 - Name", Some((2, 10, None))),
            ("Movie 1920x1080", None),
            ("Just a name", None),
            ("Show S01E01E02", Some((1, 1, Some(2)))),
            ("Show S01E05-1080p", Some((1, 5, None))),
        ] {
            assert_eq!(episode_numbers(s), r, "{s}");
        }
        assert_eq!(
            episode_title("Show - S01E02 - The Long Night").as_deref(),
            Some("The Long Night")
        );
        assert_eq!(episode_title("Pioneer One S01E01"), None);
    }
    #[test]
    fn subtitles_of_a_longer_name() {
        let files: Vec<PathBuf> = [
            "F (2006).mp4",
            "F (2006) 2.mp4",
            "F (2006).en.srt",
            "F (2006) 2.en.srt",
            "F (2006) 2.srt",
            "F (2006) 3.en.srt",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        let of = |f: &str| {
            subtitles(Path::new(f), &files)
                .iter()
                .map(|s| file(&s.path))
                .collect::<Vec<_>>()
        };
        assert_eq!(of("F (2006).mp4"), ["F (2006).en.srt", "F (2006) 3.en.srt"]);
        assert_eq!(
            of("F (2006) 2.mp4"),
            ["F (2006) 2.en.srt", "F (2006) 2.srt"]
        );
        // Beside a list every subtitle file is the film's
        let list: Vec<PathBuf> = ["master.m3u8", "master 2.mp4", "master 2.en.srt"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(subtitles(Path::new("master.m3u8"), &list).len(), 1);
    }
    #[test]
    fn avi_and_transport_streams_have_a_number_of_their_own() {
        let m = fs::metadata(".").unwrap();
        for (name, number) in [
            ("a.avi", "5:"),
            ("a.M2TS", "5:"),
            ("a.ts", "5:"),
            ("a.mp4", "6:"),
            ("a.mkv", "6:"),
        ] {
            assert!(stamp(Path::new(name), &m).starts_with(number), "{name}");
        }
    }
    #[test]
    fn endings() {
        for f in ["a.mts", "a.DIVX", "a.asf", "Home.vob"] {
            assert!(is_video(Path::new(f)), "{f}")
        }
        for f in [
            "Disc/VIDEO_TS/VTS_01_1.VOB",
            "Disc/VIDEO_TS/VIDEO_TS.VOB",
            "Disc/video_ts/film.vob",
            "Disc/VTS_01_0.VOB",
            "Disc/VIDEO_TS.VOB",
        ] {
            assert!(!is_video(Path::new(f)), "{f}")
        }
        for (f, c) in [
            ("a.mts", "m2ts"),
            ("a.divx", "avi"),
            ("a.m4v", "mp4"),
            ("a.asf", "asf"),
        ] {
            assert_eq!(probe::probe(Path::new(f)).container, c)
        }
    }
    #[test]
    fn recycle_bins_and_samples_are_not_scanned() {
        let (d, store) = made(&[
            "films/One (2001).mp4",
            "films/$RECYCLE.BIN/Gone (2002).mp4",
            "films/Old/#recycle/Gone too (2003).mp4",
            "films/Old/@eaDir/One (2001).mp4/small.mp4",
            "films/Old/lost+found/Found (2004).mp4",
            "films/metadata/Picture (2005).mp4",
            "films/Sample People (2000).mp4",
            "films/sample.mp4",
            "films/Film.sample.mp4",
            "tv/Samples of Life/Season 1/Samples of Life S01E01.mp4",
            "tv/Samples of Life/Season 1/Samples of Life S01E02.sample.mp4",
            "tv/@Recycle/Season 1/Gone S01E01.mp4",
            "tv/Show/Season 1/Show S01E01.mp4",
            "tv/Show/Season 1/.@__thumb/Show S01E02.mp4",
        ]);
        let libs = [
            library_of("Films", "movies", &[d.join("films")]),
            library_of("Series", "tvshows", &[d.join("tv")]),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["One", "Sample People"]);
        assert_eq!(of_kind(&l, Kind::Series), ["Samples of Life", "Show"]);
        assert_eq!(l.items().filter(|i| i.kind == Kind::Episode).count(), 2);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    /// Writes each file with as many bytes as it says
    fn made_of_sizes(files: &[(&str, usize)]) -> (PathBuf, Store) {
        let (d, store) = made(&[]);
        for (f, size) in files {
            let p = d.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, vec![0; *size]).unwrap()
        }
        (d, store)
    }

    #[test]
    fn a_disc_folder_is_one_film() {
        let (d, store) = made_of_sizes(&[
            ("films/Disc (2019)/BDMV/index.bdmv", 1),
            ("films/Disc (2019)/BDMV/STREAM/00000.m2ts", 10),
            ("films/Disc (2019)/BDMV/STREAM/00800.m2ts", 900),
            ("films/Disc (2019)/BDMV/STREAM/00801.m2ts", 90),
            ("films/Disc (2019)/BDMV/BACKUP/STREAM/99999.m2ts", 999),
            ("films/Disc (2019)/CERTIFICATE/id.mp4", 1),
            ("films/Disc (2019)/bonus.mp4", 1),
            ("films/Disc (2019)/Disc (2019).en.srt", 1),
            ("films/Disc (2019)/poster.jpg", 1),
            ("films/lower/bdmv/stream/00000.m2ts", 5),
            ("films/lower/bdmv/stream/00001.m2ts", 5),
            ("films/Empty (2000)/BDMV/index.bdmv", 1),
            ("films/Empty (2000)/Empty (2000).mp4", 1),
        ]);
        let nfo = "<movie><title>Told</title></movie>";
        fs::write(d.join("films/lower/movie.nfo"), nfo).unwrap();
        let libs = [library_of("Films", "movies", &[d.join("films")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["Disc", "Empty", "Told"]);
        let film = |name: &str| l.items().find(|i| i.name == name).unwrap();
        let disc = film("Disc");
        assert_eq!(
            disc.path,
            d.join("films/Disc (2019)/BDMV/STREAM/00800.m2ts")
        );
        assert_eq!((disc.year, disc.size), (Some(2019), 900));
        assert!(disc.primary.is_some() && disc.subs.len() == 1);
        // The id is the folder's, so it stays when another stream is the largest
        let folder = below(&d, "films/Disc (2019)");
        assert_eq!(
            disc.id,
            Item::new(Kind::Movie, &folder, "".into(), "", "").id
        );
        // Of two streams of one size, the first
        assert!(film("Told").path.ends_with("00000.m2ts"));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_camcorders_card_keeps_every_recording() {
        let films = [
            "films/Trip/AVCHD/BDMV/STREAM/00000.MTS",
            "films/Trip/AVCHD/BDMV/STREAM/00001.MTS",
            "films/Card/PRIVATE/AVCHD/BDMV/STREAM/00002.m2ts",
            "films/Card/PRIVATE/AVCHD/BDMV/STREAM/00003.m2ts",
            "films/Copied/BDMV/STREAM/00004.mts",
            "films/Copied/BDMV/STREAM/00005.mts",
        ];
        let others = [
            "films/Trip/AVCHD/BDMV/BACKUP/STREAM/00009.MTS",
            "films/Trip/AVCHD/BDMV/CLIPINF/00008.mts",
        ];
        let episodes = [
            "tv/Home/AVCHD/BDMV/STREAM/00006.MTS",
            "tv/Home/AVCHD/BDMV/STREAM/00007.MTS",
        ];
        let all: Vec<_> = films
            .iter()
            .chain(&others)
            .chain(&episodes)
            .copied()
            .collect();
        let (d, store) = made(&all);
        let libs = [
            library_of("Films", "movies", &[d.join("films")]),
            library_of("Series", "tvshows", &[d.join("tv")]),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let ids = |kind: Kind| -> HashSet<String> {
            let of_it = l.items().filter(|i| i.kind == kind);
            of_it.map(|i| i.id.clone()).collect()
        };
        // Each id is made of the recording's own path, as before discs were known, so what a
        // person marked stays theirs
        let as_before = |kind: Kind, files: &[&str]| -> HashSet<String> {
            let one = |f: &&str| Item::new(kind, &below(&d, f), "".into(), "", "").id;
            files.iter().map(one).collect()
        };
        assert_eq!(ids(Kind::Movie), as_before(Kind::Movie, &films));
        assert_eq!(ids(Kind::Episode), as_before(Kind::Episode, &episodes));
        assert_eq!(of_kind(&l, Kind::Movie)[0], "00000");
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn each_disc_of_a_film_is_a_film_of_its_own() {
        let (d, store) = made(&[
            "films/Long (2001)/Disc 2/BDMV/STREAM/00000.m2ts",
            "films/Long (2001)/Disc 1/BDMV/STREAM/00000.m2ts",
            "films/Long (2001)/poster.jpg",
            "films/Both (2002) Disc 2/BDMV/STREAM/00000.m2ts",
            "films/Both (2002) Disc 1/BDMV/STREAM/00000.m2ts",
            "films/Both (2002) Disc 1/poster.jpg",
            "films/Told/CD1/BDMV/STREAM/00000.m2ts",
            "films/Told/CD2/BDMV/STREAM/00000.m2ts",
            "films/CD3/BDMV/STREAM/00000.m2ts",
        ]);
        let nfo = "<movie><title>As Told</title><year>1999</year></movie>";
        fs::write(d.join("films/Told/movie.nfo"), nfo).unwrap();
        let libs = [library_of("Films", "movies", &[d.join("films")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let mut films: Vec<_> = l.items().filter(|i| i.kind == Kind::Movie).collect();
        films.sort_by(|a, b| a.sort.cmp(&b.sort));
        let told: Vec<_> = films
            .iter()
            .map(|i| (i.name.as_str(), i.title(), i.year))
            .collect();
        assert_eq!(
            told,
            [
                ("As Told - Disc 1", "As Told", Some(1999)),
                ("As Told - Disc 2", "As Told", Some(1999)),
                ("Both - Disc 1", "Both", Some(2002)),
                ("Both - Disc 2", "Both", Some(2002)),
                // At the top of the library there is no film's folder to ask
                ("CD3", "CD3", None),
                ("Long - Disc 1", "Long", Some(2001)),
                ("Long - Disc 2", "Long", Some(2001)),
            ]
        );
        // The film's poster serves both discs; each disc has its own id and its own stream
        let long = below(&d, "films/Long (2001)");
        for (film, disc) in films[5..].iter().zip(["Disc 1", "Disc 2"]) {
            let folder = long.join(disc);
            assert_eq!(
                film.id,
                Item::new(Kind::Movie, &folder, "".into(), "", "").id
            );
            assert!(film.path.starts_with(&folder) && film.primary.is_some());
        }
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_disc_at_the_top_of_a_library_hides_nothing() {
        let (d, store) = made(&["films/BDMV/STREAM/00000.m2ts", "films/One (2001).mp4"]);
        let libs = [library_of("Films", "movies", &[d.join("films")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["One", "films"]);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_disc_in_a_series_is_an_episode_if_it_says_which() {
        let (d, store) = made(&[
            "tv/Show/Season 1/Show S01E03/BDMV/STREAM/00000.m2ts",
            "tv/Show/S01E04/BDMV/STREAM/00000.m2ts",
            "tv/24/24 S01E01/BDMV/STREAM/00000.m2ts",
            "tv/Show/Season 1/Show S01E03/Show S01E03.en.srt",
            "tv/Show/Season 1/Disc 2/BDMV/STREAM/00000.m2ts",
            "tv/Show/Making of/BDMV/STREAM/00000.m2ts",
            "tv/Show/Season 2/BDMV/STREAM/00000.m2ts",
            "tv/Whole/BDMV/STREAM/00000.m2ts",
        ]);
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Series), ["24", "Show", "Whole"]);
        // A disc that does not say which episode it is keeps its recordings listed
        let mut found: Vec<_> = l
            .items()
            .filter(|i| i.kind == Kind::Episode)
            .map(|e| {
                let under = e.path.strip_prefix(d.join("tv")).unwrap();
                let parts: Vec<_> = under.iter().map(|p| p.to_string_lossy()).collect();
                (parts.join("/"), e.subs.len())
            })
            .collect();
        found.sort();
        let disc = |folder: &str, subs| (format!("{folder}/BDMV/STREAM/00000.m2ts"), subs);
        assert_eq!(
            found,
            [
                disc("24/24 S01E01", 0),
                disc("Show/Making of", 0),
                disc("Show/S01E04", 0),
                disc("Show/Season 1/Disc 2", 0),
                disc("Show/Season 1/Show S01E03", 1),
                disc("Show/Season 2", 0),
                disc("Whole", 0),
            ]
        );
        // The pieces of a disc keep the season of the folder and take no number from their names
        let piece = |i: &&Item| i.path.starts_with(d.join("tv/Show/Season 2"));
        let second = l
            .items()
            .filter(|i| i.kind == Kind::Episode)
            .find(piece)
            .unwrap();
        assert_eq!((second.parent_index, second.index), (Some(2), None));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_disc_of_a_seasons_box_keeps_all_its_episodes() {
        let (d, store) = made(&[
            "tv/Show/Season 1/Disc 2/BDMV/STREAM/00000.m2ts",
            "tv/Show/Season 1/Disc 2/BDMV/STREAM/00001.m2ts",
            "tv/Show/Season 1/Show S01 Disc 3/BDMV/STREAM/00000.m2ts",
            "tv/Show/Season 1/Show S01 Disc 3/BDMV/STREAM/00001.m2ts",
        ]);
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let found: Vec<_> = l
            .items()
            .filter(|i| i.kind == Kind::Episode)
            .map(|e| (e.parent_index, e.index))
            .collect();
        // "Disc 2" is not episode 2: all four are listed, in season 1, without a number
        assert_eq!(found, [(Some(1), None); 4]);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    /// Season, episode, last episode. None: the file is listed without a number.
    type Told = Option<(i64, i64, Option<i64>)>;

    /// The episodes a scan finds for these files of a series library, with their numbers
    fn numbered(files: &[&str]) -> HashMap<String, Item> {
        let paths: Vec<_> = files.iter().map(|f| format!("tv/{f}")).collect();
        let (d, store) = made(&paths.iter().map(String::as_str).collect::<Vec<_>>());
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let found = l
            .items()
            .filter(|i| i.kind == Kind::Episode)
            .map(|e| {
                let under = e.path.strip_prefix(d.join("tv")).unwrap();
                let parts: Vec<_> = under.iter().map(|p| p.to_string_lossy()).collect();
                (parts.join("/"), e.clone())
            })
            .collect();
        drop(store);
        fs::remove_dir_all(d).unwrap();
        found
    }

    /// The names are mostly those of Jellyfin's own naming tests, with what they expect there
    #[test]
    fn episode_numbers_in_other_forms() {
        let s = |season, episode| Some((season, episode, None));
        let to = |season, episode, end| Some((season, episode, Some(end)));
        let table: &[(&str, Told)] = &[
            // A number alone, or before a title
            ("A/01.mkv", s(1, 1)),
            ("A/02 - Ep Name.avi", s(1, 2)),
            ("A/02-Ep Name.avi", s(1, 2)),
            ("A/02.EpName.avi", s(1, 2)),
            ("A/Season 2/02.avi", s(2, 2)),
            ("A/Season 2/2. Infestation.avi", s(2, 2)),
            ("A/Season 2/16 Some Title.avi", s(2, 16)),
            ("A/Season 2/16 - 12 Some Title.avi", s(2, 16)),
            ("A/Season 2/7 - 12 Angry Men.avi", s(2, 7)),
            ("A/Season 1/02 - blah 14 blah.avi", s(1, 2)),
            ("A/S02/03 - Title.mkv", s(2, 3)),
            ("A/Specials/01 - Title.mkv", s(0, 1)),
            // Words
            ("B/Season 2/Episode 16.avi", s(2, 16)),
            ("B/Season 2/Episode - 16.avi", s(2, 16)),
            ("B/Season 2/Episode 16 - Some Title.avi", s(2, 16)),
            ("B/Season 2/Episode 21 - 94 Meetings.mp4", s(2, 21)),
            ("B/Ep 3.mkv", s(1, 3)),
            ("B/Foo_ep_02.avi", s(1, 2)),
            ("B/Show.E07.V2.web-dl.1080p.h264.mkv", s(1, 7)),
            ("B/E01.mkv", s(1, 1)),
            ("B/Mini Series Part 2.mkv", s(1, 2)),
            (
                "B/Season 3/The Series Season 3 Episode 9 - The title.avi",
                s(3, 9),
            ),
            ("B/Season 3/The Series S3 E9 - The title.avi", s(3, 9)),
            ("B/Season 3/S003 E009.avi", s(3, 9)),
            // Name and number
            ("C/The Simpsons 12.avi", s(1, 12)),
            ("C/The Simpsons 889.avi", s(1, 889)),
            ("C/Season 1/seriesname 05.mkv", s(1, 5)),
            ("C/The Simpsons - 02 Ep Name.avi", s(1, 2)),
            ("C/GJ Club - 07.mkv", s(1, 7)),
            ("C/Case Closed - 317.mkv", s(1, 317)),
            ("C/Season 2/Hunter X Hunter - 101.mkv", s(2, 101)),
            ("C/Season 1/Show Name - 1234 [720p].mkv", s(1, 1234)),
            (
                "C/Season 2/[HorribleSubs] Hunter X Hunter - 136 [720p].mkv",
                s(2, 136),
            ),
            ("C/[HorribleSubs] Log Horizon 2 - 03 [720p].mkv", s(1, 3)),
            ("C/[BBT-RMX] Ranma ½ - 154 [50AC421A].mkv", s(1, 154)),
            (
                "C/[Baz-Bar] Foo - 05 [1080p][Multiple Subtitle].mkv",
                s(1, 5),
            ),
            ("C/[Group] Sousou no Frieren [04][BDRIP].mp4", s(1, 4)),
            (
                "C/[CASO&Sumisora][Oda_Nobuna][04][BDRIP][1920x1080][x264_AAC].mp4",
                s(1, 4),
            ),
            ("C/Season 21/One Piece 1001.mkv", s(21, 1001)),
            ("C/anything_102.mp4", s(1, 2)),
            ("C/the.show.0807.mkv", s(8, 7)),
            // S and E, or x, written in ways that the first rule does not know
            ("D/anything_s01.e02.mp4", s(1, 2)),
            ("D/S01 E02.mp4", s(1, 2)),
            ("D/S01xE02 blah.avi", s(1, 2)),
            ("D/seriesname S01x02 blah.avi", s(1, 2)),
            ("D/Season 2009/S2009x02 blah.avi", s(2009, 2)),
            ("D/Series/4-12 - The Woman.mp4", to(4, 12, 12)),
            // Several episodes in one file
            ("E/S01E01-E02.mkv", to(1, 1, 2)),
            ("E/S01E01E02.mkv", to(1, 1, 2)),
            ("E/1x01-02.mkv", to(1, 1, 2)),
            ("E/MOONLIGHTING_s01e01-e04.mkv", to(1, 1, 4)),
            ("E/Season 1/02-03 - blah.avi", to(2, 3, 3)),
            ("E/Season 2/Episode 16-17.mkv", to(2, 16, 17)),
            ("E/series-s09e14-1080p.mkv", s(9, 14)),
            ("E/series-s09e14-720i.mkv", s(9, 14)),
            (
                "E/S01E01 The 6-10 to Lubbock [WEBRip-1080p][AV1 Opus].mkv",
                s(1, 1),
            ),
            ("E/S05E23 11-59 [HDTV-1080p][x265 AC3].mkv", s(5, 23)),
            ("E/S01E01 1-23-45 [Bluray-1080p].mkv", s(1, 1)),
            // Where Jellyfin reads to the last one, we stop earlier, as before these forms
            ("E/Season 1/Elementary - S01E23-E24-E26.mp4", to(1, 23, 24)),
            ("E/Season 2/02x03-04-15 - Ep Name.mp4", to(2, 3, 4)),
            ("E/Season 2/02x03 - 02x04 - 02x15 - Ep Name.mp4", s(2, 3)),
            // Not a number
            ("F/Just a name.mkv", None),
            ("F/The Movie (2015).mkv", None),
            ("F/Film [2160p].mkv", None),
            ("F/Film 1920x1080.mkv", None),
            ("F/Concert 5.1 DTS x264.mkv", None),
            ("F/Behind h265.mkv", None),
            ("F/Trailer 720p x264.mkv", None),
            ("F/Se7en.mkv", None),
            ("F/Making of.mkv", None),
            ("F/Pilot 2019 13 45.mkv", None),
            // Where Jellyfin reads a number that nobody meant, we do too
            ("G/Blade Runner 2049.mkv", s(1, 2049)),
            ("G/Film 2012.mkv", s(1, 2012)),
            ("G/Show 1080p.mkv", s(1, 1080)),
            ("G/Film.2012.mkv", s(20, 12)),
            ("G/Phase1.mkv", s(1, 1)),
            ("G/Concert 5.1 DTS.mkv", s(1, 5)),
            ("G (2010-2015)/Pilot.mkv", s(2010, 2015)),
            // Sizes of pictures make no title
            ("C/[Group] Show - 05 [1920x1080 HEVC].mkv", s(1, 5)),
            // The folder of a download says it
            ("H/Season 1/Show.S01E02.720p/abc.mkv", s(1, 2)),
            ("H/Season 1/Disc 1/abc.mkv", None),
        ];
        let files: Vec<_> = table.iter().map(|x| x.0).collect();
        let found = numbered(&files);
        let wrong: Vec<_> = table
            .iter()
            .filter_map(|&(f, want)| {
                let e = &found[f];
                let got: Told = e.index.map(|i| (e.parent_index.unwrap(), i, e.index_end));
                (got != want).then_some((f, got, want))
            })
            .collect();
        assert!(table.len() >= 60 && wrong.is_empty(), "{wrong:#?}");
        let sized = "C/[Group] Show - 05 [1920x1080 HEVC].mkv";
        assert_eq!(found[sized].name, "[Group] Show - 05 [1920x1080 HEVC]");
    }

    #[test]
    fn daily_shows_are_in_the_order_of_their_days() {
        let days = [
            ("A/anything_1996.11.14.mp4", "1996-11-14"),
            ("B/anything_1996-11-14.mp4", "1996-11-14"),
            (
                "C/james.corden.2017.04.20.anne.hathaway.720p.hdtv.x264-crooks.mkv",
                "2017-04-20",
            ),
            ("D/ABC News 2018_03_24_19_00_00.mkv", "2018-03-24"),
            ("E/Jeopardy 2023 07 14 HDTV x264 AC3.mkv", "2023-07-14"),
            ("F/Season 2/Show 17.03.2024.mkv", "2024-03-17"),
        ];
        let found = numbered(&days.map(|d| d.0));
        for (file, day) in days {
            let e = &found[file];
            assert_eq!(
                (e.index, e.premiere, e.year),
                (None, parse_date(day), day[..4].parse().ok()),
                "{file}"
            );
        }
        assert_eq!(found[days[5].0].parent_index, Some(2));
        // By the day, not by the name. An .nfo file knows better than the name.
        let (d, store) = made(&[
            "tv/Show/a 2024-03-18.mkv",
            "tv/Show/b 2024-03-17.mkv",
            "tv/Show/c 2024-02-30.mkv",
            "tv/Show/d 2024-03-19.mkv",
            "tv/Show/d 2024-03-19.nfo",
        ]);
        let told = "<episodedetails><aired>2024-03-16</aired></episodedetails>";
        fs::write(d.join("tv/Show/d 2024-03-19.nfo"), told).unwrap();
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let show = l.items().find(|i| i.kind == Kind::Series).unwrap();
        let mut episodes = l.episodes(&show.id);
        let names = |v: &[&Item]| {
            v.iter()
                .map(|e| e.name[..1].to_string())
                .collect::<String>()
        };
        // A day that is none gives nothing
        assert_eq!(names(&episodes), "dbac");
        episodes.sort_by(|a, b| a.sort.cmp(&b.sort));
        assert_eq!(names(&episodes), "dbac");
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_folder_says_the_season_of_a_file_that_does_not() {
        let files = [
            "Show/Show Season 1/01 - x.mkv",
            "Show/Show Season 2/01 - x.mkv",
            "Show/Show S03/01.mkv",
            "Show/Season 4 (2011)/01.mkv",
            "Show/S05 Extras-free/01.mkv",
            "Show/Temporada 6/01.mkv",
            "Show/7. Staffel/01.mkv",
            "Show/Show.S08.1080p.WEB/Show.S09E01.mkv",
            "Show/Season 10/Disc 2/01.mkv",
            "Show/Show Specials/01.mkv",
            "Dated (2010)/Dated Season 1/01 - x.mkv",
            "Dated (2010)/Dated Season 2/01 - x.mkv",
        ];
        let found = numbered(&files);
        let told = files.map(|f| {
            let e = &found[f];
            (e.parent_index.unwrap(), e.index.unwrap())
        });
        let seasons = [1, 2, 3, 4, 5, 6, 7, 9, 10, 0, 1, 2];
        assert_eq!(told, seasons.map(|s| (s, 1)));
    }

    #[test]
    fn of_folders_in_folders_the_nearest_says_the_season() {
        let (d, store) = made(&[
            "tv/Show/S01-S05 Pack/Season 2/Show S02E01.mkv",
            "tv/Show/S01-S05 Pack/Season 2/poster.jpg",
            "tv/Show/1080p/Season 3/01.mkv",
            "tv/Show/Season 4/Show - 05/Show - 05.mkv",
            "tv/Show/Season 4/Show - 05/poster.jpg",
            "tv/Show/Season 4/Show Extras/06.mkv",
        ]);
        let told = "<season><plot>The second.</plot></season>";
        fs::write(d.join("tv/Show/S01-S05 Pack/Season 2/season.nfo"), told).unwrap();
        let told = "<season><plot>The fourth.</plot></season>";
        fs::write(d.join("tv/Show/Season 4/season.nfo"), told).unwrap();
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let mut seasons: Vec<_> = l.items().filter(|i| i.kind == Kind::Season).collect();
        seasons.sort_by_key(|s| s.index);
        let found: Vec<_> = seasons
            .iter()
            .map(|s| (s.index, s.primary.is_some(), s.overview.as_deref()))
            .collect();
        assert_eq!(
            found,
            [
                (Some(2), true, Some("The second.")),
                (Some(3), false, None),
                (Some(4), true, Some("The fourth.")),
            ]
        );
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_new_number_leaves_the_id_and_the_name() {
        let (d, store) = made(&["tv/Show/Season 1/01 - Pilot.mkv", "tv/Show/Season 1/02.mkv"]);
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let path = below(&d, "tv/Show/Season 1/01 - Pilot.mkv");
        let e = l.items().find(|i| i.path == path).unwrap();
        // The id is made of the kind and the path alone, as before it had a number, so the watched
        // mark and the place where one stopped are still its own
        let before = md5_hex(&format!("Episode:{}", path.display()));
        assert_eq!(
            (&e.id, e.index, e.name.as_str()),
            (&before, Some(1), "01 - Pilot")
        );
        assert_eq!(of_kind(&l, Kind::Episode), ["01 - Pilot", "02"]);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn odd_names_do_not_end_a_scan() {
        let long = format!("tv/Show/{}.mkv", "9".repeat(30));
        let longer = format!("tv/Show/S{}E{}.mkv", "9".repeat(30), "1".repeat(30));
        let files = [
            long.as_str(),
            &longer,
            "tv/Show/½.mkv",
            "tv/Show/é½ 1.mkv",
            "tv/Show/ドラマ 第1話 [01].mkv",
            "tv/Show/[[[[[[[[[[ - ]]]]]]]]]].mkv",
            "tv/Show/1-.mkv",
            "tv/Show/s.mkv",
            "tv/Show/season/1.mkv",
        ];
        let (d, store) = made(&files);
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(
            l.items().filter(|i| i.kind == Kind::Episode).count(),
            files.len()
        );
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn some_folders_only() {
        let d = std::env::temp_dir().join(format!("library-{}", random_hex(4)));
        let store = Store::open(&d.join("data")).unwrap();
        for f in [
            "all/One (2001).mp4",
            "all/kids/Two (2002).mp4",
            "tv/Show/Season 1/Show S01E01.mp4",
        ] {
            let p = d.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap()
        }
        let lib = |name: &str, kind: &str, path: &str| {
            library_of(name, kind, &[crate::platform::plain(d.join(path))])
        };
        let libs = [
            lib("All", "movies", "all"),
            lib("Kids", "movies", "all/kids"),
            lib("Series", "tvshows", "tv"),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let [all, kids, tv] = [0, 1, 2].map(|n| libs[n].id.clone());
        let names = |l: &Library| {
            let mut v: Vec<_> = l.items().map(|i| i.name.clone()).collect();
            v.sort();
            v.join(",")
        };
        assert_eq!(names(&l), "All,Episode 1,Kids,One,Season 1,Series,Show,Two");
        // A film in two folders is there with either of them, and lies in the one that may be seen
        let k = l.only(std::slice::from_ref(&kids));
        assert_eq!(names(&k), "Kids,Two");
        let two = l.items().find(|i| i.name == "Two").unwrap();
        assert_eq!(
            (
                two.view.clone(),
                k.get(&two.id).unwrap().parent.clone(),
                k.children(&kids).count(),
                l.homes(&two.id)
            ),
            (all.clone(), kids.clone(), 1, vec![all.clone(), kids])
        );
        assert_eq!(
            (
                names(&l.only(&[all])).as_str(),
                names(&l.only(&[tv])).as_str(),
                l.only(&[]).items().count(),
                l.only(&["new".into()]).items().count()
            ),
            ("All,One,Two", "Episode 1,Season 1,Series,Show", 0, 0)
        );
        // A new name keeps the id, another place does not
        assert_eq!(lib("Other", "movies", "all").id, libs[0].id);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }
    /// An empty store and these files under a new folder
    /// `d` and then `f`, part by part. An id is made of the path as it is written, and on Windows
    /// a path joined in one piece would keep the test's "/" where a scan finds a backslash.
    fn below(d: &Path, f: &str) -> PathBuf {
        f.split('/').fold(d.to_path_buf(), |p, part| p.join(part))
    }
    fn made(files: &[&str]) -> (PathBuf, Store) {
        let d = std::env::temp_dir().join(format!("folders-{}", random_hex(8)));
        for f in files {
            let p = d.join(f);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap()
        }
        let store = Store::open(&d.join("data")).unwrap();
        (crate::platform::plain(d), store)
    }
    fn of_kind(l: &Library, kind: Kind) -> Vec<String> {
        let mut v: Vec<_> = l.items().filter(|i| i.kind == kind).collect();
        v.sort_by(|a, b| (&a.name, &a.sort).cmp(&(&b.name, &b.sort)));
        v.iter().map(|i| i.name.clone()).collect()
    }

    /// "Name < name of what holds it", of everything but the libraries themselves
    fn tree(l: &Library) -> Vec<String> {
        let mut v: Vec<_> = l
            .items()
            .filter(|i| i.kind != Kind::View)
            .map(|i| {
                let holds = &l.get(&i.parent).unwrap().name;
                format!("{} {} < {holds}", i.kind.name(), i.name)
            })
            .collect();
        v.sort();
        v
    }
    fn named<'a>(l: &'a Library, name: &str) -> &'a Item {
        l.items().find(|i| i.name == name).unwrap()
    }

    #[test]
    fn home_videos_are_shown_in_their_folders_under_their_files_names() {
        let (d, store) = made(&[
            "h/2019/Summer/clip 001.mp4",
            "h/2019/Summer/clip 001.en.srt",
            "h/2019/Summer/photo.png",
            "h/2019/Birthday_part1.mp4",
            "h/2019/Birthday_part2.mp4",
            "h/The.General.1926.1080p.mp4",
            "h/One/only.mp4",
            "h/Empty/only text.txt",
            "h/notes.txt",
            "h/.hidden.mp4",
            "h/.hidden/a.mp4",
            "h/Ignored/.ignore",
            "h/Ignored/a.mp4",
            "h/One/Extra/cut.mp4",
            "h/beach-trailer.mp4",
            "h/1/2/3/4/5/6/deep.mp4",
            "h/1/2/3/4/5/6/7/too deep.mp4",
            "second/Show/Season 1/Show S01E01.mp4",
        ]);
        let libs = [library_of(
            "Home",
            "homevideos",
            &[d.join("h"), d.join("second")],
        )];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert!(l.problems.is_empty());
        assert_eq!(
            tree(&l),
            [
                "Folder 1 < Home",
                "Folder 2 < 1",
                "Folder 2019 < Home",
                "Folder 3 < 2",
                "Folder 4 < 3",
                "Folder 5 < 4",
                "Folder 6 < 5",
                "Folder Empty < Home",
                "Folder One < Home",
                "Folder Season 1 < Show",
                "Folder Show < Home",
                "Folder Summer < 2019",
                "Video Birthday_part1 < 2019",
                "Video Birthday_part2 < 2019",
                "Video Show S01E01 < Season 1",
                "Video The.General.1926.1080p < Home",
                "Video clip 001 < Summer",
                "Video deep < 6",
                "Video only < One",
            ]
        );
        let clip = named(&l, "clip 001");
        assert_eq!((clip.year, clip.subs.len()), (None, 1));
        assert_eq!(named(&l, "The.General.1926.1080p").year, None);
        assert!(l
            .items()
            .all(|i| i.view == libs[0].id || i.kind == Kind::View));
        // The same ids at the next start, so that what was watched stays
        let ids = |l: &Library| -> HashSet<String> { l.items().map(|i| i.id.clone()).collect() };
        let again = Store::open(&d.join("data")).unwrap();
        assert_eq!(
            ids(&scan(&libs, &again, false, &|| false).unwrap()),
            ids(&l)
        );
        // A folder that is gone takes what was in it along
        fs::remove_dir_all(d.join("h/2019")).unwrap();
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert!(!tree(&l)
            .iter()
            .any(|x| x.contains("Summer") || x.contains("clip")));
        assert!(tree(&l).contains(&"Video only < One".into()));
        drop((store, again));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn home_videos_take_pictures_and_nfo_beside_them() {
        let (d, store) = made(&[
            "h/Named/a.mp4",
            "h/Named/a-poster.jpg",
            "h/Named/b.mp4",
            "h/Named/b.jpg",
            "h/Named/folder.jpg",
            "h/Single/only.mp4",
            "h/Single/poster.jpg",
            "h/Trip/Trip.jpg",
            "h/Trip/c.mp4",
            "h/Trip/d.mp4",
            "h/top.mp4",
            "h/poster.jpg",
        ]);
        fs::write(
            d.join("h/Named/a.nfo"),
            "<movie><title>A named clip</title><premiered>2018-05-20</premiered>\
             <plot>By hand.</plot></movie>",
        )
        .unwrap();
        fs::write(
            d.join("h/Single/movie.nfo"),
            "<movie><title>Not this one</title></movie>",
        )
        .unwrap();
        let libs = [library_of("Home", "homevideos", &[d.join("h")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let poster = |name: &str| named(&l, name).primary.as_ref().map(|p| file(&p.path));
        let a = named(&l, "A named clip");
        assert_eq!(
            (a.year, a.overview.as_deref()),
            (Some(2018), Some("By hand."))
        );
        assert_eq!(poster("A named clip").as_deref(), Some("a-poster.jpg"));
        assert_eq!(poster("b").as_deref(), Some("b.jpg"));
        assert_eq!(poster("Named").as_deref(), Some("folder.jpg"));
        assert_eq!(poster("only").as_deref(), Some("poster.jpg"));
        assert_eq!(poster("Single").as_deref(), Some("poster.jpg"));
        assert_eq!(poster("Trip").as_deref(), Some("Trip.jpg"));
        // Where several videos share a folder, or lie at the top, only their own names count
        assert_eq!((poster("c"), poster("top")), (None, None));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn home_videos_of_discs_and_cameras() {
        let (d, store) = made_of_sizes(&[
            ("h/Wedding/BDMV/STREAM/00000.m2ts", 5),
            ("h/Card/PRIVATE/AVCHD/BDMV/STREAM/00000.mts", 1),
            ("h/Card/PRIVATE/AVCHD/BDMV/STREAM/00001.mts", 1),
        ]);
        let libs = [library_of("Home", "homevideos", &[d.join("h")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(
            tree(&l),
            [
                "Folder AVCHD < PRIVATE",
                "Folder Card < Home",
                "Folder PRIVATE < Card",
                "Video 00000 < AVCHD",
                "Video 00001 < AVCHD",
                "Video Wedding < Home",
            ]
        );
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_folder_of_the_library_inside_another_is_read_once() {
        let (d, store) = made(&["h/a.mp4", "h/sub/b.mp4"]);
        let libs = [library_of(
            "Home",
            "homevideos",
            &[d.join("h"), d.join("h/sub")],
        )];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(tree(&l), ["Video a < Home", "Video b < Home"]);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn who_may_see_one_of_two_libraries_gets_its_folders_only() {
        let (d, store) = made(&["h/a.mp4", "h/sub/Trip/b.mp4"]);
        let libs = [
            library_of("All", "homevideos", &[d.join("h")]),
            library_of("Part", "homevideos", &[d.join("h/sub")]),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let of = |n: usize| l.only(&[libs[n].id.clone()]);
        assert_eq!(tree(&of(1)), ["Folder Trip < Part", "Video b < Trip"]);
        assert_eq!(
            tree(&of(0)),
            [
                "Folder Trip < sub",
                "Folder sub < All",
                "Video a < All",
                "Video b < Trip",
            ]
        );
        for n in [0, 1] {
            let seen = of(n);
            let mut below = seen.items().filter(|i| i.kind != Kind::View);
            assert!(below.all(|i| i.view == libs[n].id && seen.within(i, &libs[n].id)));
        }
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_drive_of_home_videos_that_is_out_clears_nothing() {
        let (d, store) = made(&["disk/a.mp4", "card/Trip/b.mp4"]);
        let card = d.join("card");
        let libs = [library_of(
            "Home",
            "homevideos",
            &[d.join("disk"), card.clone()],
        )];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let known = |store: &Store| store.probes().keys().any(|p| p.contains("b.mp4"));
        let id = named(&l, "b").id.clone();
        fs::remove_dir_all(card.join("Trip")).unwrap();
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert!(l.problems.len() == 1 && known(&store) && l.get(&id).is_none());
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_library_of_an_unknown_kind_stays_empty() {
        let (d, store) = made(&["a/One (2001).mp4", "b/Two (2002).mp4"]);
        let libs = [
            library_of("Films", "movies", &[d.join("a")]),
            library_of("Odd", "books", &[d.join("b")]),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["One"]);
        assert_eq!((l.views().count(), l.children(&libs[1].id).count()), (2, 0));
        assert!(l.problems.len() == 1 && l.problems[0].contains("Odd: ") && l.told().len() == 1);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn home_videos_take_their_date_from_the_file() {
        use crate::testfilms::mp4_saying;
        const MADE: Option<u64> = Some(1_563_100_200);
        let (d, store) = made(&[]);
        let tagged = mp4_saying(MADE, &[(b"\xa9day", "2015-03-02")]);
        let plain = mp4_saying(MADE, &[]);
        for (name, film, nfo) in [
            ("h/made.mp4", &plain, ""),
            ("h/tagged.mp4", &tagged, ""),
            (
                "h/written.mp4",
                &tagged,
                "<premiered>2001-02-03</premiered>",
            ),
            ("h/year of the tag.mp4", &tagged, "<year>2012</year>"),
            ("h/another year.mp4", &plain, "<year>2012</year>"),
            ("h/the same year.mp4", &plain, "<year>2019</year>"),
            ("films/Film (2001)/Film (2001).mp4", &tagged, ""),
            ("films/No Year.mp4", &tagged, ""),
            ("tv/Show/Season 1/Show S01E01.mp4", &tagged, ""),
        ] {
            let p = d.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, film).unwrap();
            if !nfo.is_empty() {
                fs::write(p.with_extension("nfo"), format!("<movie>{nfo}</movie>")).unwrap();
            }
        }
        let libs = [
            library_of("Home", "homevideos", &[d.join("h")]),
            library_of("Films", "movies", &[d.join("films")]),
            library_of("Series", "tvshows", &[d.join("tv")]),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let dated = |name: &str| {
            let i = named(&l, name);
            let day = i.premiere.map(|p| iso(p)[..10].to_string());
            (i.year, day.unwrap_or_default())
        };
        let is = |year, day: &str| (year, day.to_string());
        assert_eq!(dated("made"), is(Some(2019), "2019-07-14"));
        assert_eq!(dated("tagged"), is(Some(2015), "2015-03-02"));
        assert_eq!(dated("written"), is(Some(2001), "2001-02-03"));
        assert_eq!(dated("year of the tag"), is(Some(2012), "2015-03-02"));
        assert_eq!(dated("another year"), is(Some(2012), ""));
        assert_eq!(dated("the same year"), is(Some(2019), "2019-07-14"));
        // Films, series and episodes are as before: the year of the name, and no day
        assert_eq!(dated("Film"), is(Some(2001), ""));
        assert_eq!(dated("No Year"), is(None, ""));
        assert_eq!(dated("Show"), is(None, ""));
        assert_eq!(dated("Season 1"), is(None, ""));
        assert_eq!(dated("Episode 1"), is(None, ""));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_year_in_a_name_is_read_as_jellyfin_reads_it() {
        for (name, year) in [
            ("Song (1999)", Some(1999)),
            ("Song [2004] 1080p", Some(2004)),
            ("Song.1999", Some(1999)),
            ("Song-1999", Some(1999)),
            ("Song_2019_07_14", Some(2019)),
            ("Prince - 1999", Some(1999)),
            ("Song 1999 Live", Some(1999)),
            ("Ab 1999", Some(1999)),
            ("Ab  1999", Some(1999)),
            ("Taylor - 1989 (2015)", Some(2015)),
            ("Song 1999 2005", Some(2005)),
            ("Song (1999) live 2005", Some(1999)),
            ("Song 1920x1080", Some(1920)),
            ("Song 1999abc", Some(1999)),
            ("1984 (Live 1985)", Some(1985)),
            ("1999", None),
            ("1999 - Prince", None),
            ("(1999) Song", None),
            ("a 1999", None),
            ("Song1999", None),
            ("Song, 1999", None),
            ("Song 19990101", None),
            ("Song 2019-07-14", None),
            ("Song 2019 07 14", None),
            ("Song (1899)", None),
            ("Song (2100)", None),
            ("Sång – 1999", Some(1999)),
        ] {
            assert_eq!(year_in_name(name), year, "{name}");
        }
    }

    #[test]
    fn a_music_video_takes_its_year_from_the_nfo_then_the_name_then_the_file() {
        use crate::testfilms::mp4_saying;
        const MADE: Option<u64> = Some(1_563_100_200);
        let (d, store) = made(&[]);
        let tagged = mp4_saying(MADE, &[(b"\xa9day", "2015-03-02")]);
        let plain = mp4_saying(MADE, &[]);
        for (name, film, nfo) in [
            ("m/Written (1990).mp4", &tagged, "<year>2001</year>"),
            ("m/Named (1990).mp4", &tagged, ""),
            ("m/Made then (2019).mp4", &plain, ""),
            ("m/Made later (1990).mp4", &plain, ""),
            ("m/Folder (1991)/alone.mp4", &plain, ""),
            ("m/Both (1992)/File (1993).mp4", &plain, ""),
            ("m/Two (1994)/first.mp4", &plain, ""),
            ("m/Two (1994)/second.mp4", &plain, ""),
            // Stays a folder for the folder in it, and the video is still alone among its files
            ("m/Stays (1995)/lead.mp4", &plain, ""),
            ("m/Stays (1995)/more/third.mp4", &plain, ""),
            ("h/Home (1990).mp4", &tagged, ""),
            ("h/Holiday (1991)/clip.mp4", &plain, ""),
        ] {
            let p = d.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, film).unwrap();
            if !nfo.is_empty() {
                let nfo = format!("<musicvideo>{nfo}</musicvideo>");
                fs::write(p.with_extension("nfo"), nfo).unwrap();
            }
        }
        let libs = [
            library_of("Music", "musicvideos", &[d.join("m")]),
            library_of("Home", "homevideos", &[d.join("h")]),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let dated = |name: &str| {
            let i = named(&l, name);
            let day = i.premiere.map(|p| iso(p)[..10].to_string());
            (i.year, day.unwrap_or_default())
        };
        let is = |year, day: &str| (year, day.to_string());
        assert_eq!(dated("Written (1990)"), is(Some(2001), "2015-03-02"));
        assert_eq!(dated("Named (1990)"), is(Some(1990), "2015-03-02"));
        // The day the file was made counts only where it is of the same year
        assert_eq!(dated("Made then (2019)"), is(Some(2019), "2019-07-14"));
        assert_eq!(dated("Made later (1990)"), is(Some(1990), ""));
        assert_eq!(dated("alone"), is(Some(1991), ""));
        assert_eq!(dated("File (1993)"), is(Some(1993), ""));
        assert_eq!(dated("first"), is(Some(2019), "2019-07-14"));
        assert_eq!(dated("lead"), is(Some(1995), ""));
        assert_eq!(dated("Home (1990)"), is(Some(2015), "2015-03-02"));
        assert_eq!(dated("clip"), is(Some(2019), "2019-07-14"));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_folder_with_one_music_video_is_not_shown() {
        let (d, store) = made(&[
            "m/Artist A/Song One.mp4",
            "m/Artist A/First Album/Song Two.mkv",
            "m/Loose Song.mp4",
            "m/Artist B/Artist B - One.mp4",
            "m/Artist B/Artist B - Two.mp4",
            "m/Single/Single.mp4",
            "m/Single/poster.jpg",
            "m/Solo/Other Name (1999).mkv",
            "m/With Sub/Clip.mp4",
            "m/With Sub/Extra/Second.mp4",
            "m/With Sub/Ignored/.ignore",
            "m/With More/Lead.mp4",
            "m/With More/More/Third.mp4",
            "m/Empty sub/One.mp4",
            "m/Empty sub/nothing/note.txt",
        ]);
        let libs = [library_of("Music", "musicvideos", &[d.join("m")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(
            tree(&l),
            [
                "Folder Artist A < Music",
                "Folder Artist B < Music",
                "Folder Empty sub < Music",
                "Folder With More < Music",
                "Folder nothing < Empty sub",
                "MusicVideo Artist B - One < Artist B",
                "MusicVideo Artist B - Two < Artist B",
                "MusicVideo Clip < Music",
                "MusicVideo Lead < With More",
                "MusicVideo Loose Song < Music",
                "MusicVideo One < Empty sub",
                "MusicVideo Other Name (1999) < Music",
                "MusicVideo Single < Music",
                "MusicVideo Song One < Artist A",
                "MusicVideo Song Two < Artist A",
                "MusicVideo Third < With More",
            ]
        );
        let poster = |name: &str| named(&l, name).primary.as_ref().map(|p| file(&p.path));
        assert_eq!(poster("Single").as_deref(), Some("poster.jpg"));
        assert_eq!(poster("Loose Song"), None);
        // The year is read from the name, which keeps it
        assert_eq!(named(&l, "Other Name (1999)").year, Some(1999));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_mixed_library_holds_films_and_series() {
        let (d, store) = made(&[
            "x/Film (2001)/Film (2001).mp4",
            "x/Film (2001)/Extras/Cut.mp4",
            "x/Film (2001)/Specials/Making of.mp4",
            "x/Loose Film (2002).mkv",
            "x/Show With Seasons/Season 01/Show S01E01.mkv",
            "x/Show With Seasons/Season 01/Show S01E02.mkv",
            "x/Show With Seasons/Season 02/Show S02E01.mkv",
            "x/Show With Nfo/tvshow.nfo",
            "x/Show With Nfo/S01E01.mkv",
            "x/Episodes Without Season Folder/S01E01.mkv",
            "x/Episodes Without Season Folder/S01E02.mkv",
            "x/S01E09.mkv",
            "x/Two Films/Alpha (1999).mp4",
            "x/Two Films/Beta (2003).mp4",
            "x/Collection/Part One (2005)/Part One (2005).mp4",
            "x/Years/2019/Trip (2019).mp4",
            "x/poster.jpg",
        ]);
        let libs = [library_of("Mixed", "mixed", &[d.join("x")])];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert!(l.problems.is_empty());
        // The folder "Specials" of a film is no season: the film stays one, beside its own
        assert_eq!(
            of_kind(&l, Kind::Movie),
            [
                "Alpha",
                "Beta",
                "Film",
                "Loose Film",
                "Making of",
                "Part One",
                "S01E01",
                "S01E02",
                "S01E09",
                "Trip"
            ]
        );
        assert_eq!(
            of_kind(&l, Kind::Series),
            ["Show With Nfo", "Show With Seasons"]
        );
        assert_eq!(
            of_kind(&l, Kind::Season),
            ["Season 1", "Season 1", "Season 2"]
        );
        assert_eq!(l.items().filter(|i| i.kind == Kind::Episode).count(), 4);
        assert!(of_kind(&l, Kind::Folder).is_empty() && of_kind(&l, Kind::Video).is_empty());
        let view = l.views().next().unwrap();
        assert!(view.primary.is_some());
        assert_eq!(l.children(&view.id).count(), 12);
        // The same series has the same id as in a series library
        let again = [library_of("Series", "tvshows", &[d.join("x")])];
        let series = |l: &Library| named(l, "Show With Nfo").id.clone();
        let other = scan(&again, &store, false, &|| false).unwrap();
        assert_eq!(series(&l), series(&other));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn files_that_are_known_are_read_again_once_for_their_tags() {
        let (d, store) = made(&[]);
        // Joined piece by piece: the name must be written as a scan writes it, on Windows too
        let film = d.join("h").join("a.mp4");
        fs::create_dir_all(d.join("h")).unwrap();
        fs::write(
            &film,
            crate::testfilms::mp4_saying(None, &[(b"\xa9day", "2015")]),
        )
        .unwrap();
        let libs = [library_of("Home", "homevideos", &[d.join("h")])];
        // As the version before kept it
        let key = film.display().to_string();
        let now = stamp(&film, &fs::metadata(&film).unwrap());
        let before = format!("4:{}", now.split_once(':').unwrap().1);
        store.save_probes(&[(key.clone(), before, Probe::default())], &[]);
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(named(&l, "a").year, Some(2015));
        // What is kept now is taken as it is: a file read again would not be 7 seconds long
        let kept = Probe {
            seconds: 7.0,
            ..Default::default()
        };
        store.save_probes(&[(key, now, kept)], &[]);
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(named(&l, "a").probe.seconds, 7.0);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn folders_of_extras_are_skipped() {
        let (d, store) = made(&[
            "films/One (2001)/One (2001).mp4",
            "films/One (2001)/Extra/Cut.mp4",
            "films/One (2001)/clips/Bit.mp4",
            "films/One (2001)/Extras/More.mp4",
            "tv/Show/Season 1/Show S01E01.mp4",
            "tv/Show/Extra/Show S01E02.mp4",
            "tv/Show/Clips/Show S01E03.mp4",
            // A series may have such a name
            "tv/Extra/Season 1/Extra S01E01.mp4",
            // Directly in a library they are folders like any other
            "films/Clips/Two (2002).mp4",
            "films/Extra/Three (2003)/Three (2003).mp4",
            "home/Clips/a.mp4",
            "home/Extra/b.mp4",
            "home/Trip/c.mp4",
            "home/Trip/Clips/not this.mp4",
            "home/Trip/Extra/nor this.mp4",
        ]);
        let libs = [
            library_of("Films", "movies", &[d.join("films")]),
            library_of("Series", "tvshows", &[d.join("tv")]),
            library_of("Home", "homevideos", &[d.join("home")]),
        ];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["One", "Three", "Two"]);
        assert_eq!(of_kind(&l, Kind::Video), ["a", "b", "c"]);
        assert_eq!(of_kind(&l, Kind::Folder), ["Clips", "Extra", "Trip"]);
        assert_eq!(of_kind(&l, Kind::Series), ["Extra", "Show"]);
        assert_eq!(l.items().filter(|i| i.kind == Kind::Episode).count(), 2);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_library_of_two_folders() {
        let (d, store) = made(&[
            "disk/One (2001).mp4",
            "card/Two (2002).mp4",
            "card/One (2001).mp4",
            "card/poster.jpg",
        ]);
        let folders = [d.join("disk"), d.join("card")];
        let both = [library_of("Films", "movies", &folders)];
        let l = scan(&both, &store, false, &|| false).unwrap();
        // The same film twice is two entries, as in Jellyfin
        assert_eq!(of_kind(&l, Kind::Movie), ["One", "One", "Two"]);
        assert_eq!((l.views().count(), l.children(&both[0].id).count()), (1, 3));
        // Somebody who may see this library has what is in both folders
        assert_eq!(
            of_kind(&l.only(&[both[0].id.clone()]), Kind::Movie).len(),
            3
        );
        // A film keeps its id whatever folders its library has
        let ids = |l: &Library| -> HashSet<String> {
            let films = l.items().filter(|i| i.kind == Kind::Movie);
            films.map(|i| i.id.clone()).collect()
        };
        let first = [library_of("Films", "movies", &folders[..1])];
        let less = scan(&first, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&less, Kind::Movie), ["One"]);
        assert!(ids(&less).is_subset(&ids(&l)) && first[0].id == both[0].id);
        // A folder inside another one: each film once
        let nested = [library_of("Films", "movies", &[d.join("card"), d.clone()])];
        let l = scan(&nested, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["One", "One", "Two"]);
        assert_eq!(
            l.only(&[nested[0].id.clone()])
                .children(&nested[0].id)
                .count(),
            3
        );
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_drive_that_is_out_clears_nothing() {
        let (d, store) = made(&["disk/One (2001).mp4", "card/Two (2002).mp4"]);
        let (disk, card) = (d.join("disk"), d.join("card"));
        let libs = [library_of("Films", "movies", &[disk, card.clone()])];
        let known = |store: &Store| store.probes().keys().any(|p| p.contains("Two (2002)"));
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["One", "Two"]);
        assert!(l.problems.is_empty() && known(&store));
        // The card is out and its folder is still there, empty: what is known of its films stays
        fs::remove_file(card.join("Two (2002).mp4")).unwrap();
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(of_kind(&l, Kind::Movie), ["One"]);
        assert!(l.problems.len() == 1 && l.problems[0].contains("is empty"));
        assert!(known(&store));
        // The folder itself is gone
        fs::remove_dir(&card).unwrap();
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(
            (of_kind(&l, Kind::Movie), l.problems.len()),
            (vec!["One".into()], 1)
        );
        assert!(known(&store));
        // A folder that somebody emptied on purpose says so with a file, and is no problem
        fs::create_dir(&card).unwrap();
        fs::write(card.join(".ignore"), "").unwrap();
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert!(l.problems.is_empty() && !known(&store));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn one_series_in_two_folders() {
        let (d, store) = made(&[
            "disk/Show/Season 1/Show S01E01.mp4",
            "disk/Twin (1990)/Twin S01E01.mp4",
            "disk/Numbered/Numbered S01E01.mp4",
            "card/Show (2005)/Season 1/Show S01E02.mp4",
            "card/Show (2005)/Season 1/poster.jpg",
            "card/Show (2005)/Season 2/Show S02E01.mp4",
            "card/Show (2005)/poster.jpg",
            "card/Show (2005)/season02-poster.jpg",
            "card/Twin (2020)/Twin S01E01.mp4",
            "card/Numbered/Numbered S01E02.mp4",
        ]);
        let nfo = |f: &str, n: u32| {
            let text = format!("<tvshow><tmdbid>{n}</tmdbid></tvshow>");
            fs::write(d.join(f), text).unwrap()
        };
        nfo("disk/Numbered/tvshow.nfo", 1);
        nfo("card/Numbered/tvshow.nfo", 2);
        let folders = [d.join("disk"), d.join("card")];
        let libs = [library_of("Series", "tvshows", &folders)];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        // Other years or other numbers: other series
        assert_eq!(
            of_kind(&l, Kind::Series),
            ["Numbered", "Numbered", "Show", "Twin", "Twin"]
        );
        let show = l
            .items()
            .find(|i| i.kind == Kind::Series && i.name == "Show");
        let show = show.unwrap();
        let episodes = l.episodes(&show.id);
        let numbers: Vec<_> = episodes
            .iter()
            .map(|e| (e.parent_index.unwrap(), e.index.unwrap()))
            .collect();
        assert_eq!(numbers, [(1, 1), (1, 2), (2, 1)]);
        let seasons: Vec<_> = l.children(&show.id).collect();
        assert_eq!(seasons.len(), 2);
        // Pictures that only the second folder has
        assert_eq!(show.year, Some(2005));
        assert!(show.primary.is_some() && seasons.iter().all(|s| s.primary.is_some()));
        // The series and its first season are what they were with the first folder alone
        let first = [library_of("Series", "tvshows", &folders[..1])];
        let less = scan(&first, &store, false, &|| false).unwrap();
        assert!(less.get(&show.id).is_some());
        assert!(seasons
            .iter()
            .filter(|s| s.index == Some(1))
            .all(|s| less.get(&s.id).is_some()));
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_same_episode_in_two_folders() {
        let (d, store) = made(&[
            "disk/Show/Season 1/Show S01E01.mkv",
            "card/Show/Season 1/Show S01E01.mkv",
        ]);
        let folders = [d.join("disk"), d.join("card")];
        let libs = [library_of("Series", "tvshows", &folders)];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let ids: HashSet<_> = l.items().map(|i| &i.id).collect();
        assert_eq!(ids.len(), l.items().count());
        // One series with one season, which has both files, as two episodes with one number
        assert_eq!(of_kind(&l, Kind::Series), ["Show"]);
        let season = l.items().find(|i| i.kind == Kind::Season).unwrap();
        let files: Vec<_> = l.children(&season.id).map(|e| (e.index, &e.path)).collect();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|f| f.0 == Some(1)) && files[0].1 != files[1].1);
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_season_tells_about_itself_in_season_nfo() {
        let (d, store) = made(&[
            "tv/Show/Season 0/Show S00E01.mp4",
            "tv/Show/Season 1/Show S01E01.mp4",
            "tv/Show/Season 1/Show S01E01.nfo",
            "tv/Show/Season 2/Part one/Show S02E01.mp4",
            "tv/Show/Season 3/Show S03E01.mp4",
        ]);
        let write = |f: &str, text: &str| fs::write(d.join("tv/Show").join(f), text).unwrap();
        write(
            "Season 1/Show S01E01.nfo",
            "<episodedetails><aired>2003-04-05</aired></episodedetails>",
        );
        let libs = [library_of("Series", "tvshows", &[d.join("tv")])];
        let seasons = || {
            let l = scan(&libs, &store, false, &|| false).unwrap();
            let mut v: Vec<Item> = l
                .items()
                .filter(|i| i.kind == Kind::Season)
                .cloned()
                .collect();
            v.sort_by(|a, b| a.sort.cmp(&b.sort));
            v
        };
        let before = seasons();
        assert!(before.iter().all(|s| s.overview.is_none() && !s.named));
        assert_eq!(before[1].year, None);

        write(
            "Season 0/season.nfo",
            "<season><title>Extras</title><plot>Odds and ends.</plot></season>",
        );
        write(
            "Season 1/season.nfo",
            "<season><title>Zeta</title><plot>The first.</plot><premiered>1999-01-01</premiered>\
            <seasonnumber>7</seasonnumber></season>",
        );
        write(
            "Season 2/season.nfo",
            "<season><seasonname>Alpha</seasonname><premiered>2004-05-06</premiered></season>",
        );
        let after = seasons();
        let told: Vec<_> = after
            .iter()
            .map(|s| (s.index, s.name.as_str(), s.overview.as_deref(), s.year))
            .collect();
        assert_eq!(
            told,
            [
                (Some(0), "Specials", Some("Odds and ends."), None),
                // The episode's date, not the file's
                (Some(1), "Zeta", Some("The first."), Some(2003)),
                (Some(2), "Alpha", None, Some(2004)),
                (Some(3), "Season 3", None, None),
            ]
        );
        assert_eq!(after[1].premiere, parse_date("2003-04-05"));
        assert_eq!(after[2].premiere, parse_date("2004-05-06"));
        assert!(before.iter().zip(&after).all(|(a, b)| a.id == b.id));

        write(
            "Season 1/season.nfo",
            "<season><plot>Changed.</plot></season>",
        );
        let again = seasons();
        assert_eq!(
            (again[1].name.as_str(), again[1].overview.as_deref()),
            ("Season 1", Some("Changed."))
        );
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn the_series_of_the_same_year_is_meant() {
        let (d, store) = made(&[
            "disk/Doctor Who/Doctor Who S01E01.mp4",
            "disk/Doctor Who (2005)/Doctor Who S01E02.mp4",
            "card/Doctor Who (2005)/Doctor Who S01E03.mp4",
            "more/Doctor Who (1963)/Doctor Who S01E04.mp4",
            "disk/Twin (1990)/Twin S01E01.mp4",
            "disk/Twin (2020)/Twin S01E02.mp4",
            "card/Twin/Twin S01E03.mp4",
        ]);
        let folders = [d.join("disk"), d.join("card"), d.join("more")];
        let libs = [library_of("Series", "tvshows", &folders)];
        let l = scan(&libs, &store, false, &|| false).unwrap();
        let mut got: Vec<(String, Option<i64>, Vec<i64>)> = l
            .items()
            .filter(|i| i.kind == Kind::Series)
            .map(|s| {
                let numbers = l.episodes(&s.id).iter().filter_map(|e| e.index).collect();
                (s.name.clone(), s.year, numbers)
            })
            .collect();
        got.sort();
        let series = |name: &str, year, numbers: &[i64]| (name.to_string(), year, numbers.to_vec());
        assert_eq!(
            got,
            [
                // The one without a year is the only one that 1963 could be
                series("Doctor Who", Some(1963), &[1, 4]),
                series("Doctor Who", Some(2005), &[2, 3]),
                // Two could be meant and neither says so: a series of its own
                series("Twin", None, &[3]),
                series("Twin", Some(1990), &[1]),
                series("Twin", Some(2020), &[2]),
            ]
        );
        drop(store);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_file_that_stops_the_server_is_left_alone() {
        let d = std::env::temp_dir().join(format!("hard-{}", random_hex(8)));
        let film = d.join("films").join("Bad (2001).mp4"); // as a scan writes it, also on Windows
        fs::create_dir_all(d.join("films")).unwrap();
        fs::write(&film, b"some bytes").unwrap();
        let store = Store::open(&d.join("data")).unwrap();
        let libs = [library_of("a", "movies", &[d.join("films")])];
        let mut reads = 0;
        let last = |bytes: &str, read: &mut dyn FnMut()| {
            let mut s = Scan::new(&store, true, &|| false);
            s.careful(&film, bytes, read).is_some()
        };
        // Read to the end, however often: nothing is held against it
        for _ in 0..3 {
            assert!(last("1", &mut || reads += 1))
        }
        // The server ends in the middle: twice, and not a third time. The note is what a dead
        // program leaves behind.
        let dies = || {
            store.reading.begin(
                &film.display().to_string(),
                &format!("{}:1", env!("CARGO_PKG_VERSION")),
            )
        };
        dies();
        // After the first time the others are read before it
        let mut s = Scan::new(&store, false, &|| false);
        assert!(
            s.careful(&film, "1", || ()).is_none()
                && s.later
                && s.careful(&d.join("other"), "1", || ()).is_some()
        );
        dies();
        assert!(
            !last("1", &mut || reads += 1)
                && !last("1", &mut || reads += 1)
                && last("2", &mut || ())
        );
        assert_eq!(
            (
                reads,
                store
                    .activity()
                    .iter()
                    .filter(|a| a.kind == "FileSkipped")
                    .count()
            ),
            (3, 1)
        );
        dies();
        drop(Scan::new(&store, true, &|| false));
        dies();
        // Its real state now, as a scan sees it: listed without details, and the owner is told
        let m = fs::metadata(&film).unwrap();
        store.set_meta(
            "hard",
            Some(
                &serde_json::json!({
                    film.display().to_string(): [
                        format!("{}:{}", env!("CARGO_PKG_VERSION"), stamp(&film, &m)),
                        2,
                        now(),
                    ],
                })
                .to_string(),
            ),
        );
        store.reading.end();
        let l = scan(&libs, &store, false, &|| false).unwrap();
        assert_eq!(
            (
                l.items().filter(|i| i.kind == Kind::Movie).count(),
                l.left.len(),
                l.later,
                l.told().len(),
                l.problems.len()
            ),
            (1, 1, false, 1, 0)
        );
        // Somebody asks for a scan: one more try, after everything else, and it is forgiven
        store.reading.try_all();
        assert!(scan(&libs, &store, false, &|| false).unwrap().later);
        let l = scan(&libs, &store, true, &|| false).unwrap();
        assert!(l.told().is_empty() && l.left.is_empty() && store.meta("hard").is_none());
        // A mistake in this program with one file is not the end of the scan
        assert!(Scan::new(&store, true, &|| false)
            .careful(&film, "3", || panic!("on purpose"))
            .is_none());
        drop(store); // Windows deletes no open files
        fs::remove_dir_all(d).unwrap();
    }
}
