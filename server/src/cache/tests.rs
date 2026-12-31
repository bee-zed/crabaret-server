//! The cache against real files in a folder of its own, with a clock that the test sets
use super::transcode::{form, piece, start, Quality, Track};
use super::*;
use std::{
    fs,
    sync::atomic::{AtomicI64, AtomicU64},
};
use Track::{Picture, Sound};

/// Any day will do
const BEGIN: i64 = 1_800_000_000;

/// Far more than any test stores
const PLENTY: Limits = Limits {
    total: 1 << 30,
    transcode: None,
    days: 30,
    spare: 0,
};

struct Rig {
    dir: PathBuf,
    clock: Arc<AtomicI64>,
    /// The free space of the storage, as the manager is told it
    free: Arc<AtomicU64>,
    limits: Limits,
    cache: Cache,
}
impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Rig {
    fn new() -> Rig {
        Rig::with(PLENTY)
    }
    fn with(limits: Limits) -> Rig {
        let dir = std::env::temp_dir().join(format!("cache-{}", crate::util::random_hex(8)));
        fs::create_dir_all(&dir).unwrap();
        let clock = Arc::new(AtomicI64::new(BEGIN));
        let free = Arc::new(AtomicU64::new(u64::MAX));
        let cache = Self::start(&dir, &clock, &free, limits);
        // Stands in for the film that is converted
        fs::write(dir.join("film"), vec![1; 300_000]).unwrap();
        Rig {
            dir,
            clock,
            free,
            limits,
            cache,
        }
    }
    fn start(dir: &Path, clock: &Arc<AtomicI64>, free: &Arc<AtomicU64>, limits: Limits) -> Cache {
        let (now, free) = (clock.clone(), free.clone());
        let world = World {
            now: Box::new(move || now.load(Ordering::SeqCst)),
            free: Box::new(move |folder| {
                assert!(folder.exists(), "asked of a folder that is not there");
                free.load(Ordering::SeqCst)
            }),
        };
        Cache::start(&dir.join("server.db"), folder(dir), world, limits)
    }
    fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
        self.cache.set_limits(limits);
        self.settle();
    }
    /// As after a restart of the server: a new manager on the same folder and database
    fn again(&mut self) {
        self.stop();
        self.restart();
    }
    /// A new manager, after `stop`
    fn restart(&mut self) {
        self.cache = Self::start(&self.dir, &self.clock, &self.free, self.limits);
    }
    fn stop(&self) {
        let (reply, done) = oneshot::channel();
        self.cache.send(Message::Stop(reply));
        done.blocking_recv().unwrap();
    }
    fn settle(&self) {
        self.cache.settle()
    }
    fn later(&self, seconds: i64) {
        self.clock.fetch_add(seconds, Ordering::SeqCst);
    }
    fn open(&self, form: &Form) -> Viewer {
        self.cache.open(form, &self.dir.join("film")).unwrap()
    }
    fn group_folder(&self, form: &Form) -> PathBuf {
        folder(&self.dir).join(form.kind).join(form.id())
    }
    /// The files of a group, by name
    fn files(&self, form: &Form) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.group_folder(form))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
    /// The bytes of every file in the cache folder, half-written ones too
    fn on_disk(&self) -> u64 {
        bytes_below(&folder(&self.dir))
    }
    /// What the table says about a group's last use
    fn written_use(&self, form: &Form) -> Option<i64> {
        rusqlite::Connection::open(self.dir.join("server.db"))
            .unwrap()
            .query_row(
                "select used from cache_groups where id=?1",
                [form.id()],
                |r| r.get(0),
            )
            .ok()
    }
}

