//! Converting a film while somebody watches it, for players that cannot play it as it is. The phone
//! app does the converting (see docs/modules.md, "live"); this side promises the whole film as a
//! row of pieces, and asks for them as the player does. One viewer at a time: an old phone's chip
//! has no room for more.
use crate::{library::*, prepare, util::*, App};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

/// Pieces made beyond the one the player asked for last. Players ask about 30 seconds ahead of what
/// is shown.
const AHEAD: usize = 8;
/// Kept on the device, about ten minutes. What was watched longest ago goes first.
const KEEP: usize = 200;
const SPARE: u64 = 400 << 20;
/// Players give up after ten seconds without an answer
const PATIENCE: Duration = Duration::from_millis(9_000);
/// Without a request for this long the viewer has gone, unless their app still says that the film
/// is open
const GONE: Duration = Duration::from_secs(75);
static RUN: AtomicU64 = AtomicU64::new(1);
const LOST: Duration = Duration::from_secs(30);

/// Who makes the pieces
enum Maker {
    /// The phone app, which asks what is wanted: see `work` and `ended`
    Phone,
}

pub struct Live {
    pub ticket: String,
    film: String,
    /// the viewer's sign-in and device
    token: String,
    device: String,
    dir: PathBuf,
    maker: Maker,
    job: Value,
    /// Where each piece starts, in seconds of the film, and how long the film is
    starts: Vec<f64>,
    seconds: f64,
    /// Whole seconds that no piece is longer than, for the playlist
    target: u64,
    /// Whether the sound comes in pieces of its own, beside the picture's
    sound: bool,
    /// The present run: its number, its first piece, and whether the phone is still at it
    run: u64,
    from: usize,
    busy: bool,
    begun: Instant,
    /// The piece asked for last, and up to where pieces are wanted
    at: usize,
    until: usize,
    seen: Instant,
    wrong: Option<String>,
}
pub fn dir(app: &App) -> PathBuf {
    app.dir.join("watching")
}
/// For the program that runs this one: there is something new to ask for
fn ring() {
    signal("live")
}

/// Pictures a second, as exact as the usual film speeds are. Pieces hold whole pictures, so that
/// key pictures fall on their edges.
fn piece_length(fps: f64) -> f64 {
    let whole = fps.round().max(1.0);
    let fps = if fps <= 0.0 {
        25.0
    } else if (fps - whole * 1000.0 / 1001.0).abs() < 0.004 {
        whole * 1000.0 / 1001.0
    } else if (fps - whole).abs() < 0.004 {
        whole
    } else {
        fps
    };
    (fps * 3.0).round().max(1.0) / fps
}
/// The playlist of one kind of piece, 'v' or 'a'
fn playlist(kind: char, starts: &[f64], seconds: f64, target: u64) -> String {
    let mut o = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{target}\n\
        #EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n\
        #EXT-X-MAP:URI=\"{kind}-start.mp4\"\n"
    );
    for (n, start) in starts.iter().enumerate() {
        let long = starts.get(n + 1).unwrap_or(&seconds) - start;
        o += &format!("#EXTINF:{long:.6},\n{}\n", Live::name(kind, n))
    }
    o + "#EXT-X-ENDLIST\n"
}
impl Live {
    fn name(kind: char, n: usize) -> String {
        format!("{kind}-{n:05}.m4s")
    }
    fn has(&self, kind: char, n: usize) -> bool {
        self.dir.join(Self::name(kind, n)).is_file()
    }
    /// How many pieces the film has
    fn count(&self) -> usize {
        self.starts.len()
    }
    /// For the maker: what is wanted has changed
    fn poke(&mut self) {
        match self.maker {
            Maker::Phone => ring(),
        }
    }
    /// The place is given up: the maker stops, and the pieces go
    fn over(mut self) {
        self.poke();
        clear(self.dir)
    }
    /// Makes sure that piece `n` is on its way
    fn want(&mut self, kind: char, n: usize) {
        self.seen = Instant::now();
        self.at = n;
        let until = (n + AHEAD).min(self.count() - 1);
        if self.has(kind, n) {
            // Go on early enough that the viewer does not notice, but not for every single piece
            if !self.busy {
                if let Some(next) = (n..=(n + AHEAD / 2).min(self.count() - 1))
                    .find(|k| !self.has('v', *k) || self.sound && !self.has('a', *k))
                {
                    self.begin(next, until);
                    return;
                }
            }
        } else {
            // A run that has made nothing for so long is lost, whatever became of its report
            if self.busy && self.begun.elapsed() > LOST && !self.has('v', self.from) {
                self.busy = false
            }
            let head = (self.from..self.count())
                .find(|k| !self.has(kind, *k))
                .unwrap_or(self.count());
            // It is coming. The other kind may ask for the piece before the first one: that is a
            // new beginning too.
            if !(self.busy && self.from <= n && n <= head + 3) {
                self.begin(n, until);
                return;
            }
        }
        if until != self.until {
            self.until = until;
            if self.busy {
                self.poke()
            }
        }
    }
    fn begin(&mut self, n: usize, until: usize) {
        // Never the same number twice, also not for another film
        self.run = RUN.fetch_add(1, Ordering::Relaxed);
        self.from = n;
        self.until = until;
        self.busy = true;
        self.begun = Instant::now();
        self.poke();
    }
    fn trim(&self) {
        let mut all: Vec<(usize, PathBuf)> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                Some((
                    e.file_name()
                        .to_str()?
                        .strip_prefix("v-")?
                        .strip_suffix(".m4s")?
                        .parse()
                        .ok()?,
                    e.path(),
                ))
            })
            .collect();
        if all.len() <= KEEP {
            return;
        }
        all.sort_by_key(|a| std::cmp::Reverse(a.0.abs_diff(self.at)));
        for (n, p) in all.iter().take(all.len() - KEEP) {
            let _ = std::fs::remove_file(p);
            let _ = std::fs::remove_file(self.dir.join(Self::name('a', *n)));
        }
    }
    fn list(&self, kind: char) -> String {
        playlist(kind, &self.starts, self.seconds, self.target)
    }
    fn main(&self) -> String {
        let (bits, w, h) = (
            self.job["videoBitsPerSecond"].as_u64().unwrap_or(0) + 128_000,
            &self.job["width"],
            &self.job["height"],
        );
        let sound = if self.sound {
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"sound\",NAME=\"Sound\",DEFAULT=YES,\
            AUTOSELECT=YES,CHANNELS=\"2\",URI=\"a.m3u8\"\n"
        } else {
            ""
        };
        let codecs_end = if self.sound {
            ",mp4a.40.2\",AUDIO=\"sound\""
        } else {
            "\""
        };
        format!(
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n{sound}\
            #EXT-X-STREAM-INF:BANDWIDTH={},AVERAGE-BANDWIDTH={bits},RESOLUTION={w}x{h},\
            CODECS=\"avc1.640028{}\nv.m3u8\n",
            bits * 14 / 10,
            codecs_end
        )
    }
}

