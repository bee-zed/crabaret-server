//! Converting with the phone and the cache: a server in a folder of its own, a film that is only
//! said to be five minutes long, and a stand-in for the phone, which hands over pieces through the
//! same function as the call of the real one.
use super::*;
use crate::cache::{Filter, Limits};
use crate::probe::{Probe, Track};
use crate::testapi::Server;
use tokio::io::AsyncReadExt;

/// Far more than any test stores, and no free space to be left, so that the computer's own storage
/// decides nothing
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
    chip: Chip,
}

/// The stand-in for the phone app: it does what the job says
#[derive(Default)]
struct Chip {
    run: u64,
    next: usize,
    /// The numbers of the pieces it has made, in the order it made them
    made: Vec<usize>,
    /// The numbers of the runs it has worked on
    runs: Vec<u64>,
}
impl Chip {
    fn work(&mut self, app: &App) {
        let job = work(app);
        if job["busy"] != true {
            return;
        }
        let number = |k: &str| job[k].as_u64().unwrap() as usize;
        let run = job["run"].as_u64().unwrap();
        let hand = |name: String| take(app, run, &name, content(&name));
        if run != self.run {
            (self.run, self.next) = (run, number("from"));
            self.runs.push(run);
            hand("v-start.mp4".into()).unwrap();
            hand("a-start.mp4".into()).unwrap();
        }
        while self.next < number("end") && self.next <= number("until") {
            hand(Live::name('v', self.next)).unwrap();
            hand(Live::name('a', self.next)).unwrap();
            self.made.push(self.next);
            self.next += 1;
        }
        if self.next == number("end") {
            ended(app, run, &json!({ "report": "" }));
        }
    }
}
/// What the stand-in writes into a piece: its own name
fn content(name: &str) -> Vec<u8> {
    name.as_bytes().to_vec()
}

