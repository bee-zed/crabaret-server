//! Episode numbers in the other forms that Jellyfin understands: "01 - Title", "Episode 16",
//! "Show - 101", "Show 2024-03-17" and more. `library::episode_numbers` reads S01E02 and 1x02
//! first; only a name in which it finds nothing comes here.
//!
//! Jellyfin tries a list of expressions, in order, and takes the first that fits
//! (EpisodeExpressions in NamingOptions.cs, applied by EpisodePathParser.cs). Each function below
//! does what one of them does, and their order is Jellyfin's. A name is read as the expression
//! would read it, also where that gives a number nobody meant, such as episode 1080 for
//! "Show 1080p": we do as Jellyfin does.

use crate::util::parse_date;

/// What a name says about its episode
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Number {
        season: Option<i64>,
        episode: i64,
        /// The last one, where one file holds several
        end: Option<i64>,
    },
    /// A show that is named after its day: that day, and its year
    Date(i64, i64),
}

/// What one expression made of a name
struct Hit {
    season: Option<i64>,
    episode: i64,
    end: Option<i64>,
    /// The name also gave the series' name. It decides where a last episode is looked for.
    named: bool,
}

/// Where a number stands in the text: from, and to before
type At = (usize, usize);
/// One way to read the "-03" after a number: the last further episode, and where they end
type Way = (Option<At>, usize);

/// A path inside a library, such as "/Show/Season 1/01.mkv", with ASCII letters made small
struct Text {
    p: Vec<char>,
    /// Where the file's own name begins
    name: usize,
}

/// `\s` of the expressions
fn space(c: char) -> bool {
    c.is_whitespace()
}
/// `\w` of the expressions: a letter, a digit or "_"
fn word(c: char) -> bool {
    c.is_alphabetic() || c.is_ascii_digit() || c == '_'
}
/// What may stand before a number: [._ -]
fn apart(c: char) -> bool {
    matches!(c, '.' | '_' | ' ' | '-')
}
/// Jellyfin takes no season from 200 to 1927 or above 2500: those are sizes of pictures
fn season_fits(n: i64) -> bool {
    !(200..1928).contains(&n) && n <= 2500
}

impl Text {
    fn new(path: &str) -> Self {
        let p: Vec<char> = path.chars().map(|c| c.to_ascii_lowercase()).collect();
        let name = p.iter().rposition(|&c| c == '/').map_or(0, |i| i + 1);
        Text { p, name }
    }
    /// The character there; beyond the end one that fits nothing
    fn c(&self, i: usize) -> char {
        self.p.get(i).copied().unwrap_or('\0')
    }
    fn len(&self) -> usize {
        self.p.len()
    }
    /// Where the digits that begin at `i` end
    fn digits(&self, mut i: usize) -> usize {
        while self.c(i).is_ascii_digit() {
            i += 1
        }
        i
    }
    /// As above, but no more than `most` of them
    fn some_digits(&self, i: usize, most: usize) -> usize {
        self.digits(i).min(i + most)
    }
    fn number(&self, (a, b): At) -> Option<i64> {
        let digits: String = self.p.get(a..b)?.iter().collect();
        digits.parse::<i32>().ok().map(i64::from)
    }
    /// Where `word` ends, if it stands at `i`
    fn after(&self, i: usize, word: &str) -> Option<usize> {
        word.chars()
            .try_fold(i, |i, c| (self.c(i) == c).then_some(i + 1))
    }
    fn skip(&self, mut i: usize, what: impl Fn(char) -> bool) -> usize {
        while i < self.len() && what(self.p[i]) {
            i += 1
        }
        i
    }
    /// The first place in the file's own name for which `f` gives something
    fn find<T>(&self, f: impl FnMut(usize) -> Option<T>) -> Option<T> {
        (self.name..self.len()).find_map(f)
    }
    /// The hit that these numbers make, if Jellyfin would take them
    fn hit(&self, season: Option<At>, episode: At, end: Option<At>, named: bool) -> Option<Hit> {
        let season = season.and_then(|at| self.number(at));
        if season.is_some_and(|s| !season_fits(s)) {
            return None;
        }
        let episode = self.number(episode)?;
        // Not the end where it is a size such as 1080p, or lower than the first
        let end = end
            .filter(|at| !matches!(self.c(at.1), '0'..='9' | 'i' | 'p'))
            .and_then(|at| self.number(at))
            .filter(|&n| n >= episode);
        Some(Hit {
            season,
            episode,
            end,
            named,
        })
    }

