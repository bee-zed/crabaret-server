//! The rows of films and series that the server proposes for the home screen, so that every app
//! shows the same ones. Only the choosing is done here; `api/home.rs` turns it into an answer.
//!
//! To add, drop or move a row: each kind has a function that proposes it, and `rows` asks them in
//! the order they are shown.
use crate::library::{Item, Kind, Library};
use crate::query::Data;
use crate::util::{iso, md5_hex, TICKS};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

const DAY_TICKS: i64 = TICKS * 86_400;
/// A row with fewer items than this is not shown: it would look empty
const ENOUGH: usize = 6;
/// The items of one row
const MOST_ITEMS: usize = 20;
/// The rows of one answer
pub const MOST_ROWS: usize = 8;
/// In how many rows of one answer an item may stand
const MOST_USES: usize = 2;
/// The rows of genres in one answer
const GENRE_ROWS: usize = 3;
/// After so many days, something watched says half as much about a person's taste
const TASTE_DAYS: f64 = 90.0;
/// A film shorter than this is short
const SHORT_SECONDS: f64 = 90.0 * 60.0;

/// One row as it goes to the app
pub struct Row<'a> {
    pub id: String,
    /// With `subject`, lets an app word the title itself
    pub kind: &'static str,
    pub title: String,
    pub subject: Option<String>,
    pub items: Vec<&'a Item>,
    /// What to ask /Users/{id}/Items to see the whole row, when that can be said there
    pub more: Option<Value>,
}

/// One film or series with a poster, and what the person has done with it
struct Choice<'a> {
    item: &'a Item,
    /// Watched to the end: a film itself, or every episode of a series
    played: bool,
    /// Begun and not watched to the end
    started: bool,
    /// When it was last watched, in ticks; 0 when not known
    last_played: i64,
    /// Orders things that are otherwise equal. The same all day, and different for each person.
    chance: String,
}

impl Choice<'_> {
    /// Neither watched nor begun
    fn fresh(&self) -> bool {
        !self.played && !self.started
    }
    fn rating(&self) -> f64 {
        self.item.rating.unwrap_or(0.0)
    }
}

/// Everything the rows are chosen from
struct Home<'a> {
    /// The best rated first
    all: Vec<Choice<'a>>,
    user: String,
    /// Days since 1970 (UTC)
    day: i64,
}

impl<'a> Home<'a> {
    /// `l` is the library as the person sees it, so nothing else can get into a row
    fn gather(l: &'a Library, data: &Data, user: &str, day: i64) -> Self {
        let mut home = Home {
            all: vec![],
            user: user.into(),
            day,
        };
        let series = episodes_watched(l, data);
        for item in l.items() {
            let poster = item.primary.is_some();
            if !poster || !matches!(item.kind, Kind::Movie | Kind::Series) {
                continue;
            }
            let own = data.get(&item.id).cloned().unwrap_or_default();
            let (played, started, last_played) = match item.kind {
                Kind::Series => series
                    .get(item.id.as_str())
                    .map_or((false, false, 0), Watched::state),
                _ => (own.played, !own.played && own.position > 0, own.last_played),
            };
            let chance = home.chance(&item.id);
            home.all.push(Choice {
                item,
                played,
                started,
                last_played,
                chance,
            });
        }
        home.all.sort_by(|a, b| {
            b.rating()
                .total_cmp(&a.rating())
                .then_with(|| a.chance.cmp(&b.chance))
        });
        home
    }

    /// A number that looks random but follows from the person, the day and `what`
    fn chance(&self, what: &str) -> String {
        md5_hex(&format!("{}:{}:{what}", self.user, self.day))
    }

    /// The year of `day`
    fn year(&self) -> i64 {
        let date = iso(self.day * DAY_TICKS);
        date[..4].parse().unwrap_or(1970)
    }