fn bytes_below(folder: &Path) -> u64 {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => bytes_below(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// A limit on the whole cache, and nothing else
fn at_most(total: u64) -> Limits {
    Limits { total, ..PLENTY }
}

/// A group of `pieces` pieces of 100 bytes each, which nobody watches any more
fn fill(rig: &Rig, item: &str, pieces: std::ops::Range<usize>) -> Form {
    let form = film(item);
    let viewer = rig.open(&form);
    for n in pieces {
        viewer.writer().put(piece(Picture, n), vec![0; 100]);
    }
    drop(viewer);
    rig.settle();
    form
}

/// One film in 480p
fn film(item: &str) -> Form {
    form(
        item,
        &Quality {
            maker: "chip".into(),
            width: 854,
            height: 480,
            bit_rate: 2_000_000,
            codec: "h264".into(),
            piece_length: 3.0,
            sound: Some(1),
            settings: 1,
        },
    )
}

/// The bytes of a piece that was found
fn read(found: Option<Piece>) -> Option<Vec<u8>> {
    match found? {
        Piece::File(path) => fs::read(path).ok(),
        Piece::Held(bytes) => Some(bytes.to_vec()),
    }
}
fn stored(found: Option<Piece>) -> bool {
    matches!(found, Some(Piece::File(_)))
}

#[test]
fn a_form_has_one_id_and_everything_in_its_key_counts() {
    let one = film("a");
    assert_eq!(one.id(), film("a").id());
    assert_eq!(one.id().len(), 32);
    assert_ne!(one.id(), film("b").id());
    assert_eq!(
        one.key,
        "by=chip 854x480 rate=2000000 codec=h264 piece=3.000000 sound=1 settings=1"
    );
    let silent = form(
        "a",
        &Quality {
            maker: "chip".into(),
            width: 854,
            height: 480,
            bit_rate: 2_000_000,
            codec: "h264".into(),
            piece_length: 3.0,
            sound: None,
            settings: 1,
        },
    );
    assert!(silent.key.contains(" sound=none "));
    assert_ne!(silent.id(), one.id());
}

#[test]
fn pieces_with_holes_are_found_again_after_a_restart() {
    let mut rig = Rig::new();
    let form = film("a");
    let viewer = rig.open(&form);
    let writer = viewer.writer();
    writer.put(start(Picture), b"start".to_vec());
    for n in [0, 1, 7] {
        writer.put(piece(Picture, n), vec![n as u8; 100]);
    }
    rig.settle();
    drop(viewer);
    rig.again();

    let viewer = rig.open(&form);
    assert_eq!(read(viewer.get(&start(Picture))), Some(b"start".to_vec()));
    for n in [0, 1, 7] {
        assert_eq!(
            read(viewer.get(&piece(Picture, n))),
            Some(vec![n as u8; 100])
        );
    }
    for n in [2, 6, 8] {
        assert!(viewer.get(&piece(Picture, n)).is_none(), "{n}");
    }
    assert!(viewer.get(&piece(Sound, 0)).is_none());
    assert_eq!(
        rig.files(&form),
        ["v-00000.m4s", "v-00001.m4s", "v-00007.m4s", "v-start.mp4"]
    );
}

#[test]
fn a_different_start_piece_empties_the_group() {
    let rig = Rig::new();
    let form = film("a");
    let viewer = rig.open(&form);
    let writer = viewer.writer();
    writer.put(start(Picture), b"first".to_vec());
    writer.put(start(Sound), b"sound".to_vec());
    writer.put(piece(Picture, 0), vec![1; 10]);
    // The same start piece again changes nothing
    writer.put(start(Picture), b"first".to_vec());
    rig.settle();
    assert_eq!(rig.files(&form).len(), 3);

    writer.put(start(Picture), b"other".to_vec());
    rig.settle();
    assert_eq!(rig.files(&form), ["v-start.mp4"]);
    assert!(viewer.get(&piece(Picture, 0)).is_none());
    assert_eq!(read(viewer.get(&start(Picture))), Some(b"other".to_vec()));
    // Also when nobody watches, and after a restart
    drop(viewer);
    writer.put(piece(Picture, 1), vec![1; 10]);
    writer.put(start(Picture), b"third".to_vec());
    rig.settle();
    assert_eq!(rig.files(&form), ["v-start.mp4"]);
}

#[test]
fn two_viewers_share_pieces_and_the_group_stays_open_until_both_left() {
    let rig = Rig::new();
    let form = film("a");
    let one = rig.open(&form);
    let two = rig.open(&form);
    one.writer().put(piece(Picture, 3), vec![3; 10]);
    rig.settle();
    assert!(stored(two.get(&piece(Picture, 3))));
    assert!(Arc::ptr_eq(&one.opened.pieces, &two.opened.pieces));
    drop(one);
    rig.settle();
    assert!(stored(two.get(&piece(Picture, 3))));
}

#[test]
fn a_piece_is_never_replaced_and_no_part_file_stays() {
    let rig = Rig::new();
    let form = film("a");
    let viewer = rig.open(&form);
    viewer.writer().put(piece(Picture, 0), vec![1; 10]);
    viewer.writer().put(piece(Picture, 0), vec![2; 20]);
    rig.settle();
    assert_eq!(read(viewer.get(&piece(Picture, 0))), Some(vec![1; 10]));
    assert_eq!(rig.files(&form), ["v-00000.m4s"]);
}

#[test]
fn a_group_without_pieces_leaves_nothing_behind() {
    let rig = Rig::new();
    let form = film("a");
    drop(rig.open(&form));
    rig.settle();
    assert!(!rig.group_folder(&form).exists());
    assert_eq!(rig.written_use(&form), None);
}

#[test]
fn the_last_use_is_not_written_at_every_read() {
    let rig = Rig::new();
    let form = film("a");
    let viewer = rig.open(&form);
    viewer.writer().put(piece(Picture, 0), vec![1; 10]);
    rig.settle();
    assert_eq!(rig.written_use(&form), Some(BEGIN));
    for _ in 0..50 {
        rig.later(5);
        assert!(viewer.get(&piece(Picture, 0)).is_some());
    }
    rig.settle();
    assert_eq!(
        rig.written_use(&form),
        Some(BEGIN),
        "250 seconds of reading"
    );
    rig.later(60);
    viewer.get(&piece(Picture, 0));
    rig.settle();
    assert_eq!(rig.written_use(&form), Some(BEGIN + 310), "a few minutes");
    // When the viewer leaves
    rig.later(10);
    viewer.get(&piece(Picture, 0));
    drop(viewer);
    rig.settle();
    assert_eq!(rig.written_use(&form), Some(BEGIN + 320));
    // And when the server stops
    let viewer = rig.open(&form);
    rig.later(10);
    viewer.get(&piece(Picture, 0));
    rig.stop();
    assert_eq!(rig.written_use(&form), Some(BEGIN + 330));
}

#[test]
fn the_whole_limit_wins_over_a_larger_kind_limit() {
    let limits = Limits {
        total: 300,
        transcode: Some(500),
        ..PLENTY
    };
    assert_eq!(limits.of(transcode::KIND), 300);
    let rig = Rig::with(limits);
    let form = film("a");
    let viewer = rig.open(&form);
    for n in 0..5 {
        viewer.writer().put(piece(Picture, n), vec![0; 100]);
    }
    rig.settle();
    assert_eq!(rig.on_disk(), 300);
    // And a kind limit below the whole one counts
    let less = Limits {
        total: 500,
        transcode: Some(200),
        ..PLENTY
    };
    assert_eq!(less.of(transcode::KIND), 200);
    let rig = Rig::with(less);
    fill(&rig, "a", 0..5);
    assert_eq!(rig.on_disk(), 200);
}

#[test]
fn room_is_made_from_the_least_recently_used_whole_and_only_as_much_as_needed() {
    let rig = Rig::with(at_most(1000));
    let old = fill(&rig, "old", 0..3);
    rig.later(10);
    let middle = fill(&rig, "middle", 0..3);
    rig.later(10);
    let new = fill(&rig, "new", 0..3);
    // 900 of 1000 bytes. One more piece fits.
    rig.later(10);
    let more = film("more");
    let viewer = rig.open(&more);
    viewer.writer().put(piece(Picture, 0), vec![0; 100]);
    rig.settle();
    assert_eq!(rig.on_disk(), 1000);
    assert_eq!(rig.files(&old).len(), 3);
    // The next one does not: the oldest goes, whole, and nothing else
    viewer.writer().put(piece(Picture, 1), vec![0; 100]);
    rig.settle();
    assert_eq!(rig.on_disk(), 800);
    assert!(!rig.group_folder(&old).exists());
    assert_eq!(rig.written_use(&old), None);
    assert_eq!(rig.files(&middle).len(), 3);
    assert_eq!(rig.files(&new).len(), 3);
}

#[test]
fn an_open_or_pinned_group_is_never_displaced_and_the_piece_is_served_from_memory() {
    let mut rig = Rig::with(at_most(600));
    let watched = fill(&rig, "watched", 0..3);
    let pinned = fill(&rig, "pinned", 0..3);
    // Pinning has no handle yet: put it in the table and start again
    rig.stop();
    rusqlite::Connection::open(rig.dir.join("server.db"))
        .unwrap()
        .execute(
            "update cache_groups set pinned=1 where id=?1",
            [pinned.id()],
        )
        .unwrap();
    rig.restart();
    let watching = rig.open(&watched);
    let viewer = rig.open(&film("third"));
    viewer.writer().put(piece(Picture, 0), vec![7; 100]);
    rig.settle();
    assert_eq!(rig.on_disk(), 600);
    assert!(stored(watching.get(&piece(Picture, 0))));
    assert_eq!(rig.files(&pinned).len(), 3);
    let found = viewer.get(&piece(Picture, 0));
    assert!(matches!(found, Some(Piece::Held(_))), "{found:?}");
    assert_eq!(read(found), Some(vec![7; 100]));
    assert!(!rig.group_folder(&film("third")).exists());
    // A lower limit takes neither
    rig.set_limits(at_most(100));
    assert_eq!(rig.on_disk(), 600);
    // Once nobody watches, the watched one may go, and the pinned one still not
    drop(watching);
    drop(viewer);
    rig.set_limits(at_most(100));
    assert_eq!(rig.on_disk(), 300);
    assert_eq!(rig.files(&pinned).len(), 3);
}

#[test]
fn nothing_is_lost_for_a_piece_that_would_not_fit_anyway() {
    let rig = Rig::with(at_most(600));
    let other = fill(&rig, "other", 0..3);
    let viewer = rig.open(&film("large"));
    viewer.writer().put(piece(Picture, 0), vec![0; 700]);
    rig.settle();
    assert_eq!(rig.files(&other).len(), 3);
    assert!(!rig.group_folder(&film("large")).exists());
}

/// The owner's example: a film in 480p of which the first and the last quarter are cached, room for
/// 60 of its 100 pieces, and somebody who jumps to the middle
#[test]
fn a_viewer_jumps_into_the_middle_of_a_film_cached_at_both_ends() {
    let mut rig = Rig::new();
    let form = film("a");
    let size = 1000;
    let bytes = |n: usize| vec![n as u8; size];
    let viewer = rig.open(&form);
    viewer.writer().put(start(Picture), b"start".to_vec());
    for n in (0..25).chain(75..100) {
        viewer.writer().put(piece(Picture, n), bytes(n));
    }
    drop(viewer);
    rig.set_limits(at_most(60 * size as u64 + 5));
    assert_eq!(rig.on_disk(), 50 * size as u64 + 5);

    let viewer = rig.open(&form);
    let writer = viewer.writer();
    writer.put(start(Picture), b"start".to_vec());
    for n in 50..75 {
        assert!(viewer.get(&piece(Picture, n)).is_none(), "{n}");
        writer.put(piece(Picture, n), bytes(n));
        rig.settle();
        let found = viewer.get(&piece(Picture, n));
        assert_eq!(stored(found), n < 60, "{n}");
        assert_eq!(read(viewer.get(&piece(Picture, n))), Some(bytes(n)), "{n}");
        assert!(rig.on_disk() <= 60 * size as u64 + 5);
    }
    for n in 75..100 {
        assert!(stored(viewer.get(&piece(Picture, n))), "{n}");
    }
    for n in 0..25 {
        assert!(stored(viewer.get(&piece(Picture, n))), "{n}");
    }
    assert_eq!(rig.on_disk(), 60 * size as u64 + 5);
    // The viewer has long passed the pieces that were only in memory
    rig.settle();
    for n in 60..75 {
        assert!(viewer.get(&piece(Picture, n)).is_none(), "{n}");
    }
}

#[test]
fn held_pieces_are_bounded_and_those_passed_are_dropped() {
    let rig = Rig::with(at_most(0));
    let viewer = rig.open(&film("a"));
    let writer = viewer.writer();
    writer.put(start(Picture), b"start".to_vec());
    let size = manager::HELD_MOST / 4;
    viewer.get(&piece(Picture, 10));
    for n in 8..16 {
        writer.put(piece(Picture, n), vec![0; size]);
    }
    rig.settle();
    let held = || -> Vec<usize> {
        (0..20)
            .filter(|n| {
                viewer
                    .opened
                    .pieces
                    .lock()
                    .unwrap()
                    .contains_key(&format!("v-{n:05}.m4s"))
            })
            .collect()
    };
    // Four fit, with a little to spare for the start piece: the two behind the viewer went first,
    // then the furthest ahead
    assert_eq!(held(), [10, 11, 12]);
    assert!(viewer.get(&start(Picture)).is_some());
    // Moving on drops what is passed
    viewer.get(&piece(Picture, 17));
    rig.settle();
    assert_eq!(held(), [12]);
    viewer.get(&piece(Picture, 18));
    rig.settle();
    assert_eq!(held(), [] as [usize; 0]);
}

#[test]
fn with_a_limit_of_nothing_nothing_is_written() {
    for limits in [
        at_most(0),
        Limits {
            transcode: Some(0),
            ..PLENTY
        },
    ] {
        let rig = Rig::with(limits);
        let form = film("a");
        let viewer = rig.open(&form);
        viewer.writer().put(start(Picture), b"start".to_vec());
        viewer.writer().put(piece(Picture, 0), vec![1; 10]);
        rig.settle();
        assert_eq!(read(viewer.get(&piece(Picture, 0))), Some(vec![1; 10]));
        assert!(!folder(&rig.dir).exists());
        assert_eq!(rig.written_use(&form), None);
    }
}

#[test]
fn free_space_is_left_on_the_storage() {
    let limits = Limits {
        spare: 1000,
        ..PLENTY
    };
    let rig = Rig::with(limits);
    let other = fill(&rig, "other", 0..2);
    let viewer = rig.open(&film("a"));
    rig.free.store(1100, Ordering::SeqCst);
    viewer.writer().put(piece(Picture, 0), vec![0; 100]);
    rig.settle();
    assert!(stored(viewer.get(&piece(Picture, 0))), "just enough");
    assert_eq!(rig.files(&other).len(), 2);
    // One byte too little: the other group goes to make it up
    rig.free.store(1099, Ordering::SeqCst);
    viewer.writer().put(piece(Picture, 1), vec![0; 100]);
    rig.settle();
    assert!(stored(viewer.get(&piece(Picture, 1))));
    assert!(!rig.group_folder(&other).exists());
    // Nothing is left to take away
    rig.free.store(900, Ordering::SeqCst);
    viewer.writer().put(piece(Picture, 2), vec![0; 100]);
    rig.settle();
    assert!(matches!(
        viewer.get(&piece(Picture, 2)),
        Some(Piece::Held(_))
    ));
}

/// Many random hand-overs by several viewers, with small limits that change. After each one the
/// files are added up.
#[test]
fn the_files_never_exceed_the_limit() {
    let mut rig = Rig::with(at_most(5000));
    let mut seed = 1u64;
    let mut any = move |below: u64| {
        // A small generator, so that a failure happens again in the same way
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % below
    };
    let mut viewers: Vec<Viewer> = vec![];
    let (mut limit, mut most) = (5000, 0);
    for step in 0..3000 {
        rig.later(1);
        match any(20) {
            0 if viewers.len() < 3 => viewers.push(rig.open(&film(&any(5).to_string()))),
            1 if !viewers.is_empty() => {
                viewers.swap_remove(any(viewers.len() as u64) as usize);
                rig.settle();
            }
            2 => {
                limit = 2000 + any(6000);
                rig.set_limits(at_most(limit));
            }
            _ if viewers.is_empty() => viewers.push(rig.open(&film("first"))),
            _ => {
                let viewer = &viewers[any(viewers.len() as u64) as usize];
                let before = rig.on_disk();
                let name = match any(20) {
                    // Another start piece now and then
                    0 => start(Picture),
                    _ => piece(Picture, any(40) as usize),
                };
                let size = match name.at {
                    Some(_) => 1 + any(700) as usize,
                    None => 1 + any(3) as usize,
                };
                viewer.writer().put(name.clone(), vec![any(2) as u8; size]);
                viewer.get(&name);
                rig.settle();
                let after = rig.on_disk();
                // Lowering a limit below what is watched leaves more than the limit, and then
                // nothing is added
                assert!(
                    after <= limit || after <= before,
                    "step {step}: {after} bytes, {limit} allowed, {before} before"
                );
                most = most.max(after);
            }
        }
    }
    assert!(most > 4000, "the test should have filled the cache: {most}");
}

const DAY: i64 = 24 * 3600;

#[test]
fn reading_one_piece_keeps_the_whole_group_and_an_unused_one_expires() {
    let mut rig = Rig::new();
    let read_one = fill(&rig, "read", 0..3);
    let unread = fill(&rig, "unread", 0..3);
    let pinned = fill(&rig, "pinned", 0..3);
    rig.stop();
    rusqlite::Connection::open(rig.dir.join("server.db"))
        .unwrap()
        .execute(
            "update cache_groups set pinned=1 where id=?1",
            [pinned.id()],
        )
        .unwrap();
    rig.restart();
    rig.later(20 * DAY);
    let viewer = rig.open(&read_one);
    assert!(viewer.get(&piece(Picture, 1)).is_some());
    drop(viewer);
    rig.settle();
    // 31 days after all were made, 11 after the one was read
    rig.later(11 * DAY);
    rig.settle();
    assert_eq!(rig.files(&read_one).len(), 3);
    assert!(!rig.group_folder(&unread).exists());
    assert_eq!(rig.written_use(&unread), None);
    assert_eq!(rig.files(&pinned).len(), 3);
    // 31 days after it was read
    rig.later(20 * DAY);
    rig.settle();
    assert!(!rig.group_folder(&read_one).exists());
    assert_eq!(rig.files(&pinned).len(), 3);
}

#[test]
fn a_group_that_is_watched_does_not_expire() {
    let rig = Rig::new();
    let form = fill(&rig, "a", 0..3);
    let viewer = rig.open(&form);
    rig.later(40 * DAY);
    rig.settle();
    assert!(stored(viewer.get(&piece(Picture, 0))));
}

#[test]
fn a_cleanup_removes_what_has_no_partner_and_half_written_files() {
    let mut rig = Rig::new();
    let kept = fill(&rig, "kept", 0..2);
    let lost = fill(&rig, "lost", 0..2);
    rig.stop();
    // A folder without a row, one for a row that loses its folder, and a half-written file
    let stray = folder(&rig.dir).join(transcode::KIND).join("f".repeat(32));
    fs::create_dir_all(&stray).unwrap();
    fs::write(stray.join("v-00000.m4s"), "x").unwrap();
    fs::write(folder(&rig.dir).join(transcode::KIND).join("junk"), "x").unwrap();
    fs::remove_dir_all(rig.group_folder(&lost)).unwrap();
    fs::write(rig.group_folder(&kept).join(".v-00002.m4s.part"), "half").unwrap();
    rig.restart();
    rig.settle();
    assert_eq!(rig.files(&kept), ["v-00000.m4s", "v-00001.m4s"]);
    assert!(!stray.exists());
    assert_eq!(rig.written_use(&lost), None);
    assert!(rig.written_use(&kept).is_some());
    assert_eq!(rig.on_disk(), 200);
}

#[test]
fn sizes_are_counted_before_the_first_piece_is_written() {
    let mut rig = Rig::with(at_most(1000));
    for n in 0..9 {
        fill(&rig, &n.to_string(), 0..1);
        rig.later(1);
    }
    rig.again();
    let viewer = rig.open(&film("new"));
    for n in 0..5 {
        viewer.writer().put(piece(Picture, n), vec![0; 100]);
    }
    rig.settle();
    assert_eq!(rig.on_disk(), 1000);
}

#[test]
fn pieces_of_a_film_that_was_replaced_are_dropped() {
    let mut rig = Rig::new();
    let form = film("a");
    let source = rig.dir.join("film");
    let time = |seconds: u64| std::time::UNIX_EPOCH + Duration::from_secs(seconds);
    let write = |size: usize, byte_in_middle: u8, seconds: u64| {
        let mut bytes = vec![1; size];
        bytes[size / 2] = byte_in_middle;
        fs::write(&source, bytes).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&source).unwrap();
        file.set_modified(time(seconds)).unwrap();
    };
    // The pieces that are there after the group was opened, having put one in if there was none
    let opened = |rig: &Rig| {
        let viewer = rig.open(&form);
        let there = viewer.get(&piece(Picture, 0)).is_some();
        viewer.writer().put(piece(Picture, 0), vec![1; 10]);
        drop(viewer);
        rig.settle();
        there
    };
    write(300_000, 1, 1000);
    assert!(!opened(&rig));
    assert!(opened(&rig), "nothing changed");
    // Same size and time: trusted, without reading it
    write(300_000, 2, 1000);
    assert!(opened(&rig), "same size and time");
    // Another time, the same content as when the group was made
    write(300_000, 1, 2000);
    assert!(opened(&rig), "same content");
    let noted = |rig: &Rig| -> String {
        rusqlite::Connection::open(rig.dir.join("server.db"))
            .unwrap()
            .query_row(
                "select facts from cache_groups where id=?1",
                [form.id()],
                |r| r.get(0),
            )
            .unwrap()
    };
    let second = crate::util::to_ticks(time(2000));
    assert!(noted(&rig).contains(&format!("\"modified\":{second}")));
    // The new time was stored: it stays after a restart
    rig.again();
    assert!(opened(&rig), "after a restart");
    // Another time and other content
    write(300_000, 3, 3000);
    assert!(!opened(&rig), "other content");
    // Another size
    write(300_001, 3, 3000);
    assert!(!opened(&rig), "other size");
    assert!(rig.cache.open(&form, &rig.dir.join("not there")).is_err());
}

#[test]
fn a_maker_of_the_old_film_is_not_listened_to() {
    let rig = Rig::new();
    let form = film("a");
    let old = rig.open(&form);
    old.writer().put(piece(Picture, 0), vec![1; 10]);
    rig.settle();
    fs::write(rig.dir.join("film"), "another film").unwrap();
    let new = rig.open(&form);
    old.writer().put(piece(Picture, 1), vec![1; 10]);
    new.writer().put(piece(Picture, 2), vec![2; 10]);
    rig.settle();
    assert_eq!(rig.files(&form), ["v-00002.m4s"]);
    assert!(old.get(&piece(Picture, 0)).is_none());
}

#[test]
fn the_limits_of_the_settings() {
    let mut c = crate::config::Config::default();
    let gb = 1 << 30;
    let limits = Limits::from_config(&c);
    assert_eq!(
        limits,
        Limits {
            total: 5 * gb,
            transcode: None,
            days: 30,
            spare: 2 * gb
        }
    );
    assert_eq!(limits.of(transcode::KIND), 5 * gb);
    c.cache_gb = 3;
    c.cache_transcode_gb = Some(5);
    assert_eq!(Limits::from_config(&c).of(transcode::KIND), 3 * gb);
}

#[test]
fn everything_of_an_owner_can_be_forgotten() {
    let rig = Rig::new();
    let gone = fill(&rig, "gone", 0..2);
    let watched = fill(&rig, "watched", 0..2);
    let kept = fill(&rig, "kept", 0..2);
    let viewer = rig.open(&watched);
    rig.cache.forget_owner("gone");
    rig.settle();
    assert!(!rig.group_folder(&gone).exists());
    assert_eq!(rig.written_use(&gone), None);
    assert_eq!(rig.files(&kept).len(), 2);
    rig.cache.keep_only(["kept".to_string()].into());
    rig.settle();
    assert!(!rig.group_folder(&watched).exists());
    assert!(viewer.get(&piece(Picture, 0)).is_none());
    assert_eq!(rig.files(&kept).len(), 2);
}

#[test]
fn a_table_that_cannot_be_read_deletes_nothing() {
    let mut rig = Rig::new();
    let kept = fill(&rig, "a", 0..2);
    rig.stop();
    // A table of another shape, as if something went badly wrong
    rusqlite::Connection::open(rig.dir.join("server.db"))
        .unwrap()
        .execute_batch("alter table cache_groups rename column pinned to other")
        .unwrap();
    rig.restart();
    // Also the film that has files is opened, gets two different start pieces and is left
    let again = rig.open(&kept);
    assert!(again.get(&piece(Picture, 0)).is_none());
    again.writer().put(start(Picture), b"one".to_vec());
    again.writer().put(start(Picture), b"two".to_vec());
    drop(again);
    rig.cache.forget_owner("a");
    let viewer = rig.open(&film("b"));
    viewer.writer().put(piece(Picture, 0), vec![0; 100]);
    rig.settle();
    assert_eq!(rig.files(&kept), ["v-00000.m4s", "v-00001.m4s"]);
    assert!(matches!(
        viewer.get(&piece(Picture, 0)),
        Some(Piece::Held(_))
    ));
}

#[test]
fn a_clock_set_back_does_not_stop_the_last_use_from_being_written() {
    let rig = Rig::new();
    let form = film("a");
    let viewer = rig.open(&form);
    viewer.writer().put(piece(Picture, 0), vec![1; 10]);
    rig.settle();
    rig.later(-1000);
    viewer.get(&piece(Picture, 0));
    drop(viewer);
    rig.settle();
    assert_eq!(rig.written_use(&form), Some(BEGIN - 1000));
}

#[test]
fn an_expired_group_goes_first_and_only_it_when_that_is_enough() {
    let rig = Rig::with(Limits {
        total: 600,
        days: 1,
        ..PLENTY
    });
    let expired = fill(&rig, "expired", 0..3);
    rig.later(DAY / 2);
    let other = fill(&rig, "other", 0..3);
    // A day after the first was made it has not expired yet, and the daily cleanup runs now
    rig.later(DAY / 2);
    rig.settle();
    rig.settle();
    assert_eq!(rig.on_disk(), 600);
    // A second later it has, and no cleanup is due
    rig.later(1);
    let viewer = rig.open(&film("new"));
    viewer.writer().put(piece(Picture, 0), vec![0; 100]);
    rig.settle();
    assert!(!rig.group_folder(&expired).exists());
    assert_eq!(rig.files(&other).len(), 3);
    assert_eq!(rig.on_disk(), 400);
}

/// What the program itself asks does not say where the viewer is: held pieces stay
#[test]
fn asking_whether_a_piece_is_there_does_not_move_the_viewer() {
    let rig = Rig::with(at_most(0));
    let form = film("a");
    let viewer = rig.open(&form);
    let writer = viewer.writer();
    writer.put(piece(Picture, 0), vec![0; 10]);
    rig.settle();
    assert!(viewer.has(&piece(Picture, 0)));
    assert!(!viewer.has(&piece(Picture, 1)));
    assert!(!viewer.has(&piece(Picture, 50)));
    rig.settle();
    assert!(viewer.has(&piece(Picture, 0)));
    // The player asking far ahead does move the viewer
    assert!(viewer.get(&piece(Picture, 50)).is_none());
    rig.settle();
    assert!(!viewer.has(&piece(Picture, 0)));
}

#[test]
fn a_stored_piece_whose_file_is_gone_can_be_handed_over_again() {
    let rig = Rig::new();
    let form = film("a");
    let viewer = rig.open(&form);
    let writer = viewer.writer();
    writer.put(piece(Picture, 0), vec![0; 10]);
    rig.settle();
    // Still there: nothing changes
    viewer.lost(&piece(Picture, 0));
    rig.settle();
    assert!(viewer.has(&piece(Picture, 0)));
    fs::remove_file(rig.group_folder(&form).join("v-00000.m4s")).unwrap();
    viewer.lost(&piece(Picture, 0));
    rig.settle();
    assert!(!viewer.has(&piece(Picture, 0)));
    writer.put(piece(Picture, 0), vec![0; 10]);
    rig.settle();
    assert!(stored(viewer.get(&piece(Picture, 0))));
    assert_eq!(rig.on_disk(), 10);
}
