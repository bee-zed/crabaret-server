//! FFmpeg at work on the film that somebody watches. A run starts at the piece that is wanted and
//! makes it and those after it. It waits while it is far enough ahead of the viewer, simply by not
//! reading what FFmpeg writes, and it is killed when nobody needs it any more.
//!
//! Where only the sound is converted, the pieces are as large as the film's and go into a folder of
//! this viewer's (`Out::Folder`). Where the picture is converted too, they are small and go to the
//! cache, which keeps them for the next viewing (`Out::Cache`); the run then stops before a piece
//! that is there already.
use crate::{
    cache::{
        transcode::{self, Track},
        Writer,
    },
    ffmpeg, platform,
    util::*,
};
use std::{
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdout, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Condvar, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// A run waits when the pieces made beyond the one the viewer asked for last last this long, or
/// take this much space. It always makes a few, however large they are.
const AHEAD_SECONDS: f64 = 60.0;
const AHEAD_BYTES: u64 = 200 << 20;
const AHEAD_LEAST: usize = 2;
/// The most pieces of converted picture that one run makes, half an hour of a film: the places for
/// their key pictures are all written into its command, which a system takes only so long
const MOST_IN_A_RUN: usize = 600;
/// The most the pieces of one film take on the disk. What the viewer is furthest from goes first.
pub const KEPT: u64 = 400 << 20;
/// An FFmpeg that gives nothing for this long, while somebody reads it, is stuck
pub const STALL: Duration = Duration::from_secs(30);
/// Tells the parts that different runs write apart
static RUNS: AtomicU64 = AtomicU64::new(1);

/// What every run over one watched film has in common
pub struct Film {
    pub program: PathBuf,
    pub input: PathBuf,
    pub container: ffmpeg::Container,
    /// Which sound, counting the sound tracks only, from 0. None for a film without sound.
    pub sound: Option<usize>,
    /// The picture's codec, as the probe names it
    pub video: String,
    /// Where the pieces start: at the film's own keyframes where the picture is copied (see
    /// `keyframes::cuts`), all of one length where it is converted
    pub cuts: Vec<f64>,
    /// Where the pieces go, and what only that way needs
    pub out: Out,
    pub stall: Duration,
}

/// Where a run's pieces go
pub enum Out {
    /// The picture is copied. Keyframes: all of the film's, where a run can begin.
    Folder { dir: PathBuf, keyframes: Vec<f64> },
    /// The picture is converted
    Cache(ToCache),
}
pub struct ToCache {
    /// Puts the pieces into the group of this film in this quality
    pub writer: Writer,
    pub width: u32,
    pub height: u32,
    /// Picture bits a second
    pub bit_rate: u32,
    /// The sound's samples a second, or 0
    pub sound_rate: u32,
}

struct State {
    /// The run is no longer wanted
    stop: bool,
    /// The piece being made now
    next: usize,
    /// The run makes pieces up to this one, which is there already or past the film's end
    end: usize,
    /// The start piece, once FFmpeg has written it: handed to the cache again when it lost it
    start: Option<Vec<u8>>,
    /// The film turned out to have no picture from this piece on, though it says it is longer
    empty_from: Option<usize>,
    /// The piece the viewer asked for last
    at: usize,
    child: Option<Child>,
    /// When something was read last; None while the run is not reading
    reading: Option<Instant>,
    /// Set when the run is over: how it went
    end_of_run: Option<Result<(), String>>,
}
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// What is said in the log, before the reason, when the run fails
    cannot: &'static str,
}
impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Kills an FFmpeg that is not needed any more, and waits until it is gone
    fn end_child(&self) {
        if let Some(mut child) = self.lock().child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    /// The run is over. Only the first word about it counts, and none once it was stopped.
    fn over(&self, how: Result<(), String>) {
        let mut state = self.lock();
        if !state.stop && state.end_of_run.is_none() {
            if let Err(why) = &how {
                log(format!("{}: {why}", self.cannot))
            }
            // After a failure FFmpeg may still be there
            if let Some(mut child) = state.child.take().filter(|_| how.is_err()) {
                let _ = child.kill();
                let _ = child.wait();
            }
            state.end_of_run = Some(how);
        }
        self.changed.notify_all();
    }
}

