//! How fast this computer converts pictures, by the size they get. A size that is converted slower
//! than the film plays makes it stall, and an old phone is too slow for 720p: the next smaller one
//! is then given. The last measure of each size is kept in a file of the data folder, for the
//! FFmpeg it was taken with. A run of FFmpeg takes its measure with a `Meter`.
use crate::{platform, util::*};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::Instant,
};

/// Below this a size is too slow: seconds of film made for each second of work. A little above 1,
/// so that there is something to spare.
const ENOUGH: f64 = 1.1;
/// A measure counts only over this much film: the first seconds say little
const LEAST_FILM: f64 = 20.0;
/// After this long a size that was too slow is tried again, in seconds: the computer may be cooler
/// or less busy
const TRY_AGAIN: i64 = 7 * 24 * 60 * 60;

/// The sizes that are measured, by their height, and the smallest box each one is: 1280x534 counts
/// as 720, and a 640x480 film as 480
pub fn size_of(width: u32, height: u32) -> u32 {
    let within = |wide, high| width.max(height) <= wide && width.min(height) <= high;
    match () {
        _ if within(640, 360) => 360,
        _ if within(854, 480) => 480,
        _ => 720,
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Measure {
    speed: f64,
    /// When it was taken, unix seconds
    at: i64,
}

/// What is written to the file
#[derive(Default, Serialize, Deserialize)]
struct Kept {
    /// Which FFmpeg the measures were taken with, see `addon::Found::identity`
    ffmpeg: String,
    sizes: BTreeMap<u32, Measure>,
}

pub struct Speeds {
    file: PathBuf,
    kept: Mutex<Kept>,
    /// How many runs are converting a picture now, not counting those that wait
    converting: AtomicUsize,
    /// Goes up each time two convert at once: a measure during which it did is not kept
    crowded: AtomicU64,
}
impl Speeds {
    pub fn new(data: &Path) -> Speeds {
        let file = data.join("picture-speeds.json");
        let kept = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Speeds {
            file,
            kept: Mutex::new(kept),
            converting: Default::default(),
            crowded: Default::default(),
        }
    }
    fn save(&self, kept: &Kept) {
        let part = self.file.with_extension("part");
        let written = serde_json::to_vec(kept)
            .map_err(std::io::Error::other)
            .and_then(|bytes| std::fs::write(&part, bytes))
            .and_then(|()| platform::replace(&part, &self.file));
        if let Err(e) = written {
            log(format!("the converter's measures cannot be kept: {e}"))
        }
    }
    /// The measures of this FFmpeg; those of another are forgotten
    fn of(&self, ffmpeg: &str) -> MutexGuard<'_, Kept> {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if kept.ffmpeg != ffmpeg {
            let had = !kept.sizes.is_empty();
            *kept = Kept {
                ffmpeg: ffmpeg.into(),
                sizes: Default::default(),
            };
            if had {
                self.save(&kept);
            }
        }
        kept
    }
    /// This FFmpeg comes into use: what another one managed says nothing about it
    pub fn using(&self, ffmpeg: &str) {
        drop(self.of(ffmpeg));
    }
    /// Notes a measure taken at the time `now`
    pub(crate) fn keep(&self, ffmpeg: &str, size: u32, speed: f64, now: i64) {
        let mut kept = self.of(ffmpeg);
        kept.sizes.insert(size, Measure { speed, at: now });
        self.save(&kept);
    }
    /// Whether this size is converted too slowly, as far as a measure of the last days says
    pub fn too_slow(&self, ffmpeg: &str, size: u32, now: i64) -> bool {
        let kept = self.of(ffmpeg);
        let measure = kept.sizes.get(&size);
        measure.is_some_and(|m| m.speed < ENOUGH && now - m.at < TRY_AGAIN)
    }
    /// For an administrator: each size's last measure, and whether it is too slow now
    pub fn list(&self, ffmpeg: &str, now: i64) -> Vec<(u32, f64, i64, bool)> {
        let sizes = self.of(ffmpeg).sizes.clone();
        sizes
            .into_iter()
            .map(|(size, m)| {
                let slow = self.too_slow(ffmpeg, size, now);
                (size, m.speed, m.at, slow)
            })
            .collect()
    }
    pub fn forget(&self) {
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        kept.sizes.clear();
        self.save(&kept);
    }
    /// For a run that begins to convert pictures of this size
    pub fn meter(self: &Arc<Speeds>, ffmpeg: &str, size: u32) -> Meter {
        let crowded = self.crowded.load(Ordering::SeqCst);
        let mut meter = Meter {
            speeds: self.clone(),
            ffmpeg: ffmpeg.into(),
            size,
            crowded,
            converting: false,
            last: None,
            film: 0.0,
            work: 0.0,
            pieces: 0,
            kept_film: 0.0,
        };
        meter.converting(true);
        meter
    }
}