    /// The choices that pass the test, best rated first
    fn only(&self, test: impl Fn(&Choice<'a>) -> bool) -> Vec<&Choice<'a>> {
        self.all.iter().filter(|c| test(c)).collect()
    }
}

/// What a person has watched of one series
#[derive(Default)]
struct Watched {
    episodes: usize,
    played: usize,
    /// An episode was watched, or begun
    any: bool,
    /// When an episode was last watched
    last: i64,
}

impl Watched {
    /// (watched to the end, begun, last watched) for the series as a whole
    fn state(&self) -> (bool, bool, i64) {
        let all = self.episodes > 0 && self.played == self.episodes;
        (all, !all && self.any, self.last)
    }
}

/// In one pass over all episodes, as asking for each series' episodes would read the whole library
/// once for every series
fn episodes_watched<'a>(l: &'a Library, data: &Data) -> HashMap<&'a str, Watched> {
    let mut all: HashMap<&str, Watched> = HashMap::new();
    for e in l.items().filter(|i| i.kind == Kind::Episode) {
        let Some(series) = e.series.as_deref() else {
            continue;
        };
        let w = all.entry(series).or_default();
        w.episodes += 1;
        if let Some(d) = data.get(&e.id) {
            w.played += usize::from(d.played);
            w.any |= d.played || d.position > 0;
            w.last = w.last.max(d.last_played);
        }
    }
    all
}

/// A row that a rule would like to show, with everything that fits it
struct Idea<'h, 'a> {
    id: String,
    kind: &'static str,
    title: String,
    subject: Option<String>,
    /// In the order of the row
    candidates: Vec<&'h Choice<'a>>,
    more: Option<Value>,
}

/// The rows chosen so far
#[derive(Default)]
struct Page<'a> {
    rows: Vec<Row<'a>>,
    /// In how many rows each item stands, by id
    uses: HashMap<&'a str, usize>,
}

impl<'a> Page<'a> {
    /// Takes the first of these rows that has enough items
    fn first<'h>(&mut self, ideas: impl IntoIterator<Item = Idea<'h, 'a>>)
    where
        'a: 'h,
    {
        for idea in ideas {
            if self.add(idea, false) {
                break;
            }
        }
    }

    /// Takes the row if enough of its items are left. Says whether it did. With `distinct`, a row
    /// that would mostly repeat one that is there already is not taken either.
    fn add(&mut self, idea: Idea<'_, 'a>, distinct: bool) -> bool {
        let items: Vec<&'a Item> = idea
            .candidates
            .iter()
            .map(|c| c.item)
            .filter(|i| self.uses.get(i.id.as_str()).copied().unwrap_or(0) < MOST_USES)
            .take(MOST_ITEMS)
            .collect();
        if items.len() < ENOUGH || distinct && self.rows.iter().any(|r| mostly_in(&items, r)) {
            return false;
        }
        for i in &items {
            *self.uses.entry(i.id.as_str()).or_insert(0) += 1;
        }
        self.rows.push(Row {
            id: idea.id,
            kind: idea.kind,
            title: idea.title,
            subject: idea.subject,
            items,
            more: idea.more,
        });
        true
    }
}

/// Whether more than half of these items stand in that row
fn mostly_in(items: &[&Item], row: &Row) -> bool {
    let shared = items
        .iter()
        .filter(|i| row.items.iter().any(|x| x.id == i.id))
        .count();
    shared * 2 > items.len()
}

/// The query that lists films and series like those of a row, to which `more` adds its own part
fn query(more: Value) -> Value {
    let mut q = json!({
        "IncludeItemTypes": "Movie,Series",
        "Recursive": "true",
        "ImageTypes": "Primary",
    });
    if let (Some(q), Value::Object(more)) = (q.as_object_mut(), more) {
        q.extend(more);
    }
    q
}

/// "Top rated, not seen yet"
fn top_unseen<'h, 'a>(home: &'h Home<'a>) -> Idea<'h, 'a> {
    Idea {
        id: "top-unseen".into(),
        kind: "TopUnseen",
        title: "Top rated, not seen yet".into(),
        subject: None,
        candidates: home.only(|c| c.fresh() && c.rating() > 0.0),
        more: Some(query(json!({
            "Filters": "IsUnplayed",
            "MinCommunityRating": "0.01",
            "SortBy": "CommunityRating,SortName",
            "SortOrder": "Descending,Ascending",
        }))),
    }
}

