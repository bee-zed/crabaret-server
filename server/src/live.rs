//! Converting a film while somebody watches it, for players that cannot play it as it is. This side
//! promises the whole film as a row of pieces, and asks for them as the player does. Who makes them
//! is one of two: the phone app, which converts picture and sound with the phone's chip (see
//! docs/modules.md, "live"), or FFmpeg, which converts only the sound (see running.rs). The phone
//! takes one viewer at a time: an old phone's chip has no room for more. FFmpeg takes a few.
mod phone;
#[cfg(test)]
mod phone_tests;
pub use phone::take;

use crate::{
    addon,
    cache::{transcode, Piece, PieceName},
    ffmpeg, keyframes,
    library::*,
    playback, prepare, probe, running,
    util::*,
    App,
};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, LazyLock,
    },
    time::{Duration, Instant},
};

/// Pieces made beyond the one the player asked for last. Players ask about 30 seconds ahead of what
/// is shown.
const AHEAD: usize = 8;
/// Players give up after ten seconds without an answer
const PATIENCE: Duration = Duration::from_millis(9_000);
/// Without a request for this long the viewer has gone, unless their app still says that the film
/// is open
const GONE: Duration = Duration::from_secs(75);
/// How many watch at once with FFmpeg. Copying a picture and converting a sound is little work.
const WITH_FFMPEG: usize = 3;
/// Free space wanted before FFmpeg begins: its pieces are the film's own size
const SPARE_FOR_FFMPEG: u64 = 600 << 20;
/// A piece is held in memory while it is made. A film whose pieces would take more than this, going
/// by its average size, is not converted: a phone-sized computer has to manage it.
const LARGEST_PIECE: f64 = (128 << 20) as f64;
/// The number of the next run. It begins with the time, so that a phone that still works on a run
/// from before the server was started again is never taken for the one that works on a new run.
static RUN: LazyLock<AtomicU64> = LazyLock::new(|| AtomicU64::new((now() / (TICKS / 1000)) as u64));
const LOST: Duration = Duration::from_secs(30);

/// Who makes the pieces
enum Maker {
    /// The phone app, which asks what is wanted and hands over the pieces: see `work`, `ended` and
    /// phone.rs
    Phone(Box<phone::Phone>),
    /// FFmpeg on this computer. No run before the first request.
    Ffmpeg {
        film: Arc<running::Film>,
        run: Option<running::Run>,
    },
}