/// Whether films can be converted now: something that has the chip must run this program, and the
/// owner must allow it
pub fn able(app: &App) -> bool {
    app.control.is_some() && app.config().convert_live
}
/// Whether this film can be converted, as far as is known before trying
pub fn can(app: &App, i: &Item) -> bool {
    able(app) && !app.unfit.lock().unwrap().contains_key(&i.id) && prepare::fit(i, i64::MAX).is_ok()
}
/// Why the place is taken, seen from this viewer; or free
fn taken(app: &App, l: &Live, token: &str, device: &str) -> bool {
    if l.token == token || l.device == device {
        return false;
    }
    l.seen.elapsed() < GONE
        || app
            .live
            .read()
            .unwrap()
            .get(&l.token)
            .and_then(|v| v.playing.as_ref().map(|p| (v.reported, p)))
            .is_some_and(|(at, p)| {
                // Apps that play say so every few seconds; a film on pause may be quiet for a while
                let most = if p["IsPaused"] == true {
                    crate::PAUSED
                } else {
                    GONE.as_secs() as i64 * TICKS
                };
                now() - at < most
                    && p["ItemId"].as_str().and_then(norm_id).as_ref() == Some(&l.film)
            })
}
/// `Never` says why, as the end of the sentence "the server cannot convert it: ..."
pub enum No {
    Never(std::borrow::Cow<'static, str>),
    Busy,
}
/// One sound of a film that cannot be converted, while another one may be
fn with_sound(film: &str, n: usize) -> String {
    format!("{film} {n}")
}
/// Takes the place for this film. `most`: bits a second the viewer's connection manages. `at`:
/// where the film starts, in ticks.
// Each of these is a separate thing the player asked for. A struct made only to carry them would be
// one more place to read.
#[allow(clippy::too_many_arguments)]
pub fn open(
    app: &Arc<App>,
    i: &Item,
    token: &str,
    device: &str,
    ticket: &str,
    sound: Option<usize>,
    most: i64,
    at: i64,
) -> Result<String, No> {
    if !able(app) {
        return Err(No::Never(
            if app.control.is_some() {
                "converting while watching is turned off in Settings"
            } else {
                "it only converts in the Crabaret Server app for Android"
            }
            .into(),
        ));
    }
    {
        let unfit = app.unfit.lock().unwrap();
        if let Some(why) = unfit
            .get(&i.id)
            .or_else(|| unfit.get(&with_sound(&i.id, sound?)))
        {
            return Err(No::Never(why.clone().into()));
        }
    }
    let (width, height, bits) = prepare::fit(i, most).map_err(|e| No::Never(e.into()))?;
    let seconds = i.probe.seconds;
    let v = i
        .probe
        .tracks
        .iter()
        .find(|t| t.kind == "Video")
        .ok_or(No::Never("it has no picture".into()))?;
    let audio = match sound {
        None => Value::Null,
        Some(n) => {
            i.probe
                .tracks
                .get(n)
                .ok_or(No::Never("the chosen sound is missing".into()))?;
            prepare::sound(i, n).ok_or(No::Never("this kind of sound is not known".into()))?
        }
    };
    if prepare::free(&app.dir) < SPARE {
        log("no space to convert a film while it is watched");
        return Err(No::Never(
            "the phone that runs the server has too little free space".into(),
        ));
    }
    let piece = piece_length(v.fps);
    // A very short last piece could be empty, because lengths in files are not exact
    let count = ((seconds - 1.0) / piece).ceil().max(1.0) as usize;
    let starts: Vec<f64> = (0..count).map(|n| n as f64 * piece).collect();
    let from = ((at.max(0) as f64 / TICKS as f64 / piece) as usize).min(count - 1);
    let d = dir(app).join(ticket);
    if d.to_str().is_none() {
        return Err(No::Never(
            "the name of the server's own folder is not readable text".into(),
        ));
    }
    let mut place = app.watching.lock().unwrap();
    if place.as_ref().is_some_and(|l| taken(app, l, token, device)) {
        return Err(No::Busy);
    }
    let old = place.replace(Live {
        ticket: ticket.into(),
        film: i.id.clone(),
        token: token.into(),
        device: device.into(),
        dir: d.clone(),
        maker: Maker::Phone,
        starts,
        seconds,
        // The last piece may be up to a second longer than the others
        target: (piece + 1.0).ceil() as u64,
        sound: sound.is_some(),
        run: 0,
        from,
        busy: false,
        begun: Instant::now(),
        at: from,
        until: from,
        seen: Instant::now(),
        wrong: None,
        job: {
            let mut j = json!({
                "name": i.name,
                "input": i.path,
                "output": d,
                "seconds": seconds,
                "count": count,
                "pieceSeconds": piece,
                "fps": if v.fps > 0.0 { v.fps } else { 25.0 },
                "width": width,
                "height": height,
                "videoBitsPerSecond": bits,
            });
            if !audio.is_null() {
                j["audio"] = audio
            }
            j
        },
    });
    drop(place);
    if let Some(o) = old {
        o.over()
    }
    log(format!(
        "converting {} while it is watched, {width}x{height}",
        i.name
    ));
    // Frees the place when the viewer is gone without a word, and at once when their sign-in
    // ends: signed out, signed in again on the same device, or signed out by an administrator
    let (a, t) = (app.clone(), ticket.to_string());
    let mut ended = app.store.ended.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(20)) => {}
                _ = ended.changed() => {}
            }
            let Some(over) = a
                .watching
                .lock()
                .unwrap()
                .as_ref()
                .filter(|l| l.ticket == t)
                .map(|l| a.store.session(&l.token).is_none() || !taken(&a, l, "", ""))
            else {
                break;
            };
            if over {
                close(&a, |l| l.ticket == t);
                break;
            }
        }
    });
    // Apps read the number of the session from here, and give the place back with it
    Ok(format!(
        "/Videos/{}/live/{ticket}/main.m3u8?PlaySessionId={ticket}",
        dashed(&i.id)
    ))
}
fn clear(d: PathBuf) {
    // The phone may still be writing its last piece
    std::thread::spawn(move || {
        for ms in [0, 3000] {
            std::thread::sleep(Duration::from_millis(ms));
            let _ = std::fs::remove_dir_all(&d);
        }
    });
}
/// Gives the place back if `which` says so
pub fn close(app: &App, which: impl Fn(&Live) -> bool) {
    let mut place = app.watching.lock().unwrap();
    if place.as_ref().is_some_and(which) {
        let l = place.take();
        drop(place);
        if let Some(l) = l {
            l.over()
        }
    }
}
/// The viewer's app has stopped playing
pub fn stopped(app: &App, token: &str, film: &str) {
    close(app, |l| l.token == token && l.film == film)
}