/// How a run is getting on
pub struct Progress {
    /// The piece it is making
    pub next: usize,
    /// It stops before this one
    pub end: usize,
    pub running: bool,
    pub failed: Option<String>,
    /// See `State::empty_from`
    pub empty_from: Option<usize>,
}

/// One run. Dropping it kills FFmpeg and waits until it is gone.
pub struct Run {
    shared: Arc<Shared>,
}
impl Drop for Run {
    fn drop(&mut self) {
        let mut state = self.shared.lock();
        state.stop = true;
        if let Some(mut child) = state.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.shared.changed.notify_all();
    }
}
impl Run {
    /// Starts at piece `first`, for a viewer at piece `at`
    pub fn start(film: Arc<Film>, first: usize, at: usize) -> Run {
        let count = film.cuts.len();
        let end = match &film.out {
            Out::Folder { .. } => count,
            // Up to the next piece that is there already
            Out::Cache(to) => {
                let limit = count.min(first + MOST_IN_A_RUN);
                (first + 1..limit)
                    .find(|n| to.writer.has(&piece(*n)))
                    .unwrap_or(limit)
            }
        };
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                stop: false,
                next: first,
                end,
                start: None,
                empty_from: None,
                at,
                child: None,
                reading: Some(Instant::now()),
                end_of_run: None,
            }),
            changed: Condvar::new(),
            cannot: match film.out {
                Out::Folder { .. } => "cannot convert the sound of the film",
                Out::Cache(_) => "cannot convert while it is watched",
            },
        });
        let run = Run {
            shared: shared.clone(),
        };
        let cut = film.cuts[first];
        let picture = match &film.out {
            Out::Folder { .. } => None,
            Out::Cache(to) => Some(ffmpeg::Picture {
                width: to.width,
                height: to.height,
                bit_rate: to.bit_rate,
                // A key picture at every piece's start, also the one after the last that is wanted
                keys: film.cuts[first.max(1)..count.min(end + 1)].to_vec(),
            }),
        };
        let start = match &film.out {
            _ if first == 0 => 0.0,
            Out::Folder { keyframes, .. } => {
                let previous = keyframes.iter().rev().find(|k| **k < cut - 0.002);
                ffmpeg::start_for(previous.copied(), cut)
            }
            Out::Cache(to) => ffmpeg::start_of_picture(cut, to.sound_rate),
        };
        let spawned = ffmpeg::command(&film.program)
            .args(ffmpeg::arguments(&ffmpeg::Job {
                input: &film.input,
                container: film.container,
                start,
                sound: film.sound,
                video: &film.video,
                picture: picture.as_ref(),
            }))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                shared.over(Err(format!("FFmpeg cannot be started: {e}")));
                return run;
            }
        };
        platform::lower_priority(&child);
        let out = child.stdout.take().expect("asked for above");
        let errors = last_line(child.stderr.take().expect("asked for above"));
        shared.lock().child = Some(child);
        watch_for_a_stall(shared.clone(), film.stall);
        let number = RUNS.fetch_add(1, Ordering::Relaxed);
        std::thread::spawn(move || {
            let how = make(&shared, &film, first, number, out, errors);
            shared.over(how);
        });
        run
    }
    /// The start piece, if this run has made it
    pub fn start_piece(&self) -> Option<Vec<u8>> {
        self.shared.lock().start.clone()
    }
    /// The viewer has asked for this piece
    pub fn viewer_at(&self, at: usize) {
        self.shared.lock().at = at;
        self.shared.changed.notify_all();
    }
    pub fn progress(&self) -> Progress {
        let state = self.shared.lock();
        Progress {
            next: state.next,
            end: state.end,
            running: state.end_of_run.is_none(),
            failed: state.end_of_run.as_ref().and_then(|end| end.clone().err()),
            empty_from: state.empty_from,
        }
    }
}

