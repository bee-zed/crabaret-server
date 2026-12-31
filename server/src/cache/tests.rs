//! The cache against real files in a folder of its own, with a clock that the test sets
use super::transcode::{form, piece, start, Quality, Track};
use super::*;
use std::{fs, sync::atomic::AtomicI64};
use Track::{Picture, Sound};

/// Any day will do
const BEGIN: i64 = 1_800_000_000;

struct Rig {
    dir: PathBuf,
    clock: Arc<AtomicI64>,
    cache: Cache,
}
impl Drop for Rig {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
impl Rig {
    fn new() -> Rig {
        let dir = std::env::temp_dir().join(format!("cache-{}", crate::util::random_hex(8)));
        fs::create_dir_all(&dir).unwrap();
        let clock = Arc::new(AtomicI64::new(BEGIN));
        let cache = Self::start(&dir, &clock);
        Rig { dir, clock, cache }
    }
    fn start(dir: &Path, clock: &Arc<AtomicI64>) -> Cache {
        let now = clock.clone();
        let world = World {
            now: Box::new(move || now.load(Ordering::SeqCst)),
        };
        Cache::start(&dir.join("server.db"), folder(dir), world)
    }
    /// As after a restart of the server: a new manager on the same folder and database
    fn again(&mut self) {
        self.stop();
        self.cache = Self::start(&self.dir, &self.clock);
    }
    fn stop(&self) {
        let (reply, done) = oneshot::channel();
        self.cache.send(Message::Stop(reply));
        done.blocking_recv().unwrap();
    }
    /// Waits until the manager has done all it was told
    fn settle(&self) {
        let (reply, done) = oneshot::channel();
        self.cache.send(Message::Settle(reply));
        done.blocking_recv().unwrap();
    }
    fn later(&self, seconds: i64) {
        self.clock.fetch_add(seconds, Ordering::SeqCst);
    }
    fn open(&self, form: &Form) -> Viewer {
        self.cache.open(form).unwrap()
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
            sound: 1,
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
