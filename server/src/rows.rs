//! The rows of films and series that the server proposes for the home screen, so that every app
//! shows the same ones. Only the choosing is done here; `api/home.rs` turns it into an answer.
//!
//! To add, drop or move a row: each kind has a function that proposes it, and `rows` asks them in
//! the order they are shown.
use crate::library::{Item, Kind, Library};
use crate::query::Data;
use crate::util::md5_hex;
use serde_json::{json, Value};
use std::collections::HashMap;

/// A row with fewer items than this is not shown: it would look empty
const ENOUGH: usize = 6;
/// The items of one row
const MOST_ITEMS: usize = 20;
/// The rows of one answer
pub const MOST_ROWS: usize = 8;
/// In how many rows of one answer an item may stand
const MOST_USES: usize = 2;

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
            let (played, started) = match item.kind {
                Kind::Series => series
                    .get(item.id.as_str())
                    .map_or((false, false), Watched::state),
                _ => (own.played, !own.played && own.position > 0),
            };
            let chance = home.chance(&item.id);
            home.all.push(Choice {
                item,
                played,
                started,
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
}

impl Watched {
    /// (watched to the end, begun) for the series as a whole
    fn state(&self) -> (bool, bool) {
        let all = self.episodes > 0 && self.played == self.episodes;
        (all, !all && self.any)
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
    /// Takes the row if enough of its items are left. Says whether it did.
    fn add(&mut self, idea: Idea<'_, 'a>) -> bool {
        let items: Vec<&'a Item> = idea
            .candidates
            .iter()
            .map(|c| c.item)
            .filter(|i| self.uses.get(i.id.as_str()).copied().unwrap_or(0) < MOST_USES)
            .take(MOST_ITEMS)
            .collect();
        if items.len() < ENOUGH {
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

/// The rows for one person on one day, at most `limit` of them. `l` is the library as that person
/// sees it. A smaller limit gives the first rows of the same answer.
pub fn rows<'a>(l: &'a Library, data: &Data, user: &str, day: i64, limit: usize) -> Vec<Row<'a>> {
    let home = Home::gather(l, data, user, day);
    let mut page = Page::default();
    page.add(top_unseen(&home));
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
}