/// One genre of the library, and how much the person likes it
struct Genre {
    /// As the first item with it writes it
    name: String,
    /// Grows with everything watched that has this genre, more for what was watched lately
    taste: f64,
    items: usize,
}

/// How much something that was watched or begun says about a person's taste today
fn taste(home: &Home, c: &Choice) -> f64 {
    if c.fresh() {
        return 0.0;
    }
    let days = home.day - c.last_played / DAY_TICKS;
    TASTE_DAYS / (TASTE_DAYS + days.max(0) as f64)
}

/// The genres the person has watched most come first. Where they have watched nothing, the largest.
fn genres(home: &Home) -> Vec<Genre> {
    // By lower case name, as the lists do not tell "Drama" from "drama"
    let mut all: BTreeMap<String, Genre> = BTreeMap::new();
    for c in &home.all {
        let liked = taste(home, c);
        for name in &c.item.genres {
            let g = all.entry(name.to_lowercase()).or_insert_with(|| Genre {
                name: name.clone(),
                taste: 0.0,
                items: 0,
            });
            g.taste += liked;
            g.items += 1;
        }
    }
    let mut all: Vec<Genre> = all.into_values().collect();
    all.sort_by_cached_key(|g| home.chance(&g.name));
    all.sort_by(|a, b| b.taste.total_cmp(&a.taste).then(b.items.cmp(&a.items)));
    all
}

/// "More Comedy": what was not watched first
fn genre_row<'h, 'a>(home: &'h Home<'a>, genre: &str) -> Idea<'h, 'a> {
    let mut candidates = home.only(|c| c.item.genres.iter().any(|g| g.eq_ignore_ascii_case(genre)));
    candidates.sort_by_key(|c| c.played);
    Idea {
        id: format!("genre-{}", genre.to_lowercase()),
        kind: "Genre",
        title: format!("More {genre}"),
        subject: Some(genre.into()),
        candidates,
        more: Some(query(json!({
            "Genres": genre,
            "SortBy": "IsPlayed,CommunityRating,SortName",
            "SortOrder": "Ascending,Descending,Ascending",
        }))),
    }
}

/// Up to three rows of genres that differ enough from what is there
fn add_genres<'a>(page: &mut Page<'a>, home: &Home<'a>) {
    let mut added = 0;
    for g in genres(home) {
        if added == GENRE_ROWS {
            break;
        }
        // Most genres of a small library are too small: no need to look through everything
        if g.items >= ENOUGH {
            added += usize::from(page.add(genre_row(home, &g.name), true));
        }
    }
}

/// "Released lately": this year and last. By the year alone, as many films have no exact date.
fn recent<'h, 'a>(home: &'h Home<'a>) -> Idea<'h, 'a> {
    let (year, end) = (home.year(), (home.day + 1) * DAY_TICKS);
    let mut candidates = home.only(|c| {
        let lately = c.item.year.is_some_and(|y| y == year || y == year - 1);
        c.fresh() && lately && c.item.premiere.is_none_or(|p| p < end)
    });
    candidates.sort_by_key(|c| std::cmp::Reverse((c.item.year, c.item.premiere)));
    Idea {
        id: "recent".into(),
        kind: "Recent",
        title: "Released lately".into(),
        subject: None,
        candidates,
        more: Some(query(json!({
            "Filters": "IsUnplayed",
            "Years": format!("{},{year}", year - 1),
            "SortBy": "ProductionYear,PremiereDate,CommunityRating,SortName",
            "SortOrder": "Descending,Descending,Descending,Ascending",
        }))),
    }
}

/// The decade a film is from: 1990 for 1994
fn decade(c: &Choice) -> Option<i64> {
    c.item.year.map(|y| y - y.rem_euclid(10))
}

/// "From the 1990s": every decade there is, in today's order. The first with enough items is shown,
/// so that it is another decade on another day.
fn decades<'h, 'a>(home: &'h Home<'a>) -> impl Iterator<Item = Idea<'h, 'a>> {
    let mut all: Vec<i64> = home.all.iter().filter_map(decade).collect();
    all.sort_unstable();
    all.dedup();
    all.sort_by_cached_key(|d| home.chance(&d.to_string()));
    all.into_iter().map(|d| decade_row(home, d))
}

