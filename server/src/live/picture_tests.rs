//! Converting the picture with FFmpeg into the cache: a server on its own, a film that is only said
//! to be five minutes long, and a script for an "FFmpeg", which writes the pieces that it is asked
//! for and notes which they were.
use super::*;
use crate::cache::{Filter, Limits};
use crate::ffmpeg::tests::{fragment, start_piece};
use crate::probe::{Probe, Track};
use crate::testapi::Server;
use std::process::Stdio;
use tokio::io::AsyncReadExt;

const PLENTY: Limits = Limits {
    total: 1 << 30,
    transcode: None,
    days: 30,
    spare: 0,
};
/// The pieces of the test's film: three seconds each, five minutes
const COUNT: usize = 100;

struct Rig {
    server: Server,
    film: Item,
}

/// The script: it reads where to start and where key pictures go from its arguments, writes the
/// start piece and one fragment for each piece, and stays after them, as FFmpeg would go on
const SCRIPT: &str = r#"#!/bin/sh
D=$(dirname "$0")
keys= ss=
while [ $# -gt 0 ]; do
    case "$1" in
    -force_key_frames) keys=$2; shift ;;
    -ss) ss=$2; shift ;;
    esac
    shift
done
first=0
[ -n "$ss" ] && first=$(echo "$keys" | awk -F, '{ printf "%d", ($1 + 0.01) / 3 }')
last=$(echo "$keys" | awk -F, '{ printf "%d", ($NF + 0.01) / 3 }')
echo "$first $last" >> "$D/runs"
[ -f "$D/broken" ] && { echo 'no such luck' >&2; exit 1; }
cat "$D/start"
n=$first
while [ "$n" -le "$last" ]; do cat "$D/f$n"; n=$((n + 1)); done
[ "$last" -lt 99 ] && exec sleep 60
"#;

