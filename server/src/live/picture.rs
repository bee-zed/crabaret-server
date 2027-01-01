//! The side of converting while somebody watches where FFmpeg converts the picture too, on a
//! computer or in Docker, where no phone's chip is there to do it. The film gets the size that the
//! phone's way would give it, and its pieces go to the cache, under the group of this film in this
//! quality: they stay when the viewer leaves, so a second viewing does not convert them again. A run
//! of FFmpeg (running.rs) covers only what is missing.
//!
//! Unlike the phone's pieces, the sound is inside the picture's: one row of pieces, as when only the
//! sound is converted. Picture and sound then always agree where one run's pieces meet another's.
use super::{piece_length, sound_of, take_place, Live, Maker, No};
use crate::{
    addon,
    cache::{
        transcode::{self, Quality, Track},
        PieceName, Viewer,
    },
    ffmpeg,
    library::*,
    prepare, probe, running, speeds,
    util::*,
    App,
};
use std::{sync::Arc, time::Instant};

/// Who makes these pieces, in the cache's key
const MAKER: &str = "ffmpeg x264";
/// A run is started for a piece that is missing this far ahead of the viewer: it takes a few
/// seconds until it gives its first
const SOON: usize = 4;

/// What is kept about FFmpeg's work for one viewer
pub(super) struct Picture {
    /// The film's name, and what its picture is, for the log
    name: String,
    what: String,
    pub(super) film: Arc<running::Film>,
    run: Option<running::Run>,
    /// The open group of this film and quality: its pieces come from here
    pub(super) viewer: Viewer,
    /// The film has no picture from this piece on, though it says it is longer: nothing is kept of
    /// those, and they are answered with nothing
    empty_from: Option<usize>,
}
impl Picture {
    pub(super) fn run_over(&self) -> bool {
        self.run.as_ref().is_none_or(|run| !run.progress().running)
    }
    /// Why the present run failed, if it did
    pub(super) fn failed(&self) -> Option<String> {
        self.run.as_ref().and_then(|run| run.progress().failed)
    }
    /// The viewer has asked for this piece
    pub(super) fn viewer_at(&self, n: usize) {
        if let Some(run) = &self.run {
            run.viewer_at(n)
        }
    }
    /// Whether piece `n` is one that has nothing in it
    pub(super) fn empty(&self, n: usize) -> bool {
        let now = self.run.as_ref().and_then(|run| run.progress().empty_from);
        now.into_iter().chain(self.empty_from).any(|from| n >= from)
    }
}

/// The names of a piece and of the start piece. Picture and sound come together, as "v".
pub(super) fn piece(n: usize) -> PieceName {
    transcode::piece(Track::Picture, n)
}
pub(super) fn start() -> PieceName {
    transcode::start(Track::Picture)
}

/// The FFmpeg that converts pictures here, if there is one
pub(super) fn found(app: &App) -> Option<Arc<addon::Found>> {
    app.converter.found().filter(|f| f.pictures.is_ok())
}

/// Whether FFmpeg can convert this film's picture, as far as the film's kind goes
pub(super) fn suits(found: &addon::Found, i: &Item) -> Result<(u32, u32, u64), No> {
    if !["mkv", "mp4", "mov"].contains(&i.probe.container.as_str()) {
        return Err(No::Never("only MKV and MP4 files can be converted".into()));
    }
    let video = i.probe.tracks.iter().find(|t| t.kind == "Video");
    let video = video.ok_or(No::Never("it has no picture".into()))?;
    // 10 bit is fine: x264 gets 8. HDR films come out pale, as nothing maps their colours, and the
    // probe does not yet read what would tell them apart.
    let (width, height, bits) =
        prepare::fit_with(i, i64::MAX, true).map_err(|e| No::Never(e.into()))?;
    let codec = video.codec.to_uppercase();
    if !["h264", "hevc"].contains(&video.codec.as_str()) {
        return Err(No::Never(
            format!(
                "it can only convert the sound of such a film: pictures are converted from \
                H.264 and HEVC, not {codec}"
            )
            .into(),
        ));
    }
    if !found.reads(&video.codec) {
        return Err(No::Never(
            format!("the FFmpeg on this computer cannot read its {codec} picture").into(),
        ));
    }
    Ok((width, height, bits))
}