pub struct Live {
    pub ticket: String,
    film: String,
    /// the viewer's sign-in and device
    token: String,
    device: String,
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
        match &self.maker {
            Maker::Phone(_) => self.has_cached(kind, n),
            Maker::Ffmpeg { film, .. } => film.dir.join(Self::name(kind, n)).is_file(),
        }
    }
    /// How many pieces the film has
    fn count(&self) -> usize {
        self.starts.len()
    }
    /// For the maker: what is wanted has changed
    fn poke(&mut self) {
        match &self.maker {
            Maker::Phone(_) => ring(),
            Maker::Ffmpeg { run, .. } => {
                if let Some(run) = run {
                    run.viewer_at(self.at)
                }
            }
        }
    }
    /// The place is given up: the maker stops. FFmpeg's pieces go; the phone's stay in the cache.
    fn over(mut self) {
        match self.maker {
            Maker::Phone(_) => self.poke(),
            Maker::Ffmpeg { ref film, .. } => {
                let dir = film.dir.clone();
                // FFmpeg is killed, and gone, before its pieces are deleted
                drop(self.maker);
                clear(dir)
            }
        }
    }
    /// Makes sure that piece `n` is on its way
    fn want(&mut self, kind: char, n: usize) {
        self.seen = Instant::now();
        self.at = n;
        if matches!(self.maker, Maker::Ffmpeg { .. }) {
            return self.want_of_ffmpeg(n);
        }
        self.want_of_phone(kind, n)
    }
    /// The same for FFmpeg, whose pieces are deleted again when they take too much space. It says
    /// which piece it is at, and a missing one that it is not about to make starts a new run.
    fn want_of_ffmpeg(&mut self, n: usize) {
        let Maker::Ffmpeg { run, film } = &self.maker else {
            return;
        };
        // Asked before the files are looked at: a piece written in between still counts as coming
        let now = run.as_ref().map(|run| {
            run.viewer_at(n);
            run.progress()
        });
        let running = now.as_ref().is_some_and(|now| now.running);
        let soon = (n + 3).min(self.count() - 1);
        let first = match (n..=soon).find(|k| !self.has('v', *k)) {
            Some(k) => {
                let coming =
                    now.is_some_and(|now| now.running && now.next <= k && k <= now.next + 3);
                (!coming).then_some(k)
            }
            // All there, but the start piece is wanted too
            None => (!running && !film.dir.join("v-start.mp4").is_file()).then_some(n),
        };
        let Some(first) = first else { return };
        if let Maker::Ffmpeg { film, run } = &mut self.maker {
            // The old one is gone before the new one begins
            drop(run.take());
            *run = Some(running::Run::start(film.clone(), first, n));
        }
    }
    /// Whether no run is at work
    fn idle(&self) -> bool {
        match &self.maker {
            Maker::Phone(_) => !self.busy,
            Maker::Ffmpeg { run, .. } => run.as_ref().is_none_or(|run| !run.progress().running),
        }
    }
    /// Takes note of an FFmpeg run that failed. The film is then given up, or a broken one would
    /// be started again and again.
    fn look_for_failure(&mut self) {
        if let Maker::Ffmpeg { run: Some(run), .. } = &self.maker {
            if let Some(why) = run.progress().failed {
                self.wrong = Some(why)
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
        self.plan();
        self.poke();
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
/// Whether FFmpeg may convert films' sound here now: there is one that passed, the owner allows
/// converting, and no phone is there to do the converting
pub fn sound_able(app: &App) -> bool {
    app.control.is_none() && app.config().convert_live && app.converter.found().is_some()
}
/// Why a film that needs more than FFmpeg's help, or more than is there, is not converted: the end
/// of the sentence "the server cannot convert it: ..."
fn why_not_here(app: &App) -> &'static str {
    let turned_off = "converting while watching is turned off in Settings";
    if app.control.is_some() {
        return turned_off;
    }
    if cfg!(target_os = "android") {
        return "it only converts in the Crabaret Server app for Android";
    }
    match &*app.converter.state() {
        addon::State::Ready(_) if !app.config().convert_live => turned_off,
        addon::State::Ready(_) => {
            "it can only convert the sound here, not the picture, its size or this kind of file"
        }
        addon::State::Looking => "it is still starting up: try again in a moment",
        addon::State::Failed(_) => {
            "the FFmpeg on this computer cannot be used; the server's log says why"
        }
        addon::State::Absent | addon::State::Unavailable => {
            "the converter is not installed; an administrator can add it in Settings"
        }
    }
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
        return Err(No::Never(why_not_here(app).into()));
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
    let piece = piece_length(v.fps);
    // A very short last piece could be empty, because lengths in files are not exact
    let count = ((seconds - 1.0) / piece).ceil().max(1.0) as usize;
    let starts: Vec<f64> = (0..count).map(|n| n as f64 * piece).collect();
    let from = ((at.max(0) as f64 / TICKS as f64 / piece) as usize).min(count - 1);
    let form = phone::form(&i.id, width, height, bits, piece, sound);
    // Reads the film and waits for the cache: on a thread that may wait
    let viewers = tokio::task::block_in_place(|| {
        let open = || app.cache.open(&form, &i.path);
        Ok([open()?, open()?])
    })
    .map_err(|e: String| No::Never(e.into()))?;
    let url = take_place(
        app,
        Live {
            ticket: ticket.into(),
            film: i.id.clone(),
            token: token.into(),
            device: device.into(),
            maker: Maker::Phone(Box::new(phone::Phone::new(viewers))),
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
        },
    )?;
    // Also when everything wanted is in the cache and nothing is to be made: the phone then still
    // knows that somebody watches, and converting in advance waits
    ring();
    log(format!(
        "converting {} while it is watched, {width}x{height}",
        i.name
    ));
    Ok(url)
}
/// Whether FFmpeg would convert this sound of the film for this player, as far as can be said
/// without taking the place
pub fn can_convert_sound(app: &App, i: &Item, profile: &Value, sound: usize) -> bool {
    sound_able(app)
        && playback::sound_only(i, profile, Some(sound))
        && film_for_sound(app, i, sound, PathBuf::new()).is_ok()
}
/// What FFmpeg needs to convert this sound of the film, with its pieces going to `dir`; or why it
/// cannot. `sound`: the track's place among all the film's tracks.
fn film_for_sound(app: &App, i: &Item, sound: usize, dir: PathBuf) -> Result<running::Film, No> {
    let never = |why: &'static str| No::Never(why.into());
    let found = app
        .converter
        .found()
        .ok_or(never("the converter is not there"))?;
    let track = i
        .probe
        .tracks
        .get(sound)
        .filter(|t| t.kind == "Audio")
        .ok_or(never("the chosen sound is missing"))?;
    if !found.reads(&track.codec) {
        return Err(No::Never(
            format!(
                "the FFmpeg on this computer cannot read its {}",
                playback::name_of(track)
            )
            .into(),
        ));
    }
    if !["mkv", "mp4", "mov"].contains(&i.probe.container.as_str()) {
        return Err(never("only MKV and MP4 files can be converted"));
    }
    let video = i
        .probe
        .tracks
        .iter()
        .find(|t| t.kind == "Video")
        .ok_or(never("it has no picture"))?;
    // The film's own index is read now: on a thread that may wait for the disk
    let (keyframes, ordinal, container) = tokio::task::block_in_place(|| {
        let container = if probe::is_mkv(&i.path) {
            ffmpeg::Container::Matroska
        } else {
            ffmpeg::Container::Mp4
        };
        (
            keyframes::keyframes(&i.path),
            keyframes::sound_ordinal(&i.path, track.number),
            container,
        )
    });
    let keyframes = keyframes.ok_or(never("it has no index of keyframes that can be used"))?;
    let ordinal = ordinal.ok_or(never("the chosen sound cannot be found in the file"))?;
    let seconds = i.probe.seconds;
    let cuts = keyframes::cuts(&keyframes, seconds).map_err(never)?;
    if i.size as f64 / seconds * longest_piece(&cuts, seconds) > LARGEST_PIECE {
        return Err(never(
            "its keyframes are too far apart for its size: a piece would take too much memory",
        ));
    }
    if prepare::free(&app.dir) < SPARE_FOR_FFMPEG {
        log("no space to convert a film while it is watched");
        return Err(never("the server has too little free space"));
    }
    Ok(running::Film {
        program: found.program.clone(),
        input: i.path.clone(),
        container,
        sound: ordinal,
        video: video.codec.clone(),
        keyframes,
        cuts,
        dir,
        stall: running::STALL,
    })
}
/// The longest piece of a film cut at these places, in seconds
fn longest_piece(cuts: &[f64], seconds: f64) -> f64 {
    let ends = cuts.iter().skip(1).chain([&seconds]);
    cuts.iter()
        .zip(ends)
        .map(|(a, b)| b - a)
        .fold(0.0, f64::max)
}
/// Takes the place for a film whose sound FFmpeg converts while its picture is copied. `sound`: the
/// track's place among all the film's tracks; `at`: where the film starts, in ticks.
pub fn open_for_sound(
    app: &Arc<App>,
    i: &Item,
    token: &str,
    device: &str,
    ticket: &str,
    sound: usize,
    at: i64,
) -> Result<String, No> {
    let d = dir(app).join(ticket);
    let film = film_for_sound(app, i, sound, d.clone())?;
    let (seconds, cuts) = (i.probe.seconds, film.cuts.clone());
    let at = at.max(0) as f64 / TICKS as f64;
    let from = cuts.partition_point(|cut| *cut <= at).saturating_sub(1);
    let target = longest_piece(&cuts, seconds).ceil() as u64;
    let film = Arc::new(film);
    let url = take_place(
        app,
        Live {
            ticket: ticket.into(),
            film: i.id.clone(),
            token: token.into(),
            device: device.into(),
            maker: Maker::Ffmpeg { film, run: None },
            job: Value::Null,
            starts: cuts,
            seconds,
            target,
            // Picture and sound come together, in one row of pieces
            sound: false,
            run: 0,
            from,
            busy: false,
            begun: Instant::now(),
            at: from,
            until: from,
            seen: Instant::now(),
            wrong: None,
        },
    )?;
    log(format!(
        "converting the sound of {} while it is watched",
        i.name
    ));
    Ok(url)
}
/// Puts this viewer's film in a place, unless others have them all, and says where the player finds
/// it
fn take_place(app: &Arc<App>, new: Live) -> Result<String, No> {
    let (ticket, film) = (new.ticket.clone(), new.film.clone());
    let places = match new.maker {
        Maker::Phone(_) => 1,
        Maker::Ffmpeg { .. } => WITH_FFMPEG,
    };
    let mut all = app.watching.lock().unwrap();
    // Somebody else, who is still there, keeps their place. This viewer's own earlier one, and one
    // that was left without a word, are given up.
    let keeps: Vec<bool> = all
        .iter()
        .map(|l| taken(app, l, &new.token, &new.device))
        .collect();
    let others = keeps.iter().filter(|k| **k).count();
    if others >= places {
        return Err(No::Busy);
    }
    // The others' pieces may still grow to all that they may take
    let wanted = SPARE_FOR_FFMPEG + others as u64 * running::KEPT;
    if others > 0 && prepare::free(&app.dir) < wanted {
        log("no space to convert one more film while it is watched");
        return Err(No::Never("the server has too little free space".into()));
    }
    let mut keeps = keeps.into_iter();
    let (stay, go): (Vec<Live>, Vec<Live>) = std::mem::take(&mut *all)
        .into_iter()
        .partition(|_| keeps.next() == Some(true));
    *all = stay;
    all.push(new);
    drop(all);
    go.into_iter().for_each(Live::over);
    // Frees the place when the viewer is gone without a word, and at once when their sign-in
    // ends: signed out, signed in again on the same device, or signed out by an administrator
    let (a, t) = (app.clone(), ticket.clone());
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
                .iter()
                .find(|l| l.ticket == t)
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
        dashed(&film)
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
/// Gives back every place that `which` says
pub fn close(app: &App, which: impl Fn(&Live) -> bool) {
    let mut all = app.watching.lock().unwrap();
    let (gone, stay) = std::mem::take(&mut *all)
        .into_iter()
        .partition(|l| which(l));
    *all = stay;
    drop(all);
    Vec::into_iter(gone).for_each(Live::over);
}
/// Stops whoever is watching with an FFmpeg from this folder, which is about to change
pub fn close_using(app: &App, folder: &Path) {
    close(
        app,
        |l| matches!(&l.maker, Maker::Ffmpeg { film, .. } if film.program.starts_with(folder)),
    )
}
/// The viewer's app has stopped playing
pub fn stopped(app: &App, token: &str, film: &str) {
    close(app, |l| l.token == token && l.film == film)
}

pub enum Answer {
    List(String),
    /// A file of FFmpeg's
    File(PathBuf),
    /// A piece stored in the cache, opened
    Stored(tokio::fs::File, PathBuf),
    /// A piece the cache holds in memory
    Held(Arc<Vec<u8>>),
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
        // A stored piece, opened only after the lock is let go
        let mut stored = None;
        {
            let mut all = app.watching.lock().unwrap();
            let Some(l) = all.iter_mut().find(|l| l.ticket == ticket) else {
                return Answer::Missing;
            };
            l.look_for_failure();
            if l.wrong.is_some() {
                return Answer::Broken;
            }
            l.seen = Instant::now();
            match name {
                // The phone gets to work while the player still reads the lists
                "main.m3u8" => {
                    let from = l.from;
                    l.want('v', from);
                    return Answer::List(match l.maker {
                        Maker::Phone(_) => l.main(),
                        // Picture and sound in one: the list of pieces is all there is
                        Maker::Ffmpeg { .. } => l.list('v'),
                    });
                }
                "v.m3u8" => return Answer::List(l.list('v')),
                "a.m3u8" if l.sound => return Answer::List(l.list('a')),
                "v-start.mp4" | "a-start.mp4" => match &l.maker {
                    Maker::Phone(p) => {
                        let kind = if name == "a-start.mp4" { 'a' } else { 'v' };
                        if kind == 'a' && !l.sound {
                            return Answer::Missing;
                        }
                        let asked = phone::start(kind);
                        match p.viewer(kind).get(&asked) {
                            Some(Piece::Held(bytes)) => return Answer::Held(bytes),
                            Some(Piece::File(path)) => stored = Some((path, kind, asked)),
                            None => l.want_start(kind),
                        }
                    }
                    Maker::Ffmpeg { film, .. } => {
                        let p = film.dir.join(name);
                        if p.is_file() {
                            return Answer::File(p);
                        }
                        if l.idle() {
                            let at = l.at;
                            l.want('v', at)
                        }
                    }
                },
                _ => {
                    let Some((k, n)) = part.filter(|p| {
                        p.1 < l.count() && (p.0 == 'v' || l.sound) && name == Live::name(p.0, p.1)
                    }) else {
                        return Answer::Missing;
                    };
                    // Asked once. Later only if the run has ended, so that an old request never
                    // pulls the converter back, or if the piece was made and is gone again.
                    if first || l.idle() || l.gone(k, n) {
                        l.want(k, n)
                    }
                    match &l.maker {
                        Maker::Phone(p) => {
                            // `get` also says where the viewer is: at first whether the piece is
                            // there or not, later only once it is
                            if first || l.has(k, n) {
                                let asked = transcode::piece(phone::track(k), n);
                                match p.viewer(k).get(&asked) {
                                    Some(Piece::Held(bytes)) => return Answer::Held(bytes),
                                    Some(Piece::File(path)) => stored = Some((path, k, asked)),
                                    None => {}
                                }
                            }
                        }
                        Maker::Ffmpeg { film, .. } => {
                            if l.has(k, n) {
                                return Answer::File(film.dir.join(name));
                            }
                        }
                    }
                }
            }
            first = false;
        }
        if let Some((path, kind, asked)) = stored {
            match tokio::fs::File::open(&path).await {
                Ok(file) => return Answer::Stored(file, path),
                // Gone, so the cache is told, and the piece is asked for as if it was never there
                Err(_) => {
                    lost(app, ticket, kind, &asked);
                    first = true;
                }
            }
        }
        if began.elapsed() > PATIENCE {
            return Answer::Late;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
}
/// The stored file of a piece of this track could not be opened
fn lost(app: &App, ticket: &str, kind: char, name: &PieceName) {
    let all = app.watching.lock().unwrap();
    let found = all.iter().find(|l| l.ticket == ticket);
    if let Some(Maker::Phone(p)) = found.map(|l| &l.maker) {
        p.viewer(kind).lost(name)
    }
}

/// What the phone should be doing now, or null when nobody is watching
pub fn work(app: &App) -> Value {
    let all = app.watching.lock().unwrap();
    let Some(l) = all.iter().find(|l| matches!(l.maker, Maker::Phone(_))) else {
        return Value::Null;
    };
    let mut j = l.job.clone();
    for (k, v) in [
        ("run", json!(l.run)),
        ("from", json!(l.from)),
        ("until", json!(l.until)),
        // The run stops before this piece: it is there already, or past the end
        ("end", json!(l.end())),
        ("busy", json!(l.busy && l.wrong.is_none())),
    ] {
        j[k] = v
    }
    j
}
/// A run is over: finished, resting, or failed
pub fn ended(app: &App, run: u64, b: &Value) {
    let mut all = app.watching.lock().unwrap();
    let Some(l) = all
        .iter_mut()
        .find(|l| l.run == run && matches!(l.maker, Maker::Phone(_)))
    else {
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