impl Rig {
    /// A film of 1280x720 with no sound, unless the test gives it one
    async fn new() -> Rig {
        let server =
            Server::alone(&["films/Long (2001).mp4"], &[("Films", "movies", "films")]).await;
        server.app.cache.set_limits(PLENTY);
        let folder = &server.dir;
        std::fs::write(folder.join("start"), start_piece()).unwrap();
        for n in 0..COUNT {
            let bytes = fragment(Some(n as f64 * 3.0));
            std::fs::write(folder.join(format!("f{n}")), bytes).unwrap();
        }
        let program = folder.join("ffmpeg");
        // Written by another process, as in the tests of addon.rs
        let mut writer = std::process::Command::new("/bin/sh")
            .args(["-c", "cat > \"$0\" && chmod 700 \"$0\""])
            .arg(&program)
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut writer.stdin.take().unwrap(), SCRIPT.as_bytes()).unwrap();
        assert!(writer.wait().unwrap().success());
        server.app.converter.stand_in_for_test(&program);
        let library = server.app.library();
        let mut film = library
            .items()
            .find(|i| i.kind == Kind::Movie)
            .unwrap()
            .clone();
        film.probe = Probe {
            container: "mp4".into(),
            seconds: 300.0,
            tracks: vec![Track {
                kind: "Video".into(),
                codec: "h264".into(),
                width: 1280,
                height: 720,
                fps: 25.0,
                bit_depth: 8,
                ..Track::default()
            }],
            ..Probe::default()
        };
        Rig { server, film }
    }
    fn app(&self) -> &Arc<App> {
        &self.server.app
    }
    fn open_as(&self, who: &str, piece: usize, most: i64) -> Result<String, No> {
        let at = piece as i64 * 3 * TICKS;
        open(self.app(), &self.film, who, who, who, None, most, at)
    }
    fn open(&self, piece: usize) {
        assert!(self.open_as("ticket", piece, i64::MAX).is_ok());
    }
    fn leave(&self) {
        close(self.app(), |_| true);
        self.app().cache.settle();
    }
    /// What the player gets for this name
    async fn ask(&self, name: &str) -> Vec<u8> {
        match get(self.app(), "ticket", name).await {
            Answer::Stored(mut file, _) => {
                let mut bytes = vec![];
                file.read_to_end(&mut bytes).await.unwrap();
                bytes
            }
            Answer::Held(bytes) => bytes.to_vec(),
            _ => panic!("{name} did not come"),
        }
    }
    /// Plays these pieces and checks that each is the right one
    async fn play(&self, pieces: std::ops::Range<usize>) {
        for n in pieces {
            let got = self.ask(&Live::name('v', n)).await;
            assert_eq!(got, fragment(Some(n as f64 * 3.0)), "piece {n}");
            self.app().cache.settle();
        }
    }
    /// The runs of "FFmpeg" so far: the first piece of each, and the one it stops before
    fn runs(&self) -> Vec<(usize, usize)> {
        let said = std::fs::read_to_string(self.server.dir.join("runs")).unwrap_or_default();
        said.lines()
            .map(|line| {
                let (first, last) = line.split_once(' ').unwrap();
                (first.parse().unwrap(), last.parse().unwrap())
            })
            .collect()
    }
    /// Waits until the run has gone a minute ahead and waits there, and says how many files there
    /// are then. A busy computer takes its time over this.
    async fn ahead(&self) -> usize {
        let mut made = 0;
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            self.app().cache.settle();
            let now = self.files();
            if now >= 20 && now == made {
                break;
            }
            made = now;
        }
        made
    }
    fn files(&self) -> usize {
        let folder = crate::cache::folder(&self.server.dir.join("data")).join("transcode");
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .map(|group| std::fs::read_dir(group.path()).unwrap().count())
            .sum()
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_second_viewing_starts_no_run() {
    let rig = Rig::new().await;
    rig.open(0);
    assert_eq!(rig.ask("v-start.mp4").await, start_piece());
    rig.play(0..6).await;
    // The run goes on ahead, and waits when it is a minute ahead
    let made = rig.ahead().await;
    assert!((20..40).contains(&made), "{made}");
    assert!(!rig.server.dir.join("data/watching").exists());
    rig.leave();
    let runs = rig.runs();
    assert_eq!(runs.len(), 1);

    rig.open(0);
    assert_eq!(rig.ask("v-start.mp4").await, start_piece());
    rig.play(0..6).await;
    assert_eq!(rig.runs(), runs);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_run_stops_before_what_is_there() {
    let rig = Rig::new().await;
    rig.open(40);
    rig.play(40..42).await;
    rig.leave();
    rig.open(30);
    rig.play(30..44).await;
    let runs = rig.runs();
    assert_eq!(runs[0].0, 40);
    // The second run ends at the first run's first piece, and the first's pieces are not made again
    assert_eq!(runs[1], (30, 40), "{runs:?}");
    // What lies behind the first run's pieces is a run of its own
    assert!(runs[2..].iter().all(|run| run.0 >= 40), "{runs:?}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_converted_film_may_be_emptied_while_somebody_watches() {
    let rig = Rig::new().await;
    rig.open(0);
    rig.play(0..4).await;
    // Not while the run still writes: a piece that comes after the emptying is kept, rightly
    rig.ahead().await;
    rig.app().cache.empty(Filter::default()).await.unwrap();
    assert_eq!(rig.files(), 0);
    rig.play(4..8).await;
    assert_eq!(rig.ask("v-start.mp4").await, start_piece());
    rig.play(0..2).await;
    assert!(rig.files() > 1);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn without_a_cache_a_converted_film_plays_from_memory() {
    let rig = Rig::new().await;
    rig.app().cache.set_limits(Limits { total: 0, ..PLENTY });
    rig.open(0);
    rig.play(0..30).await;
    assert_eq!(rig.ask("v-start.mp4").await, start_piece());
    assert_eq!(rig.files(), 0);
}

/// A stretch without a picture, longer than a piece, is answered with nothing and starts no run
/// after run
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_piece_without_a_picture_does_not_start_runs_again_and_again() {
    let rig = Rig::new().await;
    std::fs::remove_file(rig.server.dir.join("f5")).unwrap();
    rig.open(0);
    rig.play(0..5).await;
    assert!(rig.ask("v-00005.m4s").await.is_empty());
    rig.play(6..9).await;
    assert!(rig.ask("v-00005.m4s").await.is_empty());
    assert_eq!(rig.runs().len(), 1);
}

/// A size that this computer converts too slowly gives way to the next smaller one, until a week
/// has passed or the measures are forgotten
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_size_that_is_too_slow_gives_way_to_a_smaller_one() {
    let rig = Rig::new().await;
    let speeds = &rig.app().speeds;
    let now = crate::speeds::now_in_seconds();
    let heights = || {
        rig.open(0);
        let all = rig.app().watching.lock().unwrap();
        let Maker::Picture(p) = &all[0].maker else {
            panic!("no picture")
        };
        let running::Out::Cache(to) = &p.film.out else {
            panic!("not for the cache")
        };
        to.height
    };
    assert_eq!(heights(), 720);
    speeds.keep("stand-in", 720, 0.9, now, false);
    assert_eq!(heights(), 480);
    speeds.keep("stand-in", 480, 0.9, now, false);
    assert_eq!(heights(), 360);
    // There is nothing below the smallest
    speeds.keep("stand-in", 360, 0.5, now, false);
    assert_eq!(heights(), 360);
    speeds.forget();
    assert_eq!(heights(), 720);
    // After an hour it is tried again
    speeds.keep("stand-in", 720, 0.9, now - 2 * 60 * 60, false);
    assert_eq!(heights(), 720);
    // Another FFmpeg knows nothing of it
    speeds.keep("another", 720, 0.9, now, false);
    assert_eq!(heights(), 720);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_second_viewer_finds_no_place_for_a_picture() {
    if processors() > 8 {
        return;
    }
    let rig = Rig::new().await;
    rig.open(0);
    assert!(matches!(rig.open_as("other", 0, i64::MAX), Err(No::Busy)));
    // The same viewer again gets the place that was theirs
    rig.open(0);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_film_that_ffmpeg_cannot_convert_is_not_tried_again() {
    let rig = Rig::new().await;
    std::fs::write(rig.server.dir.join("broken"), "").unwrap();
    rig.open(0);
    let got = get(rig.app(), "ticket", "v-00000.m4s").await;
    assert!(matches!(got, Answer::Broken));
    rig.leave();
    match rig.open_as("ticket", 0, i64::MAX) {
        Err(No::Never(why)) => assert_eq!(why, "FFmpeg failed: no such luck"),
        _ => panic!("offered again"),
    }
    assert_eq!(rig.runs().len(), 1);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ten_bit_is_converted_by_ffmpeg_and_not_by_the_phone() {
    let mut rig = Rig::new().await;
    rig.film.probe.tracks[0].bit_depth = 10;
    assert!(can(rig.app(), &rig.film));
    assert!(prepare::fit(&rig.film, i64::MAX).is_err());
    let found = picture::found(rig.app()).unwrap();
    assert!(picture::suits(&found, &rig.film).is_ok());
    // Nor what this FFmpeg cannot read
    rig.film.probe.tracks[0].codec = "vp9".into();
    assert!(!can(rig.app(), &rig.film));
    rig.film.probe.tracks[0].codec = "h264".into();
    rig.film.probe.container = "avi".into();
    assert!(!can(rig.app(), &rig.film));
}

/// A film that the player cannot play for its sound alone keeps its picture; one that is wanted
/// smaller is converted whole
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn sound_alone_where_that_is_all_it_takes() {
    let Some(films) = crate::testfilms::Films::new("ffmpeg-choice") else {
        return;
    };
    let mut rig = Rig::new().await;
    // A real file, whose index can be read
    let real = films.make("choice.mkv", &[], &[]);
    rig.film.path = real;
    rig.film.probe = crate::probe::probe(&rig.film.path);
    rig.film.probe.tracks[0].codec = "h264".into();
    rig.film.probe.tracks[0].bit_depth = 8;
    let browser = json!({
        "DirectPlayProfiles": [{ "Type": "Video", "Container": "mp4", "VideoCodec": "h264",
            "AudioCodec": "aac" }],
        "TranscodingProfiles": [{ "Type": "Video", "Protocol": "hls", "Container": "mp4",
            "VideoCodec": "h264", "AudioCodec": "aac" }],
    });
    for (smaller, sound_only) in [(false, true), (true, false)] {
        let want = Want {
            token: "ticket",
            device: "ticket",
            ticket: "ticket",
            sound: Some(1),
            smaller,
            most: 1_000_000,
            at: 0,
        };
        let Some(Ok((_, got))) = convert(rig.app(), &rig.film, &browser, &want) else {
            panic!("not converted");
        };
        assert_eq!(got, sound_only, "smaller: {smaller}");
        rig.leave();
    }
}