/// Reads what FFmpeg complains about, so that it is never held up, and keeps the last of it
fn last_line(errors: ChildStderr) -> mpsc::Receiver<String> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut errors = BufReader::new(errors);
        let (mut line, mut last) = (vec![], String::new());
        // A line without end is taken in parts, so that memory stays small
        while matches!(errors.by_ref().take(4096).read_until(b'\n', &mut line), Ok(n) if n > 0) {
            let said = String::from_utf8_lossy(&line);
            if !said.trim().is_empty() {
                last = said.trim().chars().take(200).collect();
            }
            line.clear();
        }
        let _ = send.send(last);
    });
    receive
}

/// Kills an FFmpeg that has given nothing for too long while it was read
fn watch_for_a_stall(shared: Arc<Shared>, stall: Duration) {
    std::thread::spawn(move || {
        let mut state = shared.lock();
        while !state.stop && state.end_of_run.is_none() {
            if state.reading.is_some_and(|since| since.elapsed() > stall) {
                state.end_of_run = Some(Err("FFmpeg has stopped giving anything".into()));
                log(format!(
                    "{}: FFmpeg has stopped giving anything",
                    shared.cannot
                ));
                if let Some(child) = &mut state.child {
                    let _ = child.kill();
                }
            }
            let pause = (stall / 4).min(Duration::from_secs(1));
            state = shared
                .changed
                .wait_timeout(state, pause)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    });
}

/// FFmpeg's output, noting each time that something arrives
struct Stamped<'a> {
    out: ChildStdout,
    shared: &'a Shared,
}
impl Read for Stamped<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let n = self.out.read(buffer)?;
        self.shared.lock().reading = Some(Instant::now());
        Ok(n)
    }
}

/// Why the output could not be made into pieces
enum Broke {
    /// What FFmpeg wrote, or that it stopped writing
    Output(io::Error),
    /// The disk
    Writing(io::Error),
}
impl From<io::Error> for Broke {
    fn from(e: io::Error) -> Broke {
        Broke::Output(e)
    }
}

/// The work of a run, on a thread of its own
fn make(
    shared: &Shared,
    film: &Film,
    first: usize,
    number: u64,
    out: ChildStdout,
    errors: mpsc::Receiver<String>,
) -> Result<(), String> {
    let output = Stamped { out, shared };
    let taken = match &film.out {
        Out::Folder { dir, .. } => take_apart(shared, film, dir, first, number, output),
        Out::Cache(to) => take_apart_for_the_cache(shared, film, to, first, output),
    };
    let pieces = match taken {
        Ok(Some(pieces)) => pieces,
        // Stopped: nothing to tell
        Ok(None) => return Ok(()),
        // FFmpeg is still at it, and would only complain that nobody reads it
        Err(Broke::Writing(e)) => return Err(cannot_write(e)),
        // What FFmpeg said explains more than what was wrong with what it wrote
        Err(Broke::Output(e)) => {
            let how = end_of(shared, errors);
            return Err(how.err().unwrap_or_else(|| e.to_string()));
        }
    };
    // Only an FFmpeg that says it reached the end has made the last piece whole
    end_of(shared, errors)?;
    // The film's very last piece may have nothing in it: a film that says it is a little longer
    // than its picture is
    let only_the_last = matches!(film.out, Out::Cache(_)) && first + 1 == film.cuts.len();
    if !pieces.reached() && !only_the_last {
        return Err("FFmpeg made nothing of the part that was asked for".into());
    }
    match &film.out {
        Out::Folder { dir, .. } => {
            for (n, bytes) in pieces.finish() {
                keep(shared, dir, number, n, &bytes).map_err(cannot_write)?;
            }
        }
        Out::Cache(to) => {
            for (n, bytes) in pieces.finish() {
                if bytes.is_empty() {
                    shared.lock().empty_from.get_or_insert(n);
                } else {
                    to.writer.put(piece(n), bytes);
                }
                shared.lock().next = n + 1;
            }
        }
    }
    Ok(())
}