    /// "S01E02", "s01.e02", "S01 [E02]"
    fn marker(&self, i: usize) -> Option<(At, At)> {
        if self.c(i) != 's' {
            return None;
        }
        let s = (i + 1, self.digits(i + 1));
        let e = self.skip(s.1, |c| apart(c) || matches!(c, '[' | ']'));
        let at = (e + 1, self.digits(e + 1));
        (s.1 > s.0 && self.c(e) == 'e' && at.1 > at.0).then_some((s, at))
    }
    fn season_and_episode(&self) -> Option<Hit> {
        let (i, (s, e)) = self.find(|i| self.marker(i).map(|m| (i, m)))?;
        self.hit(Some(s), e, None, i > self.name)
    }
    /// "Show ep01", "Show.EP_01"
    fn ep(&self) -> Option<Hit> {
        let at = self.find(|i| {
            if !apart(self.c(i)) {
                return None;
            }
            let mut j = self.after(i + 1, "ep")?;
            if self.c(j) == '_' {
                j += 1
            }
            let end = self.digits(j);
            (end > j).then_some((j, end))
        })?;
        self.hit(None, at, None, false)
    }
    /// "Show.E01.mkv"
    fn e_and_dot(&self) -> Option<Hit> {
        let at = self.find(|i| {
            let end = self.digits(i + 1);
            (self.c(i) == 'e' && end > i + 1 && self.c(end) == '.').then_some((i + 1, end))
        })?;
        self.hit(None, at, None, false)
    }
    /// A day, such as 2024-03-17 or 17.03.2024, anywhere in the path. Some(None): it looks like a
    /// day and is none, which ends the search.
    fn date(&self) -> Option<Option<Found>> {
        // Windows Media Center writes "_"
        let p: Vec<char> = self
            .p
            .iter()
            .map(|&c| if c == '_' { '-' } else { c })
            .collect();
        for (widths, year) in [([4, 2, 2], 0), ([2, 2, 4], 2)] {
            let Some((parts, same)) = (0..p.len()).find_map(|i| shaped(&p[i..], widths)) else {
                continue;
            };
            let [y, m, d] = [parts[year], parts[1], parts[2 - year]];
            let day = parse_date(&format!("{y:04}-{m:02}-{d:02}"));
            let real = same && y > 0 && (1..=12).contains(&m) && (1..=days(y, m)).contains(&d);
            return Some(day.filter(|_| real).map(|t| Found::Date(t, y)));
        }
        None
    }
    /// "Show Season 3 Episode 9", "s3 e9"
    fn words(&self) -> Option<Hit> {
        let at = |i: usize| {
            let mut j = self.after(i, "s")?;
            j = self.after(j, "eason").unwrap_or(j);
            j = self.skip(j, space);
            let s = (j, self.digits(j));
            let mut e = self.skip(s.1, space);
            if s.1 == s.0 || e == s.1 {
                return None;
            }
            e = self.after(e, "e")?;
            e = self.after(e, "pisode").unwrap_or(e);
            e = self.skip(e, space);
            let e = (e, self.digits(e));
            (e.1 > e.0).then_some((s, e))
        };
        // After a name and a space, or at the very start
        let later = (self.name + 2..self.len())
            .filter(|&i| space(self.c(i - 1)))
            .find_map(|i| at(i).map(|m| (m, true)));
        let ((s, e), named) = later.or_else(|| at(self.name).map(|m| (m, false)))?;
        self.hit(Some(s), e, None, named)
    }
    /// "Show 889", "Show 01-03": words, a space and a number
    fn words_and_number(&self) -> Option<Hit> {
        if self.after(self.name, "episode").is_some() || self.find(|i| self.marker(i)).is_some() {
            return None;
        }
        // No "x" may follow the number, so that sizes and "x264" do not count
        let last_x = self.p.iter().rposition(|&c| c == 'x').unwrap_or(0);
        let plain = |&i: &usize| word(self.c(i)) || space(self.c(i));
        let j = (self.name..self.len()).take_while(plain).find(|&j| {
            j > self.name && space(self.c(j)) && self.c(j + 1).is_ascii_digit() && last_x <= j
        })?;
        let episode = (j + 1, self.some_digits(j + 1, 4));
        let end = self.more(episode.1, 2, 4);
        self.hit(None, episode, end, true)
    }
    /// The last of any number of "-03" that begin at `i`, each of `least` to `most` digits
    fn more(&self, mut i: usize, least: usize, most: usize) -> Option<At> {
        let mut last = None;
        while self.c(i) == '-' {
            let at = (i + 1, self.some_digits(i + 1, most));
            if at.1 - at.0 < least {
                break;
            }
            last = Some(at);
            i = at.1;
        }
        last
    }
    /// "Show 1x02" with something before the 1. S is for the other forms.
    fn x_after_a_mark(&self) -> Option<Hit> {
        let (s, e) = (self.name.saturating_sub(1)..self.len()).find_map(|i| {
            if !(apart(self.c(i)) || matches!(self.c(i), '/' | '[' | '(')) {
                return None;
            }
            let s = (i + 1, self.digits(i + 1));
            let e = (s.1 + 1, self.digits(s.1 + 1));
            (s.1 > s.0 && self.c(s.1) == 'x' && e.1 > e.0).then_some((s, e))
        })?;
        // "1x02a" and "1x02.5" are no whole numbers
        let letter = matches!(self.c(e.1), 'a'..='i') && !self.c(e.1 + 1).is_ascii_digit();
        let part = self.c(e.1) == '.'
            && matches!(self.c(e.1 + 1), '1'..='9')
            && !self.c(e.1 + 2).is_ascii_digit();
        if letter || part {
            return None;
        }
        self.hit(Some(s), e, None, false)
    }
    /// "[Group] Show - 05": brackets, later a hyphen and a number
    fn brackets_then_hyphen(&self) -> Option<Hit> {
        let opens = (0..self.len()).rev().filter(|&i| self.p[i] == '[');
        let at = opens.into_iter().find_map(|i| {
            let close = (i + 1..self.len()).find(|&j| self.p[j] == ']')?;
            (close + 2..self.len()).find_map(|h| {
                let before = self.c(h - 1);
                if self.c(h) != '-' || !(before == '-' || word(before) || space(before)) {
                    return None;
                }
                let n = self.skip(h + 1, |c| space(c) || c == '_');
                let end = self.digits(n);
                (end > n).then_some((n, end))
            })
        })?;
        self.hit(None, at, None, true)
    }
    /// "Show - 101 [720p].mkv": the number is the last thing but brackets
    fn hyphen_then_number(&self) -> Option<Hit> {
        let blank = |c: char| space(c) || c == '_';
        let at = self.find(|i| {
            let h = self.skip(i, blank);
            if i == self.name || h == i || self.c(h) != '-' {
                return None;
            }
            let n = self.skip(h + 1, blank);
            let end = self.digits(n);
            (n > h + 1 && end > n && self.only_brackets(end)).then_some((n, end))
        })?;
        self.hit(None, at, None, true)
    }
    /// Whether nothing but brackets and the file's ending follows from `i`
    fn only_brackets(&self, i: usize) -> bool {
        let rest = &self.p[i..];
        let dot = rest.iter().rposition(|&c| c == '.');
        let ending = dot.filter(|&d| d + 1 < rest.len() && rest[d + 1..].iter().all(|&c| word(c)));
        let fits = |r: &[char]| {
            let text: String = r.iter().collect();
            let t = text.trim_matches(|c: char| space(c) || c == '_');
            let (open, round) = (t.starts_with('['), t.starts_with('('));
            let (shut, closed) = (t.ends_with(']'), t.ends_with(')'));
            t.is_empty()
                || (open && (shut || closed && t.contains("](")))
                || (round && (closed || shut && t.contains(")[")))
        };
        fits(rest) || ending.is_some_and(|d| fits(&rest[..d]))
    }
    /// "show_102.mp4", "Show.102.mkv": season 1, episode 2
    fn all_in_one_number(&self) -> Option<Hit> {
        let mark = |c: char| apart(c) || c == '/';
        for start in (0..self.len()).filter(|&i| mark(self.c(i))) {
            // The series' name does not begin with a long number, and holds no "/" or "_"
            if self.digits(start + 1) - (start + 1) >= 3 {
                continue;
            }
            let stop = (start + 1..self.len())
                .find(|&i| matches!(self.p[i], '/' | '_'))
                .unwrap_or(self.len());
            let found = (start + 1..=stop).rev().find_map(|k| {
                let end = self.digits(k + 1);
                if !mark(self.c(k)) || k + 1 < self.name || end < k + 4 {
                    return None;
                }
                let letter = matches!(self.c(end), 'a'..='i') && apart(self.c(end + 1));
                let part = self.c(end) == '.'
                    && matches!(self.c(end + 1), '1'..='9')
                    && apart(self.c(end + 2));
                (letter || part || apart(self.c(end))).then_some((k + 1, end, letter || part))
            });
            if let Some((a, b, suffix)) = found {
                // With a suffix the episode is no whole number, and the expression fails
                return if suffix {
                    None
                } else {
                    self.hit(Some((a, b - 2)), (b - 2, b), None, true)
                };
            }
        }
        None
    }
    /// "Show Part 2", "Show.pt.1"
    fn part(&self) -> Option<Hit> {
        let at = (self.name.saturating_sub(1)..self.len()).find_map(|i| {
            if !(apart(self.c(i)) || self.c(i) == '/') {
                return None;
            }
            let j = self
                .after(i + 1, "part")
                .or_else(|| self.after(i + 1, "pt"))?;
            let n = j + 1;
            let roman = self.skip(n, |c| matches!(c, 'i' | 'v' | 'x'));
            let end = if roman > n { roman } else { self.digits(n) };
            (apart(self.c(j)) && end > n && apart(self.c(end))).then_some((n, end))
        })?;
        // Roman numbers are not read, so the search goes on
        self.hit(None, at, None, false)
    }
    /// "Episode 16", "Episode 16-17"
    fn episode_word(&self) -> Option<Hit> {
        let at = self.find(|i| {
            let j = self.after(i, "episode ")?;
            let end = self.digits(j);
            (end > j).then_some((j, end))
        })?;
        let last = (at.1 + 1, self.digits(at.1 + 1));
        let end = (self.c(at.1) == '-' && last.1 > last.0).then_some(last);
        self.hit(None, at, end, false)
    }
    /// The season and episode of "1x02" or "s1x02" at `i`, with a season of one to four digits
    fn x_at(&self, i: usize) -> Option<(At, At)> {
        let a = if self.c(i) == 's' { i + 1 } else { i };
        let s = (a, self.digits(a));
        let e = (s.1 + 1, self.digits(s.1 + 1));
        ((1..=4).contains(&(s.1 - s.0)) && self.c(s.1) == 'x' && e.1 > e.0).then_some((s, e))
    }
    /// "1x02" or "S01x02" at the start of the name
    fn x_at_the_start(&self) -> Option<Hit> {
        let a = self.name + usize::from(self.c(self.name) == 's');
        let s = (a, self.digits(a));
        let e = (s.1 + 1, self.digits(s.1 + 1));
        if s.1 == s.0 || self.c(s.1) != 'x' || e.1 == e.0 {
            return None;
        }
        self.hit(Some(s), e, None, false)
    }
    /// "S01xE02" at the start of the name
    fn x_e_at_the_start(&self) -> Option<Hit> {
        let a = self.after(self.name, "s")?;
        let s = (a, self.digits(a));
        let mut j = s.1;
        if matches!(self.c(j), 'x' | ',') {
            j += 1
        }
        let e = (j + 1, self.digits(j + 1));
        if s.1 == s.0 || self.c(j) != 'e' || e.1 == e.0 {
            return None;
        }
        self.hit(Some(s), e, None, false)
    }
    /// "Show1x02": the first such in the name
    fn x_anywhere(&self) -> Option<Hit> {
        let (i, (s, e)) = self.find(|i| self.x_at(i).map(|m| (i, m)))?;
        self.hit(Some(s), e, None, i > self.name)
    }
    /// "s01e02", "s01xe02", "s01.e02" at `i`, with a season of one to four digits
    fn s_x_e_at(&self, i: usize) -> Option<(At, At)> {
        let a = self.after(i, "s")?;
        let s = (a, self.digits(a));
        let mut j = s.1;
        if matches!(self.c(j), 'x' | '.') {
            j += 1
        }
        let e = (j + 1, self.digits(j + 1));
        ((1..=4).contains(&(s.1 - s.0)) && self.c(j) == 'e' && e.1 > e.0).then_some((s, e))
    }
    /// The last such in the name
    fn s_x_e_anywhere(&self) -> Option<Hit> {
        let mut places = (self.name..self.len()).rev();
        let (i, (s, e)) = places.find_map(|i| self.s_x_e_at(i).map(|m| (i, m)))?;
        self.hit(Some(s), e, None, i > self.name)
    }
    /// "01.mkv", "01-03.mkv": the name is nothing but the number
    fn number_alone(&self) -> Option<Hit> {
        let first = (self.name, self.digits(self.name));
        let (mut dot, mut end) = (first.1, None);
        while self.c(dot) == '-' && self.c(dot + 1).is_ascii_digit() {
            end = Some((dot + 1, self.digits(dot + 1)));
            dot = self.digits(dot + 1);
        }
        let ending = self.c(dot) == '.' && dot + 1 < self.len();
        if first.1 == first.0 || !ending || !self.p[dot + 1..].iter().all(|&c| word(c)) {
            return None;
        }
        self.hit(None, first, end, false)
    }
    /// "1-12 Title", and the same anywhere in the path: season 1, episode 12
    fn two_numbers(&self) -> Option<Hit> {
        let (s, e) = (0..self.len()).find_map(|i| {
            let s = (i, self.digits(i));
            let e = (s.1 + 1, self.digits(s.1 + 1));
            (s.1 > s.0 && self.c(s.1) == '-' && e.1 > e.0).then_some((s, e))
        })?;
        self.hit(Some(s), e, None, false)
    }
    /// The number of one to three digits that the name begins with, and then every way to read
    /// the "-03" that follow it: how many of them count as further episodes, the most first. Each
    /// is the last of those, and where they end.
    fn leading(&self) -> Option<(At, Vec<Way>)> {
        let first = (self.name, self.digits(self.name));
        if !(1..=3).contains(&(first.1 - first.0)) {
            return None;
        }
        let mut ways = vec![(None, first.1)];
        let mut i = first.1;
        while self.c(i) == '-' {
            let at = (i + 1, self.some_digits(i + 1, 3));
            if at.1 - at.0 < 2 {
                break;
            }
            ways.push((Some(at), at.1));
            i = at.1;
        }
        ways.reverse();
        Some((first, ways))
    }
    /// "01 - Title", "01-Title"
    fn number_hyphen_title(&self) -> Option<Hit> {
        let (first, ways) = self.leading()?;
        let hyphen = |i: usize| self.c(i + usize::from(space(self.c(i)))) == '-';
        let (end, _) = ways.into_iter().find(|&(_, after)| hyphen(after))?;
        self.hit(None, first, end, false)
    }
    /// "01.Title.mkv"
    fn number_dot_title(&self) -> Option<Hit> {
        let (first, ways) = self.leading()?;
        let dot = |i: usize| self.c(i) == '.' && i + 1 < self.len();
        let (end, _) = ways.into_iter().find(|&(_, after)| dot(after))?;
        self.hit(None, first, end, false)
    }
    /// "Show - 01 Title": the last " - " with a number
    fn hyphen_number_title(&self) -> Option<Hit> {
        let mut places = (self.name..self.len()).rev();
        let at = places.find_map(|i| {
            let n = self.after(i, " - ")?;
            let end = self.some_digits(n, 3);
            (end > n).then_some((n, end))
        })?;
        self.hit(None, at, self.more(at.1, 2, 3), false)
    }
    /// "Season 2/16 Title": the season from the folder, the number from the start of the name
    fn season_folder_and_number(&self) -> Option<Hit> {
        let folder = self.name.checked_sub(1)?;
        let mut start = folder;
        while start > 0 && self.p[start - 1].is_ascii_digit() {
            start -= 1
        }
        let word = start.checked_sub(7)?;
        let season = self.after(word, "season")?;
        let episode = (self.name, self.some_digits(self.name, 3));
        if start == folder || !matches!(self.c(season), '.' | '_' | ' ') || episode.1 == episode.0 {
            return None;
        }
        self.hit(Some((start, folder)), episode, None, false)
    }
    /// "[Group] Show [04]": a number alone in brackets, with something before it
    fn number_in_brackets(&self) -> Option<Hit> {
        let at = (1..self.len()).find_map(|i| {
            let end = self.digits(i + 1);
            let alone = self.c(i) == '[' && self.c(end) == ']' && end > i + 1;
            (alone && self.c(i - 1) != '[').then_some((i + 1, end))
        })?;
        self.hit(None, at, None, true)
    }