/// How fast one run goes: seconds of film made for each second of work. The first piece is not
/// counted, as FFmpeg's start and seek are in it, nor one that was partly made while the run waited.
pub struct Meter {
    speeds: Arc<Speeds>,
    ffmpeg: String,
    size: u32,
    /// `Speeds::crowded` when the run began
    crowded: u64,
    converting: bool,
    last: Option<Instant>,
    film: f64,
    work: f64,
    pieces: usize,
    /// The film that the measure last written down was taken over
    kept_film: f64,
}
impl Meter {
    fn converting(&mut self, converting: bool) {
        if converting == self.converting {
            return;
        }
        self.converting = converting;
        if !converting {
            self.speeds.converting.fetch_sub(1, Ordering::SeqCst);
        } else if self.speeds.converting.fetch_add(1, Ordering::SeqCst) > 0 {
            self.speeds.crowded.fetch_add(1, Ordering::SeqCst);
        }
    }
    /// A piece of this many seconds of film is made
    pub fn made(&mut self, seconds: f64) {
        self.pieces += 1;
        if let Some(last) = self.last.replace(Instant::now()) {
            self.took(seconds, last.elapsed().as_secs_f64());
        }
    }
    fn took(&mut self, film: f64, work: f64) {
        self.film += film;
        self.work += work;
    }
    /// The run waits, being far enough ahead. What it has measured is kept, as it may be stopped
    /// without ever going on.
    pub fn wait(&mut self) {
        // A run that keeps pace with its viewer waits after every piece: the file is written again
        // only when twice as much film is measured as last time
        if self.film >= 2.0 * self.kept_film {
            self.keep(now_in_seconds());
        }
        self.converting(false);
        self.last = None;
    }
    /// It goes on after waiting
    pub fn go_on(&mut self) {
        self.converting(true);
    }
    fn speed(&self) -> Option<f64> {
        (self.work > 0.0).then(|| self.film / self.work)
    }
    fn keep(&mut self, now: i64) {
        // Another conversion at the same time would make this one look slower than the computer is
        if self.film < LEAST_FILM
            || self.film <= self.kept_film
            || self.speeds.crowded.load(Ordering::SeqCst) != self.crowded
        {
            return;
        }
        if let Some(speed) = self.speed() {
            self.speeds.keep(&self.ffmpeg, self.size, speed, now);
            self.kept_film = self.film;
        }
    }
}
impl Drop for Meter {
    /// The run is over, however it ended: its measure is kept and its speed said
    fn drop(&mut self) {
        // The last word, over all that was measured
        self.keep(now_in_seconds());
        self.converting(false);
        let pieces = self.pieces;
        match self.speed() {
            Some(times) => log(format!(
                "converted while watched: {pieces} pieces, {times:.1} times as fast as they play"
            )),
            None if pieces > 0 => log(format!("converted while watched: {pieces} pieces")),
            None => {}
        }
    }
}