fn decade_row<'h, 'a>(home: &'h Home<'a>, from: i64) -> Idea<'h, 'a> {
    let mut candidates = home.only(|c| decade(c) == Some(from));
    candidates.sort_by_key(|c| c.played);
    let years: Vec<String> = (from..from + 10).map(|y| y.to_string()).collect();
    Idea {
        id: format!("decade-{from}"),
        kind: "Decade",
        title: format!("From the {from}s"),
        subject: Some(from.to_string()),
        candidates,
        more: Some(query(json!({
            "Years": years.join(","),
            "SortBy": "IsPlayed,CommunityRating,SortName",
            "SortOrder": "Ascending,Descending,Ascending",
        }))),
    }
}

/// "Under 90 minutes": films only, and only where the length is known
fn short<'h, 'a>(home: &'h Home<'a>) -> Idea<'h, 'a> {
    let is_short = |seconds: f64| seconds > 0.0 && seconds < SHORT_SECONDS;
    Idea {
        id: "short".into(),
        kind: "Short",
        title: "Under 90 minutes".into(),
        subject: None,
        candidates: home
            .only(|c| c.fresh() && c.item.kind == Kind::Movie && is_short(c.item.probe.seconds)),
        // The lists cannot be narrowed by length
        more: None,
    }
}