    /// The last episode in the forms for several, "1x02-03", "1x02x03", "1x02 - 1x03" and
    /// "s01e02-e03": Jellyfin's MultipleEpisodeExpressions
    fn several(&self, episode: i64) -> Option<i64> {
        let fits = |h: Option<Hit>| h.and_then(|h| h.end).filter(|&n| n >= episode);
        // The ways in which one more may be written after "1x02"
        let x_forms: [fn(&Text, usize) -> Option<At>; 4] = [
            |t, i| t.numbered(t.hyphen(i)?, "ex"),
            |t, i| t.numbered(t.hyphen(i)?, "xe"),
            |t, i| t.letter(t.hyphen(i).unwrap_or(i), "xe"),
            |t, i| t.marked(i, "xe"),
        ];
        let after = |m: Option<(At, At)>, next| {
            let (season, first) = m?;
            let (from, to) = (first.0, first.1.min(first.0 + 3));
            let last = self.last_of(to, next)?;
            self.hit(Some(season), (from, to), Some(last), false)
        };
        let at_start = self.x_at(self.name);
        let anywhere = self.find(|i| self.x_at(i));
        let x = [at_start, anywhere]
            .into_iter()
            .find_map(|m| x_forms.iter().find_map(|&f| fits(after(m, f))));
        // With S and E it is the last place in the name that counts
        x.or_else(|| {
            let s_forms: [fn(&Text, usize) -> Option<At>; 2] = [
                |t, i| t.letter(t.hyphen(i).unwrap_or(i), "xe"),
                |t, i| t.marked(i, "x"),
            ];
            s_forms.iter().find_map(|&f| {
                let mut places = (self.name..self.len()).rev();
                fits(places.find_map(|i| after(self.s_x_e_at(i), f)))
            })
        })
    }
    /// The last of the numbers that follow one another from `i`, each found by `next`
    fn last_of(&self, mut i: usize, next: fn(&Text, usize) -> Option<At>) -> Option<At> {
        let mut last = None;
        while let Some(at) = next(self, i) {
            (last, i) = (Some(at), at.1);
        }
        last
    }
    /// After "-" or " - "
    fn hyphen(&self, i: usize) -> Option<usize> {
        self.after(i, "-").or_else(|| self.after(i, " - "))
    }
    /// "1x03": a season, one of `letters`, or "x" and "e", and a number of up to three digits
    fn numbered(&self, i: usize, letters: &str) -> Option<At> {
        let s = self.some_digits(i, 4);
        let n = if letters == "xe" {
            self.after(s, "xe")?
        } else {
            letters.contains(self.c(s)).then_some(s + 1)?
        };
        let end = self.some_digits(n, 3);
        (s > i && end > n).then_some((n, end))
    }
    /// "x03", "e03": one of `letters` and a number
    fn letter(&self, i: usize, letters: &str) -> Option<At> {
        let end = self.some_digits(i + 1, 3);
        (letters.contains(self.c(i)) && end > i + 1).then_some((i + 1, end))
    }
    /// "-03", "-e03", "-xe03": a hyphen, maybe one of `first`, maybe "e", and a number
    fn marked(&self, i: usize, first: &str) -> Option<At> {
        let mut j = self.after(i, "-")?;
        if first.contains(self.c(j)) {
            j += 1
        }
        if self.c(j) == 'e' {
            j += 1
        }
        let end = self.some_digits(j, 3);
        (end > j).then_some((j, end))
    }