fn cannot_write(e: io::Error) -> String {
    format!("a piece cannot be written: {e}")
}

/// Waits for FFmpeg to end, after its output has, and says why it failed if it did
fn end_of(shared: &Shared, errors: mpsc::Receiver<String>) -> Result<(), String> {
    // It may be on its way out still. A broken one that stays is killed by the watch for a stall.
    let status = loop {
        {
            let mut state = shared.lock();
            let Some(child) = &mut state.child else {
                return Ok(());
            };
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(e) => return Err(format!("FFmpeg is lost: {e}")),
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    if status.success() {
        return Ok(());
    }
    let said = errors
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    Err(if said.is_empty() {
        format!("FFmpeg failed: {status}")
    } else {
        format!("FFmpeg failed: {said}")
    })
}

/// Reads the output to its end, writing each piece as it is complete. Gives back what is gathered of
/// the last ones, or None when the run was stopped.
fn take_apart(
    shared: &Shared,
    film: &Film,
    dir: &Path,
    first: usize,
    number: u64,
    out: Stamped,
) -> Result<Option<ffmpeg::Pieces>, Broke> {
    let (start, mut fragments) = ffmpeg::Splitter::new(out)?;
    std::fs::create_dir_all(dir).map_err(Broke::Writing)?;
    if !put(shared, dir, number, "v-start.mp4", &start).map_err(Broke::Writing)? {
        return Ok(None);
    }
    let mut pieces = ffmpeg::Pieces::new(film.cuts.clone(), first);
    while let Some(fragment) = fragments.next()? {
        for (n, bytes) in pieces.add(fragment)? {
            if !keep(shared, dir, number, n, &bytes).map_err(Broke::Writing)? {
                return Ok(None);
            }
            if !wait_while_far_ahead(shared, film, dir, n + 1) {
                return Ok(None);
            }
        }
    }
    Ok(Some(pieces))
}

/// The same for a picture that is converted: the pieces go to the cache, which never makes a run
/// wait or fail. FFmpeg writes one fragment for each piece, handed over as soon as it is there. The
/// run ends by itself when the next piece is there already.
fn take_apart_for_the_cache(
    shared: &Shared,
    film: &Film,
    to: &ToCache,
    first: usize,
    out: Stamped,
) -> Result<Option<ffmpeg::Pieces>, Broke> {
    let (start, mut fragments) = ffmpeg::Splitter::new(out)?;
    let start_name = transcode::start(Track::Picture);
    to.writer.put(start_name.clone(), start.clone());
    shared.lock().start = Some(start.clone());
    let mut pieces = ffmpeg::Pieces::new(film.cuts.clone(), first).exact();
    let mut speed = Speed::default();
    while let Some(fragment) = fragments.next()? {
        let mut done = pieces.add(fragment)?;
        done.extend(pieces.hand_over());
        for (n, bytes) in done {
            // The cache may have been emptied meanwhile; its pieces are of no use without this
            if !to.writer.has(&start_name) {
                to.writer.put(start_name.clone(), start.clone());
            }
            let seconds = film.cuts.get(n + 1).map(|next| next - film.cuts[n]);
            speed.made(seconds.unwrap_or(0.0));
            to.writer.put(piece(n), bytes);
            let end = {
                let mut state = shared.lock();
                state.next = n + 1;
                state.at >= state.end || n + 1 >= state.end
            };
            // Also when somebody else has made the next one meanwhile
            if end && n + 1 < film.cuts.len() || to.writer.has(&piece(n + 1)) {
                speed.say();
                shared.end_child();
                return Ok(None);
            }
            match wait_while_far_ahead_of_the_cache(shared, film, n + 1) {
                Wait::Not => {}
                Wait::Waited => speed.waited(),
                Wait::Stop => {
                    speed.say();
                    shared.end_child();
                    return Ok(None);
                }
            }
        }
    }
    speed.say();
    Ok(Some(pieces))
}

/// How fast a run goes: seconds of film made for each second of work. The first piece is not
/// counted, as FFmpeg's start and seek are in it, nor one that was partly made while the run waited.
#[derive(Default)]
struct Speed {
    last: Option<Instant>,
    film: f64,
    work: f64,
    pieces: usize,
}
impl Speed {
    fn made(&mut self, seconds: f64) {
        self.pieces += 1;
        if let Some(last) = self.last.replace(Instant::now()) {
            self.film += seconds;
            self.work += last.elapsed().as_secs_f64();
        }
    }
    fn waited(&mut self) {
        self.last = None;
    }
    fn say(&self) {
        let pieces = self.pieces;
        if self.work > 0.0 {
            let times = self.film / self.work;
            log(format!(
                "converted while watched: {pieces} pieces, {times:.1} times as fast as they play"
            ));
        } else if pieces > 0 {
            log(format!("converted while watched: {pieces} pieces"));
        }
    }
}

fn piece(n: usize) -> crate::cache::PieceName {
    transcode::piece(Track::Picture, n)
}

fn name(n: usize) -> String {
    format!("v-{n:05}.m4s")
}

/// Writes a file of the film's folder, whole or not at all, and not after the run was stopped
fn put(shared: &Shared, dir: &Path, number: u64, name: &str, bytes: &[u8]) -> io::Result<bool> {
    let part = dir.join(format!("{name}.{number}.part"));
    let written = std::fs::write(&part, bytes);
    // Held while the file gets its name: once `drop` has returned, nothing appears any more
    let state = shared.lock();
    if state.stop || written.is_err() {
        let _ = std::fs::remove_file(&part);
        return written.map(|()| false);
    }
    platform::replace(&part, &dir.join(name))?;
    Ok(true)
}

/// Writes one piece, notes that the next one is being made, and makes room
fn keep(shared: &Shared, dir: &Path, number: u64, n: usize, bytes: &[u8]) -> io::Result<bool> {
    // Nothing is read while the disk is written to: a slow one is not FFmpeg's stall
    shared.lock().reading = None;
    if !put(shared, dir, number, &name(n), bytes)? {
        return Ok(false);
    }
    let at = {
        let mut state = shared.lock();
        state.next = n + 1;
        state.reading = Some(Instant::now());
        state.at
    };
    for old in too_many(&sizes(dir), at, n, KEPT) {
        let _ = std::fs::remove_file(dir.join(name(old)));
    }
    Ok(true)
}

/// The pieces in the folder and what each takes
fn sizes(dir: &Path) -> Vec<(usize, u64)> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    all.filter_map(|file| {
        let n = file.file_name().to_str()?.strip_prefix("v-")?.to_string();
        let n = n.strip_suffix(".m4s")?.parse().ok()?;
        Some((n, file.metadata().ok()?.len()))
    })
    .collect()
}

/// Which pieces to delete so that all take at most `most`: first those behind the viewer, the
/// furthest first, then those far ahead that an earlier run left. Never those from the viewer's
/// piece to the one just made.
fn too_many(pieces: &[(usize, u64)], at: usize, made: usize, most: u64) -> Vec<usize> {
    let mut total: u64 = pieces.iter().map(|p| p.1).sum();
    let mut behind: Vec<_> = pieces.iter().filter(|p| p.0 < at.min(made)).collect();
    behind.sort_by_key(|p| p.0);
    let mut ahead: Vec<_> = pieces.iter().filter(|p| p.0 > at.max(made)).collect();
    ahead.sort_by_key(|p| std::cmp::Reverse(p.0));
    let mut gone = vec![];
    for (n, size) in behind.into_iter().chain(ahead) {
        if total <= most {
            break;
        }
        total -= size;
        gone.push(*n);
    }
    gone
}

/// Whether enough is made: `next` is the piece about to be made, `at` the one the viewer asked for
fn far_enough(cuts: &[f64], pieces: &[(usize, u64)], at: usize, next: usize) -> bool {
    if next <= at + AHEAD_LEAST || next >= cuts.len() {
        return false;
    }
    let seconds = cuts[next] - cuts[at + 1];
    let bytes: u64 = pieces
        .iter()
        .filter(|p| p.0 > at && p.0 < next)
        .map(|p| p.1)
        .sum();
    seconds >= AHEAD_SECONDS || bytes >= AHEAD_BYTES
}

/// Returns once more is wanted, or false when the run is stopped. Meanwhile nothing is read, so
/// FFmpeg waits too.
fn wait_while_far_ahead(shared: &Shared, film: &Film, dir: &Path, next: usize) -> bool {
    let made = sizes(dir);
    let mut state = shared.lock();
    while !state.stop && far_enough(&film.cuts, &made, state.at, next) {
        state.reading = None;
        state = shared
            .changed
            .wait(state)
            .unwrap_or_else(|e| e.into_inner());
    }
    state.reading = Some(Instant::now());
    !state.stop && state.end_of_run.is_none()
}

enum Wait {
    Not,
    Waited,
    /// The run is not wanted any more
    Stop,
}

/// The same for pieces that go to the cache, by their length alone: they are small. The viewer may
/// also have gone past where the run ends, into pieces that were there: then it is not wanted.
fn wait_while_far_ahead_of_the_cache(shared: &Shared, film: &Film, next: usize) -> Wait {
    let mut waited = Wait::Not;
    let mut state = shared.lock();
    while !state.stop && state.at < state.end && far_enough(&film.cuts, &[], state.at, next) {
        waited = Wait::Waited;
        state.reading = None;
        state = shared
            .changed
            .wait(state)
            .unwrap_or_else(|e| e.into_inner());
    }
    state.reading = Some(Instant::now());
    if state.stop || state.end_of_run.is_some() || state.at >= state.end {
        Wait::Stop
    } else {
        waited
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn far_enough_ahead() {
        // Pieces of 6 s and 1 MB: enough at 60 s beyond the one asked for
        let cuts: Vec<f64> = (0..100).map(|n| f64::from(n) * 6.0).collect();
        let small: Vec<(usize, u64)> = (0..100).map(|n| (n, 1 << 20)).collect();
        assert!(!far_enough(&cuts, &small, 0, 10));
        assert!(far_enough(&cuts, &small, 0, 11));
        assert!(!far_enough(&cuts, &small, 5, 11));
        // Behind the viewer, as after a seek ahead: go on
        assert!(!far_enough(&cuts, &small, 50, 11));
        // Large pieces: enough at 200 MB, but never before two are made
        let large: Vec<(usize, u64)> = (0..100).map(|n| (n, 90 << 20)).collect();
        assert!(!far_enough(&cuts, &large, 0, 3));
        assert!(far_enough(&cuts, &large, 0, 4));
        let huge: Vec<(usize, u64)> = (0..100).map(|n| (n, 300 << 20)).collect();
        assert!(!far_enough(&cuts, &huge, 0, 2));
        assert!(far_enough(&cuts, &huge, 0, 3));
        // Nothing to wait for at the end of the film
        assert!(!far_enough(&cuts, &large, 0, 100));
    }

    #[test]
    fn what_goes_first() {
        let all: Vec<(usize, u64)> = [0, 1, 2, 10, 11, 12, 40, 41].map(|n| (n, 10)).into();
        assert_eq!(too_many(&all, 11, 12, 80), [] as [usize; 0]);
        assert_eq!(too_many(&all, 11, 12, 60), [0, 1]);
        assert_eq!(too_many(&all, 11, 12, 30), [0, 1, 2, 10, 41]);
        // Never what lies from the viewer to the piece just made
        assert_eq!(too_many(&all, 11, 12, 0), [0, 1, 2, 10, 41, 40]);
        // A viewer ahead of the run, which is still on its way to them
        assert_eq!(too_many(&all, 12, 10, 0), [0, 1, 2, 41, 40]);
    }

    /// A film whose "FFmpeg" is a script
    #[cfg(unix)]
    fn film(script: &str, stall: Duration) -> (Arc<Film>, PathBuf) {
        let folder = std::env::temp_dir().join(format!("running-{}", random_hex(6)));
        std::fs::create_dir_all(&folder).unwrap();
        let program = folder.join("ffmpeg");
        // Written by another process, as in the tests of addon.rs
        let mut writer = std::process::Command::new("/bin/sh")
            .args(["-c", "cat > \"$0\" && chmod 700 \"$0\""])
            .arg(&program)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let script = format!("#!/bin/sh\n{script}\n");
        io::Write::write_all(&mut writer.stdin.take().unwrap(), script.as_bytes()).unwrap();
        assert!(writer.wait().unwrap().success());
        let film = Film {
            program,
            input: folder.join("film.mkv"),
            container: ffmpeg::Container::Matroska,
            sound: Some(0),
            video: "h264".into(),
            cuts: vec![0.0, 6.0],
            out: Out::Folder {
                dir: folder.join("pieces"),
                keyframes: vec![0.0, 6.0],
            },
            stall,
        };
        (Arc::new(film), folder)
    }
    #[cfg(unix)]
    fn ended(run: &Run) -> Option<String> {
        let began = Instant::now();
        while run.progress().running {
            assert!(began.elapsed() < Duration::from_secs(10), "the run goes on");
            std::thread::sleep(Duration::from_millis(10));
        }
        run.progress().failed
    }

    #[cfg(unix)]
    #[test]
    fn a_run_that_goes_wrong_says_so() {
        for (script, why) in [
            (
                "echo 'no such luck' >&2; exit 1",
                "FFmpeg failed: no such luck",
            ),
            ("true", "the output does not start as an MP4 file"),
            ("exec sleep 30", "FFmpeg has stopped giving anything"),
        ] {
            let (film, folder) = film(script, Duration::from_millis(500));
            let run = Run::start(film, 0, 0);
            assert_eq!(ended(&run).as_deref(), Some(why), "{script}");
            drop(run);
            let _ = std::fs::remove_dir_all(folder);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_piece_that_cannot_be_written_is_the_reason_given() {
        let (film, folder) = film("cat \"$0.mp4\"; exec sleep 30", STALL);
        std::fs::write(
            film.program.with_extension("mp4"),
            crate::ffmpeg::tests::start_piece(),
        )
        .unwrap();
        // Where the folder for the pieces should be, there is a file
        let Out::Folder { dir, .. } = &film.out else {
            unreachable!()
        };
        std::fs::write(dir, "in the way").unwrap();
        let run = Run::start(film.clone(), 0, 0);
        let why = ended(&run).unwrap();
        assert!(why.starts_with("a piece cannot be written"), "{why}");
        drop(run);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[cfg(unix)]
    #[test]
    fn a_dropped_run_leaves_no_process() {
        let (film, folder) = film("echo $$ > \"$0.pid\"; exec sleep 30", STALL);
        let run = Run::start(film.clone(), 0, 0);
        let note = film.program.with_extension("pid");
        let began = Instant::now();
        let pid = loop {
            match std::fs::read_to_string(&note)
                .ok()
                .and_then(|p| p.trim().parse::<u32>().ok())
            {
                Some(pid) => break pid,
                None => assert!(began.elapsed() < Duration::from_secs(10)),
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        drop(run);
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
        let _ = std::fs::remove_dir_all(folder);
    }
}