impl Rig {
    async fn new() -> Rig {
        let server = Server::new(&["films/Long (2001).mp4"], &[("Films", "movies", "films")]).await;
        server.app.cache.set_limits(PLENTY);
        let library = server.app.library();
        let mut film = library
            .items()
            .find(|i| i.kind == Kind::Movie)
            .unwrap()
            .clone();
        film.probe = Probe {
            container: "mp4".into(),
            seconds: 300.0,
            tracks: vec![
                Track {
                    kind: "Video".into(),
                    codec: "h264".into(),
                    width: 1280,
                    height: 720,
                    fps: 25.0,
                    bit_depth: 8,
                    ..Track::default()
                },
                Track {
                    kind: "Audio".into(),
                    codec: "aac".into(),
                    channels: 2,
                    rate: 48_000,
                    ..Track::default()
                },
            ],
            ..Probe::default()
        };
        Rig {
            server,
            film,
            chip: Chip::default(),
        }
    }
    fn app(&self) -> &Arc<App> {
        &self.server.app
    }
    /// Somebody begins to watch from this piece on, over a connection of `most` bits a second
    fn open_with(&self, piece: usize, most: i64, sound: Option<usize>) {
        let at = piece as i64 * 3 * TICKS;
        let opened = open(
            self.app(),
            &self.film,
            "token",
            "device",
            "ticket",
            sound,
            most,
            at,
        );
        assert!(opened.is_ok());
    }
    fn open(&self, piece: usize) {
        self.open_with(piece, i64::MAX, Some(1))
    }
    fn leave(&self) {
        close(self.app(), |_| true);
        self.app().cache.settle();
    }
    /// What the player gets for this name, while the phone does its work
    async fn ask(&mut self, name: &str) -> Vec<u8> {
        let app = self.app().clone();
        let asked = name.to_string();
        let got = tokio::spawn(async move { get(&app, "ticket", &asked).await });
        while !got.is_finished() {
            self.chip.work(&self.server.app);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // The phone also goes on ahead of the player
        self.app().cache.settle();
        self.chip.work(&self.server.app);
        self.app().cache.settle();
        match got.await.unwrap() {
            Answer::Stored(mut file, _) => {
                let mut bytes = vec![];
                file.read_to_end(&mut bytes).await.unwrap();
                bytes
            }
            Answer::Held(bytes) => bytes.to_vec(),
            _ => panic!("{name} did not come"),
        }
    }
    /// Plays these pieces, picture and sound, and checks that each is the right one
    async fn play(&mut self, pieces: std::ops::Range<usize>) {
        for n in pieces {
            for kind in ['v', 'a'] {
                let name = Live::name(kind, n);
                assert_eq!(self.ask(&name).await, content(&name));
            }
        }
    }
    /// The files of the cache, all groups together
    fn files(&self) -> Vec<std::path::PathBuf> {
        let folder = crate::cache::folder(&self.server.dir.join("data")).join("transcode");
        std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .flat_map(|group| std::fs::read_dir(group.path()).unwrap())
            .map(|file| file.unwrap().path())
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_viewing_asks_nothing_of_the_phone() {
    let mut rig = Rig::new().await;
    rig.open(0);
    rig.play(0..4).await;
    rig.leave();
    let made = rig.chip.made.clone();
    assert_eq!(made, (0..12).collect::<Vec<_>>());
    assert!(!rig.server.dir.join("data/watching").exists());

    rig.open(0);
    assert_eq!(rig.ask("v-start.mp4").await, b"v-start.mp4");
    assert_eq!(rig.ask("a-start.mp4").await, b"a-start.mp4");
    rig.play(0..8).await;
    assert_eq!(work(rig.app())["busy"], false);
    assert_eq!(rig.chip.made, made);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_covers_only_what_is_missing() {
    let mut rig = Rig::new().await;
    rig.open(30);
    rig.play(30..31).await;
    rig.leave();
    assert_eq!(rig.chip.made, (30..39).collect::<Vec<_>>());

    rig.chip.made.clear();
    rig.open(15);
    rig.play(15..16).await;
    assert_eq!(rig.chip.made, (15..24).collect::<Vec<_>>());
    // The phone is told to stop before what is there
    rig.play(16..21).await;
    assert_eq!(work(rig.app())["end"], 30);
    rig.play(21..35).await;
    assert_eq!(rig.chip.made, (15..30).collect::<Vec<_>>());
    // And goes on behind it
    rig.play(35..36).await;
    assert_eq!(work(rig.app())["from"], 39);
    assert_eq!(work(rig.app())["end"], COUNT);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_room_the_film_plays_from_memory() {
    let mut rig = Rig::new().await;
    rig.app().cache.set_limits(Limits { total: 0, ..PLENTY });
    rig.open(0);
    for n in 0..30 {
        // As if the run had begun long ago: it is not taken for lost, for it has made pieces
        rig.app().watching.lock().unwrap()[0].begun = Instant::now() - 2 * LOST;
        rig.play(n..n + 1).await;
    }
    assert_eq!(rig.chip.runs.len(), 1);
    assert!(rig.files().is_empty());
    assert_eq!(rig.ask("v-start.mp4").await, b"v-start.mp4");

    // A piece that was dropped behind the viewer is made again
    rig.chip.made.clear();
    rig.play(2..3).await;
    assert_eq!(rig.chip.runs.len(), 2);
    assert_eq!(rig.chip.made[0], 2);
    assert!(rig.files().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_cache_may_be_emptied_while_somebody_watches() {
    let mut rig = Rig::new().await;
    rig.open(0);
    rig.play(0..4).await;
    let group = rig.app().cache.report().await.unwrap().groups[0].id.clone();
    for filter in [
        Filter::default(),
        Filter {
            group: Some(group),
            ..Filter::default()
        },
    ] {
        rig.app().cache.empty(filter).await.unwrap();
        assert!(rig.files().is_empty());
        // What the run makes next is taken, with the start pieces again
        let run = work(rig.app())["run"].as_u64().unwrap();
        take(rig.app(), run, "v-00050.m4s", content("v-00050.m4s")).unwrap();
        rig.app().cache.settle();
        assert_eq!(rig.files().len(), 2, "{:?}", rig.files());
        // What the player asks for again is made again
        rig.chip.made.clear();
        rig.play(4..8).await;
        assert_eq!(rig.chip.made[0], 4);
        assert_eq!(rig.ask("v-start.mp4").await, b"v-start.mp4");
        assert_eq!(rig.ask("a-start.mp4").await, b"a-start.mp4");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn files_that_are_gone_are_made_again() {
    let mut rig = Rig::new().await;
    rig.open(0);
    rig.play(0..1).await;
    rig.leave();
    rig.open(0);
    for file in rig.files() {
        std::fs::remove_file(file).unwrap();
    }
    assert_eq!(rig.ask("v-start.mp4").await, b"v-start.mp4");
    rig.play(0..2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_quality_has_pieces_of_its_own() {
    let mut rig = Rig::new().await;
    rig.open(0);
    rig.play(0..1).await;
    rig.leave();
    let made = rig.chip.made.len();
    // A slower connection, and then no sound
    for (most, sound) in [(1_000_000, Some(1)), (i64::MAX, None)] {
        rig.chip.made.clear();
        rig.open_with(0, most, sound);
        let run = work(rig.app())["run"].as_u64();
        assert_eq!(run, Some(0), "nothing was asked yet");
        let app = rig.app().clone();
        get(&app, "ticket", "main.m3u8").await;
        assert_eq!(work(rig.app())["busy"], true);
        assert_eq!(work(rig.app())["from"], 0);
        rig.leave();
    }
    assert!(made > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_piece_that_does_not_fit_the_film_is_refused() {
    let rig = Rig::new().await;
    rig.open(0);
    get(rig.app(), "ticket", "main.m3u8").await;
    let run = work(rig.app())["run"].as_u64().unwrap();
    let hand = |run, name| take(rig.app(), run, name, vec![1]);
    for name in [
        "v-00100.m4s",
        "v-1.m4s",
        "v-000001.m4s",
        "v-+0001.m4s",
        "v-00001.mp4",
        "x-00001.m4s",
        "v-start.m4s",
        "../v-00001.m4s",
        "a-start.mp4.part",
        "v-",
        "",
    ] {
        assert!(hand(run, name).is_err(), "{name}");
    }
    assert!(hand(run + 1, "v-00001.m4s").is_err());
    assert!(take(rig.app(), run, "v-00001.m4s", vec![]).is_err());
    assert!(hand(run, "v-00099.m4s").is_ok());
    // A film without sound has no sound pieces
    rig.leave();
    rig.open_with(0, i64::MAX, None);
    get(rig.app(), "ticket", "main.m3u8").await;
    let run = work(rig.app())["run"].as_u64().unwrap();
    assert!(hand(run, "a-00001.m4s").is_err());
    assert!(hand(run, "a-start.mp4").is_err());
    assert!(hand(run, "v-00001.m4s").is_ok());
}

/// The call the phone app makes: a piece larger than other bodies may be, from the program that
/// runs the server only
#[tokio::test(flavor = "multi_thread")]
async fn a_piece_is_handed_over_through_the_api() {
    let rig = Rig::new().await;
    rig.open(0);
    get(rig.app(), "ticket", "main.m3u8").await;
    let run = work(rig.app())["run"].as_u64().unwrap();
    let path = format!("/_module/live/{run}/v-00000.m4s");
    let large = vec![7; 3 << 20];
    let server = &rig.server;
    let stranger = server.send_raw(&path, "Bearer no", large.clone()).await;
    assert_eq!(stranger, 404);
    assert!(rig.files().is_empty());
    let own = server.control();
    let too_large = server.send_raw(&path, &own, vec![7; 17 << 20]).await;
    assert_eq!(too_large, 413);
    let wrong = format!("/_module/live/{run}/v-00100.m4s");
    assert_eq!(server.send_raw(&wrong, &own, large.clone()).await, 400);
    let status = server.send_raw(&path, &own, large.clone()).await;
    assert!(status == 200 || status == 204, "{status}");
    rig.app().cache.settle();
    let files = rig.files();
    assert_eq!(files.len(), 1);
    assert_eq!(std::fs::read(&files[0]).unwrap(), large);
}

/// A player may fetch the sound well ahead of the picture. Where nothing can be stored, that must
/// not drop picture pieces which it has not fetched yet.
#[tokio::test(flavor = "multi_thread")]
async fn sound_ahead_of_the_picture_drops_nothing() {
    let mut rig = Rig::new().await;
    rig.app().cache.set_limits(Limits { total: 0, ..PLENTY });
    rig.open(0);
    rig.play(0..1).await;
    for n in 1..9 {
        let name = Live::name('a', n);
        assert_eq!(rig.ask(&name).await, content(&name));
    }
    for n in 1..9 {
        let name = Live::name('v', n);
        assert_eq!(rig.ask(&name).await, content(&name));
    }
    assert_eq!(rig.chip.runs.len(), 1);
}

/// The report that a run is over may come before the cache has taken in its last pieces
#[tokio::test(flavor = "multi_thread")]
async fn pieces_on_their_way_into_the_cache_are_not_made_again() {
    let rig = Rig::new().await;
    rig.open(0);
    get(rig.app(), "ticket", "main.m3u8").await;
    let run = work(rig.app())["run"].as_u64().unwrap();
    // Large pieces, so that the cache is still writing them when the player asks
    for n in 0..9 {
        for kind in ['v', 'a'] {
            take(rig.app(), run, &Live::name(kind, n), vec![1; 4 << 20]).unwrap();
        }
    }
    ended(rig.app(), run, &json!({ "report": "" }));
    get(rig.app(), "ticket", "main.m3u8").await;
    assert_eq!(work(rig.app())["run"].as_u64(), Some(run));
    assert_eq!(work(rig.app())["busy"], false);
}

/// A jump into what is cached, while a run fills the hole before it: the hole is not converted on
/// for a viewer who is elsewhere, and what comes after the cached stretch is begun in time
#[tokio::test(flavor = "multi_thread")]
async fn a_jump_into_the_cache_does_not_drive_the_run_on() {
    let mut rig = Rig::new().await;
    rig.open(30);
    rig.play(30..31).await;
    rig.leave();
    rig.chip.made.clear();
    rig.open(0);
    rig.play(0..1).await;
    rig.play(31..32).await;
    assert!(rig.chip.made.iter().all(|n| *n < 12), "{:?}", rig.chip.made);
    rig.play(32..36).await;
    // Piece 39 is the first that is missing: it is on its way before the player asks for it
    assert_eq!(work(rig.app())["from"], 39);
    assert!(rig.chip.made.contains(&39));
    assert!(rig.chip.made.iter().all(|n| *n < 12 || *n >= 39));
}

/// A jump back into what is cached, with a hole soon after: the run goes there
#[tokio::test(flavor = "multi_thread")]
async fn a_jump_back_takes_the_run_to_the_next_hole() {
    let mut rig = Rig::new().await;
    rig.open(0);
    rig.play(0..1).await;
    rig.leave();
    rig.open(50);
    rig.play(50..51).await;
    assert_eq!(work(rig.app())["busy"], true);
    rig.play(6..7).await;
    assert_eq!(work(rig.app())["from"], 9);
}

/// Sound is converted far faster than the picture. A run whose tracks are apart is left alone,
/// until the picture itself makes nothing for too long.
#[tokio::test(flavor = "multi_thread")]
async fn tracks_that_are_apart_do_not_start_the_run_again() {
    let rig = Rig::new().await;
    rig.open(0);
    get(rig.app(), "ticket", "main.m3u8").await;
    let run = work(rig.app())["run"].as_u64();
    let hand = |name: String| take(rig.app(), run.unwrap(), &name, content(&name)).unwrap();
    hand("v-start.mp4".into());
    hand("a-start.mp4".into());
    hand(Live::name('v', 0));
    for n in 0..9 {
        hand(Live::name('a', n));
    }
    rig.app().cache.settle();
    get(rig.app(), "ticket", &Live::name('a', 5)).await;
    assert_eq!(work(rig.app())["run"].as_u64(), run);
}

/// A run whose picture makes nothing is lost, even when its sound has come
#[tokio::test(flavor = "multi_thread")]
async fn a_run_without_picture_is_given_up() {
    let rig = Rig::new().await;
    rig.open(0);
    get(rig.app(), "ticket", "main.m3u8").await;
    let run = work(rig.app())["run"].as_u64().unwrap();
    take(rig.app(), run, "a-00000.m4s", vec![1]).unwrap();
    {
        let mut all = rig.app().watching.lock().unwrap();
        all[0].begun = Instant::now() - 2 * LOST;
        all[0].want('v', 0);
    }
    assert_ne!(work(rig.app())["run"].as_u64(), Some(run));
}