    /// The last episode of a file that holds several, as EpisodePathParser.FillAdditional
    fn last_episode(&self, hit: &Hit) -> Option<i64> {
        // Where the name gave no series name, these forms are asked first
        let first: [fn(&Text) -> Option<Hit>; 6] = [
            Text::words_and_number,
            Text::episode_word,
            Text::number_alone,
            Text::number_hyphen_title,
            Text::number_dot_title,
            Text::hyphen_number_title,
        ];
        let first = first.iter().filter(|_| !hit.named);
        first
            .filter_map(|f| f(self).and_then(|h| h.end))
            .find(|&n| n >= hit.episode)
            .or_else(|| self.several(hit.episode))
    }
}

/// Numbers of these widths with one of "." "-" " " between them, at the start of `p`. The second
/// says whether both are the same, as a day needs.
fn shaped(p: &[char], widths: [usize; 3]) -> Option<([i64; 3], bool)> {
    let (mut at, mut parts, mut between) = (0, [0; 3], ['.'; 2]);
    for (n, width) in widths.into_iter().enumerate() {
        if n > 0 {
            between[n - 1] = *p.get(at).filter(|c| matches!(c, '.' | '-' | ' '))?;
            at += 1;
        }
        let digits = p.get(at..at + width)?;
        parts[n] = digits
            .iter()
            .try_fold(0, |v, c| Some(v * 10 + i64::from(c.to_digit(10)?)))?;
        at += width;
    }
    Some((parts, between[0] == between[1]))
}