/// The rows for one person on one day, at most `limit` of them. `l` is the library as that person
/// sees it. A smaller limit gives the first rows of the same answer.
pub fn rows<'a>(l: &'a Library, data: &Data, user: &str, day: i64, limit: usize) -> Vec<Row<'a>> {
    let home = Home::gather(l, data, user, day);
    let mut page = Page::default();
    page.add(top_unseen(&home), false);
    add_genres(&mut page, &home);
    page.add(recent(&home), false);
    page.first(decades(&home));
    page.add(short(&home), false);
    page.rows.truncate(limit.min(MOST_ROWS));
    page.rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Image;
    use crate::store::UserData;
    use std::path::Path;

    const DAY: i64 = 20_815; // 28 December 2026

    /// A film with a poster; the tests change what matters to them
    fn film(name: &str) -> Item {
        let path = format!("/films/{name}.mkv");
        let mut i = Item::new(Kind::Movie, Path::new(&path), name.into(), "films", "films");
        i.primary = Some(Image {
            path: path.into(),
            tag: name.into(),
        });
        i
    }

    /// `n` films called `name` 0, `name` 1…, each changed by `change`
    fn films(name: &str, n: usize, change: impl Fn(&mut Item, usize)) -> Vec<Item> {
        (0..n)
            .map(|k| {
                let mut i = film(&format!("{name} {k}"));
                change(&mut i, k);
                i
            })
            .collect()
    }

    fn played() -> UserData {
        UserData {
            played: true,
            count: 1,
            ..Default::default()
        }
    }

    /// What was done with these items: the same for each
    fn marked(items: &[Item], as_what: UserData) -> Data {
        items
            .iter()
            .map(|i| (i.id.clone(), as_what.clone()))
            .collect()
    }

    fn ask(l: &Library, data: &Data) -> Vec<String> {
        let rows = rows(l, data, "ann", DAY, MOST_ROWS);
        rows.iter().map(|r| r.id.clone()).collect()
    }

    fn row<'a>(l: &'a Library, data: &Data, id: &str) -> Option<Row<'a>> {
        rows(l, data, "ann", DAY, MOST_ROWS)
            .into_iter()
            .find(|r| r.id == id)
    }

    fn names(row: &Row) -> Vec<String> {
        row.items.iter().map(|i| i.name.clone()).collect()
    }

    /// Films of one genre, without a rating so that they do not make a row of the best
    fn of_genre(genre: &str, n: usize) -> Vec<Item> {
        films(genre, n, |i, _| i.genres = vec![genre.into()])
    }

    fn watched(days_ago: i64) -> UserData {
        UserData {
            last_played: (DAY - days_ago) * TICKS * 86_400,
            ..played()
        }
    }

    fn rated(n: usize) -> Vec<Item> {
        films("Rated", n, |i, k| i.rating = Some(5.0 + k as f64 / 10.0))
    }

    #[test]
    fn an_empty_library_has_no_rows() {
        assert!(ask(&Library::of(vec![]), &Data::new()).is_empty());
    }

    #[test]
    fn too_few_items_make_no_row() {
        let l = Library::of(rated(ENOUGH - 1));
        assert!(ask(&l, &Data::new()).is_empty());
        let l = Library::of(rated(ENOUGH));
        assert_eq!(ask(&l, &Data::new()), ["top-unseen"]);
    }

    #[test]
    fn a_row_is_no_longer_than_twenty() {
        let l = Library::of(rated(30));
        assert_eq!(row(&l, &Data::new(), "top-unseen").unwrap().items.len(), 20);
    }

    #[test]
    fn items_without_a_poster_are_left_out() {
        let mut all = rated(ENOUGH);
        all[0].primary = None;
        assert!(ask(&Library::of(all), &Data::new()).is_empty());
    }

    #[test]
    fn top_rated_not_seen_yet() {
        let mut all = rated(8);
        all.push(film("No rating"));
        let mut data = marked(&all[7..8], played());
        data.insert(
            all[6].id.clone(),
            UserData {
                position: 100,
                ..Default::default()
            },
        );
        let l = Library::of(all);
        let r = row(&l, &data, "top-unseen").unwrap();
        let best_first: Vec<_> = (0..6).rev().map(|k| format!("Rated {k}")).collect();
        assert_eq!(names(&r), best_first);
    }

    #[test]
    fn a_series_with_one_episode_watched_is_not_unseen() {
        let mut all = rated(ENOUGH);
        let mut show = Item::new(Kind::Series, Path::new("/tv/S"), "S".into(), "tv", "tv");
        show.rating = Some(9.0);
        show.primary = all[0].primary.clone();
        let episodes: Vec<Item> = (0..2)
            .map(|k| {
                let path = format!("/tv/S/{k}.mkv");
                let mut e = Item::new(
                    Kind::Episode,
                    Path::new(&path),
                    path.clone(),
                    &show.id,
                    "tv",
                );
                e.series = Some(show.id.clone());
                e
            })
            .collect();
        let data = marked(&episodes[..1], played());
        all.push(show);
        let unwatched = Library::of([all.clone(), episodes.clone()].concat());
        assert_eq!(
            names(&row(&unwatched, &Data::new(), "top-unseen").unwrap())[0],
            "S"
        );
        let l = Library::of([all, episodes].concat());
        assert!(!names(&row(&l, &data, "top-unseen").unwrap()).contains(&"S".to_string()));
    }

    #[test]
    fn people_limited_to_some_folders_get_only_their_own() {
        let kids = films("Kids", ENOUGH, |i, _| {
            i.rating = Some(1.0);
            i.view = "kids".into();
        });
        let l = Library::of([rated(30), kids].concat()).only(&["kids".to_string()]);
        let r = row(&l, &Data::new(), "top-unseen").unwrap();
        assert!(r.items.iter().all(|i| i.view == "kids"));
        assert_eq!(r.items.len(), ENOUGH);
    }

    #[test]
    fn the_same_day_gives_the_same_answer() {
        // All rated alike, so only chance orders them
        let l = Library::of(films("Same", 40, |i, _| i.rating = Some(7.0)));
        let of = |user: &str, day: i64| {
            let r = rows(&l, &Data::new(), user, day, MOST_ROWS);
            names(&r[0])
        };
        assert_eq!(of("ann", DAY), of("ann", DAY));
        assert_ne!(of("ann", DAY), of("ann", DAY + 1));
        assert_ne!(of("ann", DAY), of("bob", DAY));
    }

    #[test]
    fn without_anything_watched_the_largest_genres_come_first() {
        let l = Library::of(
            [
                of_genre("Small", 7),
                of_genre("Large", 9),
                of_genre("Middle", 8),
                of_genre("Least", 6),
                of_genre("Tiny", 5),
            ]
            .concat(),
        );
        assert_eq!(
            ask(&l, &Data::new()),
            ["genre-large", "genre-middle", "genre-small"]
        );
    }

    #[test]
    fn genres_watched_lately_come_first() {
        let old = of_genre("Old", 8);
        let new = of_genre("New", 7);
        let large = of_genre("Large", 20);
        let mut data = marked(&old[..1], watched(900));
        data.extend(marked(&new[..1], watched(1)));
        let l = Library::of([old, new, large].concat());
        assert_eq!(ask(&l, &data), ["genre-new", "genre-old", "genre-large"]);
        // What was not watched comes first
        let r = row(&l, &data, "genre-new").unwrap();
        assert_eq!(r.items.last().unwrap().name, "New 0");
        assert_eq!(r.title, "More New");
    }

    #[test]
    fn two_genres_with_the_same_films_make_one_row() {
        let both = films("Both", 8, |i, _| {
            i.genres = vec!["Action".into(), "Adventure".into()]
        });
        let l = Library::of(both);
        assert_eq!(ask(&l, &Data::new()).len(), 1);
    }

    #[test]
    fn an_item_stands_in_two_rows_at_most() {
        // Six rated films of two genres: in the row of the best and in the row of the first genre,
        // so the row of the second genre has only its other films
        let hot = films("Hot", 6, |i, _| {
            i.rating = Some(9.0);
            i.genres = vec!["Drama".into(), "Crime".into()];
        });
        let l = Library::of([hot, of_genre("Drama", 6), of_genre("Crime", 6)].concat());
        let rows = rows(&l, &Data::new(), "ann", DAY, MOST_ROWS);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].items.len(), 12);
        assert!(names(&rows[2]).iter().all(|n| !n.starts_with("Hot")));
        assert_eq!(rows[2].items.len(), 6);
    }

    #[test]
    fn released_lately_newest_first() {
        let new = films("New", 6, |i, k| i.year = Some(2025 + k as i64 % 2));
        let old = films("Old", 6, |i, _| i.year = Some(2024));
        let mut coming = film("Coming");
        coming.year = Some(2026);
        coming.premiere = Some((DAY + 30) * DAY_TICKS);
        let l = Library::of([new, old, vec![coming]].concat());
        let r = row(&l, &Data::new(), "recent").unwrap();
        let years: Vec<_> = r.items.iter().map(|i| i.year.unwrap()).collect();
        assert_eq!(years, [2026, 2026, 2026, 2025, 2025, 2025]);
    }

    #[test]
    fn one_decade_a_day() {
        let of = |year: i64| {
            films(&year.to_string(), 6, move |i, k| {
                i.year = Some(year + k as i64);
            })
        };
        let few = films("1950", 5, |i, _| i.year = Some(1950));
        let l = Library::of([of(1970), of(1980), of(1990), few].concat());
        let on = |day: i64| {
            let rows = rows(&l, &Data::new(), "ann", day, MOST_ROWS);
            let all: Vec<_> = rows.into_iter().filter(|r| r.kind == "Decade").collect();
            assert_eq!(all.len(), 1);
            all[0].subject.clone().unwrap()
        };
        let mut seen: Vec<String> = (DAY..DAY + 30).map(on).collect();
        assert_eq!(on(DAY), on(DAY));
        seen.sort();
        seen.dedup();
        assert_eq!(seen, ["1970", "1980", "1990"]);
    }

    #[test]
    fn short_films_of_a_known_length() {
        let short = films("Short", 6, |i, _| i.probe.seconds = 3000.0);
        let long = films("Long", 6, |i, _| i.probe.seconds = 5400.0);
        let unknown = films("Unknown", 6, |_, _| {});
        let l = Library::of([short.clone(), long, unknown].concat());
        let r = row(&l, &Data::new(), "short").unwrap();
        assert!(names(&r).iter().all(|n| n.starts_with("Short")));
        assert!(row(&l, &marked(&short[..1], played()), "short").is_none());
    }
}