pub fn now_in_seconds() -> i64 {
    now() / TICKS
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Folder {
            let folder = std::env::temp_dir().join(format!("speeds-{}", random_hex(6)));
            std::fs::create_dir_all(&folder).unwrap();
            Folder(folder)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const DAY: i64 = 24 * 60 * 60;

    #[test]
    fn sizes_by_the_box_they_need() {
        assert_eq!(size_of(1280, 534), 720);
        assert_eq!(size_of(960, 720), 720);
        assert_eq!(size_of(854, 356), 480);
        assert_eq!(size_of(640, 480), 480);
        assert_eq!(size_of(640, 360), 360);
        // Turned on its side
        assert_eq!(size_of(480, 854), 480);
    }

    #[test]
    fn a_slow_size_is_tried_again_after_a_week_and_forgotten_with_another_ffmpeg() {
        let folder = Folder::new();
        let speeds = Speeds::new(&folder.0);
        speeds.keep("one", 720, 0.87, 1000);
        speeds.keep("one", 480, 1.1, 1000);
        assert!(speeds.too_slow("one", 720, 1000 + 6 * DAY));
        assert!(!speeds.too_slow("one", 720, 1000 + 7 * DAY));
        assert!(!speeds.too_slow("one", 480, 1000));
        assert!(!speeds.too_slow("one", 360, 1000));
        // Kept over a restart
        let speeds = Speeds::new(&folder.0);
        assert_eq!(
            speeds.list("one", 1000),
            [(480, 1.1, 1000, false), (720, 0.87, 1000, true)]
        );
        speeds.using("two");
        assert!(speeds.list("one", 1000).is_empty());
        speeds.keep("one", 720, 0.5, 1000);
        speeds.forget();
        assert!(!speeds.too_slow("one", 720, 1000));
    }

    /// A meter measures only enough film, and only while it is alone
    #[test]
    fn which_measures_are_kept() {
        let folder = Folder::new();
        let speeds = Arc::new(Speeds::new(&folder.0));
        let measured = |size| speeds.list("f", 0).iter().any(|m| m.0 == size);
        // Too little film
        let mut meter = speeds.meter("f", 360);
        meter.took(19.0, 10.0);
        drop(meter);
        assert!(!measured(360));
        let mut meter = speeds.meter("f", 360);
        meter.took(21.0, 10.0);
        drop(meter);
        assert!(measured(360));
        // Two at once: neither is kept, though one has waited meanwhile
        let mut first = speeds.meter("f", 480);
        let mut second = speeds.meter("f", 720);
        first.took(30.0, 10.0);
        second.took(30.0, 10.0);
        drop(second);
        drop(first);
        assert!(!measured(480) && !measured(720));
        // One that waits is not converting, so another's measure counts
        let mut first = speeds.meter("f", 480);
        first.wait();
        let mut second = speeds.meter("f", 720);
        second.took(30.0, 10.0);
        drop(second);
        assert!(measured(720));
        drop(first);
    }

    #[test]
    fn a_run_that_waits_after_every_piece_seldom_writes_its_speed() {
        let folder = Folder::new();
        let speeds = Arc::new(Speeds::new(&folder.0));
        let mut meter = speeds.meter("f", 480);
        let mut written = vec![];
        // Two hours of film
        for _ in 0..2400 {
            meter.took(3.0, 1.0);
            meter.wait();
            if written.last() != Some(&meter.kept_film) {
                written.push(meter.kept_film);
            }
            meter.go_on();
        }
        // Not yet enough at first, then after 21, 42, 84 ... 5376 seconds of film
        assert_eq!(written.len(), 1 + 9, "{written:?}");
        assert_eq!((written[1], written[9]), (21.0, 5376.0));
        // The end of the run writes what was measured since
        drop(meter);
        assert!(speeds.list("f", 0).iter().any(|m| m.0 == 480));
    }
}