fn days(year: i64, month: i64) -> i64 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// What the name of an episode's file says, if anything. `path` goes from the library's folder to
/// the file, as "/Show/Season 1/01.mkv": folders above the library say nothing about an episode.
pub fn read(path: &str) -> Option<Found> {
    let t = Text::new(path);
    let before: [fn(&Text) -> Option<Hit>; 3] =
        [Text::season_and_episode, Text::ep, Text::e_and_dot];
    let after: [fn(&Text) -> Option<Hit>; 17] = [
        Text::words,
        Text::words_and_number,
        Text::x_after_a_mark,
        Text::brackets_then_hyphen,
        Text::hyphen_then_number,
        Text::all_in_one_number,
        Text::part,
        Text::episode_word,
        Text::x_at_the_start,
        Text::x_e_at_the_start,
        Text::x_anywhere,
        Text::s_x_e_anywhere,
        Text::number_alone,
        Text::two_numbers,
        Text::number_hyphen_title,
        Text::number_dot_title,
        Text::hyphen_number_title,
    ];
    let last: [fn(&Text) -> Option<Hit>; 2] =
        [Text::season_folder_and_number, Text::number_in_brackets];
    let hit = match before.iter().find_map(|f| f(&t)) {
        Some(hit) => hit,
        None => {
            if let Some(date) = t.date() {
                return date;
            }
            after.iter().chain(&last).find_map(|f| f(&t))?
        }
    };
    Some(Found::Number {
        season: hit.season,
        episode: hit.episode,
        end: hit.end.or_else(|| t.last_episode(&hit)),
    })
}