/// The size for a connection that manages `most` bits a second, as the phone's way gives it, unless
/// this computer is too slow for it: then the next smaller one that it is not too slow for. The
/// smallest is given even when it is too slow, as there is nothing below it.
fn fit(app: &App, found: &addon::Found, i: &Item, most: i64) -> Result<(u32, u32, u64), No> {
    let mut most = most;
    let now = speeds::now_in_seconds();
    loop {
        let (width, height, bits) =
            prepare::fit_with(i, most, true).map_err(|e| No::Never(e.into()))?;
        let size = speeds::size_of(width, height);
        if size == 360 || !app.speeds.too_slow(&found.identity, size, now) {
            return Ok((width, height, bits));
        }
        // What `prepare::fit` takes for the next smaller size
        most = if size == 720 { 2_900_000 } else { 1_500_000 };
    }
}

/// Takes a place for a film whose picture FFmpeg converts. `sound`: the track's place among all the
/// film's tracks; `most`: bits a second the viewer's connection manages; `at`: where the film
/// starts, in ticks.
// Each of these is a separate thing the player asked for, as in `live::open`
#[allow(clippy::too_many_arguments)]
pub(super) fn open(
    app: &Arc<App>,
    i: &Item,
    token: &str,
    device: &str,
    ticket: &str,
    sound: Option<usize>,
    most: i64,
    at: i64,
) -> Result<String, No> {
    let found = found(app).ok_or(No::Never("the converter is not there".into()))?;
    suits(&found, i)?;
    let (width, height, bits) = fit(app, &found, i, most)?;
    let video = i.probe.tracks.iter().find(|t| t.kind == "Video");
    let video = video.ok_or(No::Never("it has no picture".into()))?;
    let (ordinal, rate) = match sound {
        None => (None, 0),
        Some(n) => {
            // The film's own index is read now: on a thread that may wait for the disk
            let (ordinal, rate) = tokio::task::block_in_place(|| sound_of(&found, i, n))?;
            (Some(ordinal), rate)
        }
    };
    let seconds = i.probe.seconds;
    let piece_seconds = piece_length(video.fps);
    // A very short last piece could be empty, because lengths in files are not exact
    let count = ((seconds - 1.0) / piece_seconds).ceil().max(1.0) as usize;
    let starts: Vec<f64> = (0..count).map(|n| n as f64 * piece_seconds).collect();
    let from = ((at.max(0) as f64 / TICKS as f64 / piece_seconds) as usize).min(count - 1);
    let form = transcode::form(
        &i.id,
        &Quality {
            maker: MAKER.into(),
            width,
            height,
            bit_rate: bits.try_into().unwrap_or(u32::MAX),
            codec: "h264".into(),
            piece_length: piece_seconds,
            sound,
            settings: ffmpeg::PICTURE_SETTINGS,
        },
    );
    // Reads the film and waits for the cache: on a thread that may wait
    let (viewer, container) = tokio::task::block_in_place(|| {
        let container = if probe::is_mkv(&i.path) {
            ffmpeg::Container::Matroska
        } else {
            ffmpeg::Container::Mp4
        };
        Ok((app.cache.open(&form, &i.path)?, container))
    })
    .map_err(|e: String| No::Never(e.into()))?;
    let film = running::Film {
        program: found.program.clone(),
        input: i.path.clone(),
        container,
        sound: ordinal,
        video: video.codec.clone(),
        cuts: starts.clone(),
        out: running::Out::Cache(running::ToCache {
            writer: viewer.writer(),
            width,
            height,
            bit_rate: bits.try_into().unwrap_or(u32::MAX),
            sound_rate: rate,
            speeds: app.speeds.clone(),
            ffmpeg: found.identity.clone(),
        }),
        stall: running::STALL,
    };
    let picture = Picture {
        name: i.name.clone(),
        what: format!(
            "{} {}x{} to h264 {width}x{height}",
            video.codec, video.width, video.height
        ),
        film: Arc::new(film),
        run: None,
        viewer,
        empty_from: None,
    };
    take_place(
        app,
        Live {
            ticket: ticket.into(),
            film: i.id.clone(),
            token: token.into(),
            device: device.into(),
            maker: Maker::Picture(Box::new(picture)),
            job: serde_json::Value::Null,
            starts,
            seconds,
            // The last piece may be up to a second longer than the others
            target: (piece_seconds + 1.0).ceil() as u64,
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
    )
}

impl Live {
    fn picture(&self) -> Option<&Picture> {
        match &self.maker {
            Maker::Picture(p) => Some(p),
            _ => None,
        }
    }
    /// Whether FFmpeg need not make this piece: it is there, or has nothing in it, or the present run
    /// has handed it over and the cache has not taken it in yet
    fn pictured(&self, n: usize) -> bool {
        let Some(p) = self.picture() else {
            return false;
        };
        // Asked first: a piece that is taken in meanwhile is then seen by `has`
        let behind = p.viewer.behind();
        p.viewer.has(&piece(n)) || p.empty(n) || behind && self.handed(n)
    }
    /// Whether the present run has handed this piece over
    fn handed(&self, n: usize) -> bool {
        let run = self.picture().and_then(|p| p.run.as_ref());
        run.is_some_and(|run| self.from <= n && n < run.progress().next)
    }
    /// Whether the present run handed this piece over, and it is gone again: it could not be stored
    /// and was dropped from memory, or the cache was emptied
    pub(super) fn gone_from_the_picture(&self, n: usize) -> bool {
        self.handed(n) && !self.pictured(n)
    }
    /// Makes sure that FFmpeg's piece `n` of a converted picture is on its way, or there
    pub(super) fn want_of_picture(&mut self, n: usize) {
        let Some(p) = self.picture() else { return };
        let now = p.run.as_ref().map(|run| {
            run.viewer_at(n);
            run.progress()
        });
        let empty = now.as_ref().and_then(|now| now.empty_from);
        let soon = (n + SOON).min(self.count() - 1);
        let missing = (n..=soon).find(|k| !self.pictured(*k));
        let coming = |k: usize| {
            now.as_ref().is_some_and(|now| {
                now.running && self.from <= k && now.next <= k && k <= now.next + 3 && k < now.end
            })
        };
        let begin = missing.filter(|k| !coming(*k));
        if let Maker::Picture(p) = &mut self.maker {
            p.empty_from = p.empty_from.into_iter().chain(empty).min();
        }
        let Some(k) = begin else { return };
        let why = match &now {
            None if k == n => "a viewer starts here",
            None => "the next part is not in the cache",
            Some(_) if k < self.from => "the viewer went back",
            Some(now) if k < now.next => "a piece is gone again",
            Some(now) if now.running => "the viewer jumped ahead",
            Some(_) => "the next part is not in the cache",
        };
        self.run_from(k, n, why);
    }
    /// Starts FFmpeg at piece `first`, for a viewer at piece `at`
    fn run_from(&mut self, first: usize, at: usize, why: &str) {
        let start = self.starts[first] as u64;
        let Maker::Picture(p) = &mut self.maker else {
            return;
        };
        // The old one is gone before the new one begins
        drop(p.run.take());
        log(format!(
            "converting {} while it is watched, {}, from {}:{:02}: {why}",
            p.name,
            p.what,
            start / 60,
            start % 60
        ));
        p.run = Some(running::Run::start(p.film.clone(), first, at));
        self.from = first;
    }
    /// The player asks for the start piece, and the cache does not have it
    pub(super) fn want_picture_start(&mut self) {
        let Some(p) = self.picture() else { return };
        if let Some(bytes) = p.run.as_ref().and_then(|run| run.start_piece()) {
            p.viewer.writer().put(start(), bytes);
        } else if !p.viewer.behind() && p.run_over() {
            // Only a run can give it
            let at = self.at;
            self.run_from(at, at, "the start piece is wanted");
        }
    }
}