pub enum Answer {
    List(String),
    File(PathBuf),
    Missing,
    Late,
    Broken,
}
/// A list or a piece. Waits for a piece that is being made.
pub async fn get(app: &Arc<App>, ticket: &str, name: &str) -> Answer {
    let began = Instant::now();
    let part = name
        .strip_suffix(".m4s")
        .and_then(|n| n.split_once('-'))
        .and_then(|(k, n)| {
            Some((
                k.chars().next().filter(|_| k == "v" || k == "a")?,
                n.parse::<usize>().ok()?,
            ))
        });
    let mut first = true;
    loop {
        {
            let mut place = app.watching.lock().unwrap();
            let Some(l) = place.as_mut().filter(|l| l.ticket == ticket) else {
                return Answer::Missing;
            };
            if l.wrong.is_some() {
                return Answer::Broken;
            }
            l.seen = Instant::now();
            match name {
                // The phone gets to work while the player still reads the lists
                "main.m3u8" => {
                    let from = l.from;
                    l.want('v', from);
                    return Answer::List(l.main());
                }
                "v.m3u8" => return Answer::List(l.list('v')),
                "a.m3u8" if l.sound => return Answer::List(l.list('a')),
                "v-start.mp4" | "a-start.mp4" => {
                    let p = l.dir.join(name);
                    if p.is_file() {
                        return Answer::File(p);
                    }
                    if !l.busy {
                        let at = l.at;
                        l.want('v', at)
                    }
                }
                _ => {
                    let Some((k, n)) = part.filter(|p| {
                        p.1 < l.count() && (p.0 == 'v' || l.sound) && name == Live::name(p.0, p.1)
                    }) else {
                        return Answer::Missing;
                    };
                    // Asked once. Later only if the run has ended, so that an old request never
                    // pulls the converter back.
                    if first || !l.busy {
                        l.want(k, n)
                    }
                    if l.has(k, n) {
                        if n % 20 == 0 && k == 'v' {
                            l.trim()
                        }
                        return Answer::File(l.dir.join(name));
                    }
                }
            }
            first = false;
        }
        if began.elapsed() > PATIENCE {
            return Answer::Late;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}

/// What the phone should be doing now, or null when nobody is watching
pub fn work(app: &App) -> Value {
    let place = app.watching.lock().unwrap();
    let Some(l) = place.as_ref() else {
        return Value::Null;
    };
    let mut j = l.job.clone();
    for (k, v) in [
        ("run", json!(l.run)),
        ("from", json!(l.from)),
        ("until", json!(l.until)),
        ("busy", json!(l.busy && l.wrong.is_none())),
    ] {
        j[k] = v
    }
    j
}
/// A run is over: finished, resting, or failed
pub fn ended(app: &App, run: u64, b: &Value) {
    let mut place = app.watching.lock().unwrap();
    let Some(l) = place.as_mut().filter(|l| l.run == run) else {
        return;
    };
    l.busy = false;
    if let Some(r) = b["report"].as_str().filter(|r| !r.is_empty()) {
        log(format!("converted while watched: {r}"))
    }
    let Some(e) = b["error"].as_str() else { return };
    log(format!(
        "cannot convert while it is watched: {e}{}",
        prepare::seen(b)
    ));
    l.wrong = Some(e.into());
    // Not offered again until the next start, so that the viewer gets a clear answer instead of a
    // film that never begins
    if b["final"] == true {
        let key = l.job["audio"]["index"]
            .as_u64()
            .filter(|_| b["sound"] == true)
            .map_or(l.film.clone(), |n| with_sound(&l.film, n as usize));
        app.unfit.lock().unwrap().insert(key, e.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pieces_hold_whole_pictures() {
        assert_eq!(piece_length(24.0), 3.0);
        assert!((piece_length(23.976) - 72.0 * 1001.0 / 24000.0).abs() < 1e-9);
        assert!((piece_length(29.97) - 90.0 * 1001.0 / 30000.0).abs() < 1e-9);
        assert_eq!(piece_length(0.0), 3.0);
        assert!((piece_length(12.5) - 38.0 / 12.5).abs() < 1e-9);
    }

    /// The phone's playlists, letter for letter: pieces of one length, and the last one with what
    /// is left of the film
    #[test]
    fn the_playlist_of_equal_pieces() {
        for fps in [23.976, 25.0, 29.97, 59.94, 15.3, 12.5] {
            let piece = piece_length(fps);
            let seconds = 7200.4;
            let count = ((seconds - 1.0) / piece).ceil() as usize;
            let starts: Vec<f64> = (0..count).map(|n| n as f64 * piece).collect();
            let mut want = format!(
                "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-TARGETDURATION:{}\n\
                #EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-INDEPENDENT-SEGMENTS\n\
                #EXT-X-MAP:URI=\"v-start.mp4\"\n",
                (piece + 1.0).ceil()
            );
            for n in 0..count {
                let long = if n + 1 < count {
                    piece
                } else {
                    seconds - n as f64 * piece
                };
                want += &format!("#EXTINF:{long:.6},\nv-{n:05}.m4s\n");
            }
            want += "#EXT-X-ENDLIST\n";
            let target = (piece + 1.0).ceil() as u64;
            assert_eq!(playlist('v', &starts, seconds, target), want, "{fps}");
        }
    }
}
