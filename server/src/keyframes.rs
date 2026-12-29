//! Where a film can be started: the times of its keyframes, read from the file's own index (the Cues
//! of an MKV, the sample tables of an MP4).
//!
//! Times are in seconds on the line FFmpeg's output uses: 0 is where the film starts, the earliest
//! first moment of its picture and sound. These are the times pictures are shown, not decoded.
//!
//! Nothing is guessed: a file without an index that can be trusted gives None. How far apart the
//! keyframes may be is for the caller to judge.
use crate::{
    mkv::Mkv,
    probe::{self, be, boxes, find},
};
use std::fs::File;
use std::path::Path;

/// Above any real film: three hours of pictures that are all keyframes, at 60 a second
const LIMIT: usize = 1_000_000;
const TRACKS: usize = 200;
/// A piece of the playlist is at least this long, in seconds, unless it is the last one
const PIECE: f64 = 6.0;
/// A film with keyframes further apart than this is not cut: a player would have to wait for such
/// a piece, and the server has to hold the whole of it in memory
const GAP: f64 = 32.0;

pub fn keyframes(path: &Path) -> Option<Vec<f64>> {
    let mut times = if probe::is_mkv(path) {
        mkv(path)?
    } else {
        mp4(&probe::moov(&mut File::open(path).ok()?)?)?
    };
    times.sort_by(f64::total_cmp);
    times.dedup();
    (!times.is_empty()).then_some(times)
}

/// Where the pieces of the playlist start, in seconds on the film's time line: the first at 0, and
/// each next one at the first keyframe that lies at least `PIECE` after the start before it.
/// `keyframes`: rising, as `keyframes` gives them; `seconds`: how long the film is. The reason when
/// the film cannot be cut.
pub fn cuts(keyframes: &[f64], seconds: f64) -> Result<Vec<f64>, &'static str> {
    if keyframes.is_empty() || !seconds.is_finite() || seconds <= 0.0 {
        return Err("its index of keyframes cannot be used");
    }
    // Stretches without a keyframe, the beginning and the end of the film among them
    let mut before = 0.0;
    for next in keyframes.iter().copied().chain([seconds]) {
        if next - before > GAP {
            return Err("its keyframes are too far apart to cut it into pieces");
        }
        before = next.max(before);
    }
    let mut cuts = vec![0.0];
    // Never at the first keyframe: there is no picture before it that a piece could hold. The film
    // may start before its picture does.
    for key in &keyframes[1..] {
        // Lengths written in files are not exact: no piece for the last moment of a film
        if *key >= cuts[cuts.len() - 1] + PIECE && *key < seconds - 0.5 {
            cuts.push(*key);
        }
    }
    Ok(cuts)
}

/// Which sound of the file the track with this number is, counting the sound tracks only, from 0,
/// as FFmpeg counts them. Read from the file itself: the list made when the film was scanned passes
/// over a track that it cannot read, and FFmpeg counts that one too.
pub fn sound_ordinal(path: &Path, number: u64) -> Option<usize> {
    if probe::is_mkv(path) {
        let film = Mkv::open(path)?;
        let sounds = film.entries.iter().filter(|e| e.codec.starts_with("A_"));
        sounds.map(|e| e.number).position(|n| n == number)
    } else {
        mp4_sound_ordinal(&probe::moov(&mut File::open(path).ok()?)?, number)
    }
}

fn mp4_sound_ordinal(moov: &[u8], number: u64) -> Option<usize> {
    boxes(moov)
        .into_iter()
        .filter(|(name, trak)| {
            let kind = find(trak, &[b"mdia", b"hdlr"]).and_then(|h| h.get(8..12));
            *name == b"trak" && kind == Some(b"soun")
        })
        .take(TRACKS)
        .position(|(_, trak)| probe::mp4_number(trak) == number)
}

fn mkv(path: &Path) -> Option<Vec<f64>> {
    let mut film = Mkv::open(path)?;
    let picture = film.entries.iter().find(|e| e.codec.starts_with("V_"))?;
    let track = picture.number;
    let cues = film.cue_times(track)?;
    let start = film.first_time()?;
    Some(
        cues.into_iter()
            .map(|t| t.saturating_sub(start) as f64 / 1e7)
            .collect(),
    )
}

/// `moov`: the part of an MP4 file that describes the tracks
fn mp4(moov: &[u8]) -> Option<Vec<f64>> {
    let movie_scale = probe::timing(find(moov, &[b"mvhd"])?)?.0.max(1);
    let mut start = f64::INFINITY;
    let mut picture = None;
    let traks = boxes(moov).into_iter().filter(|b| b.0 == b"trak");
    for (_, trak) in traks.take(TRACKS) {
        let mdia = find(trak, &[b"mdia"])?;
        let kind = find(mdia, &[b"hdlr"])?.get(8..12)?;
        if kind != b"vide" && kind != b"soun" {
            continue;
        }
        let scale = probe::timing(find(mdia, &[b"mdhd"])?)?.0.max(1) as f64;
        let edit = Edit::read(trak, movie_scale)?;
        let tables = find(mdia, &[b"minf", b"stbl"])?;
        // A track without samples has no say
        let Some(first) = first_shown(tables)? else {
            continue;
        };
        // Where the edit list cuts into the track, FFmpeg counts from the first picture it keeps
        let zero = if kind == b"vide" && edit.skip > first {
            first_shown_from(tables, edit.skip)?
        } else {
            edit.skip
        };
        let from = (first - zero).max(0) as f64 / scale;
        start = start.min(edit.wait + from);
        if picture.is_none() && kind == b"vide" {
            picture = Some((tables, scale, zero, edit.wait));
        }
    }
    let (tables, scale, zero, wait) = picture?;
    let times = sync_times(tables)?;
    Some(
        times
            .into_iter()
            .map(|t| (t - zero) as f64 / scale + wait - start)
            .collect(),
    )
}

/// What a track's edit list does to its times
struct Edit {
    /// Seconds of nothing before the track starts
    wait: f64,
    /// How far into the track's own time line it starts, in its own units
    skip: i64,
}
impl Edit {
    /// Understood: waiting, then playing from one place on. None for anything else.
    fn read(trak: &[u8], movie_scale: u64) -> Option<Edit> {
        let mut edit = Edit { wait: 0.0, skip: 0 };
        let Some(list) = find(trak, &[b"edts", b"elst"]) else {
            return Some(edit);
        };
        let long = *list.first()? == 1;
        let size = if long { 20 } else { 12 };
        let entries = table(list, size)?;
        let mut playing = false;
        for e in entries.chunks_exact(size) {
            let (length, from, rate) = if long {
                (be(&e[..8]), be(&e[8..16]) as i64, &e[16..])
            } else {
                (be(&e[..4]), i64::from(be(&e[4..8]) as u32 as i32), &e[8..])
            };
            if playing || be(rate) != 0x0001_0000 {
                return None;
            }
            if from == -1 {
                edit.wait += length as f64 / movie_scale as f64;
            } else if from >= 0 {
                edit.skip = from;
                playing = true;
            } else {
                return None;
            }
        }
        // Only waiting, and then nothing, is not a film
        (playing || edit.wait == 0.0).then_some(edit)
    }
}

/// The entries of a table: after version, flags and the count. None when fewer are there than the
/// count says.
fn table(body: &[u8], size: usize) -> Option<&[u8]> {
    let count = usize::try_from(be(body.get(4..8)?)).ok()?;
    body.get(8..8usize.checked_add(count.checked_mul(size)?)?)
}

/// A table of runs, "so many samples with this value", read forwards
struct Runs<'a> {
    rest: std::slice::Iter<'a, [u8; 8]>,
    /// The first sample of the run at hand, counted from 0
    first: u64,
    count: u64,
    value: u32,
    /// The values of all samples before the run, added up
    before: i64,
}
impl<'a> Runs<'a> {
    fn new(body: &'a [u8]) -> Option<Runs<'a>> {
        Some(Runs {
            rest: table(body, 8)?.as_chunks::<8>().0.iter(),
            first: 0,
            count: 0,
            value: 0,
            before: 0,
        })
    }
    /// Moves on to the run that holds sample `n`; samples must be asked for in rising order. None
    /// past the end of the table.
    fn reach(&mut self, n: u64) -> Option<()> {
        while n >= self.first.checked_add(self.count)? {
            let sum = i64::try_from(self.count.checked_mul(u64::from(self.value))?).ok()?;
            self.before = self.before.checked_add(sum)?;
            self.first += self.count;
            let run = self.rest.next()?;
            self.count = be(&run[..4]);
            self.value = be(&run[4..]) as u32;
        }
        Some(())
    }
}

/// When samples are shown, in the track's units, from the two tables that say so
struct Clock<'a> {
    /// How long each sample lasts
    lengths: Runs<'a>,
    /// How much later than decoded each is shown. Not there when pictures are stored in order.
    later: Option<Runs<'a>>,
}
impl<'a> Clock<'a> {
    fn new(tables: &'a [u8]) -> Option<Clock<'a>> {
        Some(Clock {
            lengths: Runs::new(find(tables, &[b"stts"])?)?,
            later: match find(tables, &[b"ctts"]) {
                Some(body) => Some(Runs::new(body)?),
                None => None,
            },
        })
    }
    fn shown(&mut self, n: u64) -> Option<i64> {
        self.lengths.reach(n)?;
        let inside = (n - self.lengths.first).checked_mul(u64::from(self.lengths.value))?;
        let decoded = self
            .lengths
            .before
            .checked_add(i64::try_from(inside).ok()?)?;
        let later = match &mut self.later {
            Some(runs) => {
                runs.reach(n)?;
                // Signed in newer files, and FFmpeg reads old ones so too
                i64::from(runs.value as i32)
            }
            None => 0,
        };
        decoded.checked_add(later)
    }
}

/// The earliest time among the first samples; Some(None) for a track without samples
fn first_shown(tables: &[u8]) -> Option<Option<i64>> {
    let mut clock = Clock::new(tables)?;
    let mut first = None;
    for n in 0..32 {
        let Some(at) = clock.shown(n) else { break };
        first = Some(first.map_or(at, |first: i64| first.min(at)));
    }
    Some(first)
}

/// The earliest time at or after `from`. Pictures are stored out of order, so a few more are looked
/// at after the first one found.
fn first_shown_from(tables: &[u8], from: i64) -> Option<i64> {
    let mut clock = Clock::new(tables)?;
    let (mut first, mut more) = (None::<i64>, 32);
    for n in 0..LIMIT as u64 {
        let Some(at) = clock.shown(n) else { break };
        if at >= from {
            first = Some(first.map_or(at, |first| first.min(at)));
        }
        if first.is_some() {
            more -= 1;
            if more == 0 {
                break;
            }
        }
    }
    // Nothing left to show after the cut is not a film
    first
}

/// When the keyframes are shown, in the track's units
fn sync_times(tables: &[u8]) -> Option<Vec<i64>> {
    let mut clock = Clock::new(tables)?;
    // Without the list every sample is one
    let Some(list) = find(tables, &[b"stss"]) else {
        let mut times = vec![];
        for n in 0.. {
            let Some(at) = clock.shown(n) else { break };
            if times.len() == LIMIT {
                return None;
            }
            times.push(at);
        }
        return Some(times);
    };
    let numbers = table(list, 4)?;
    if numbers.len() / 4 > LIMIT {
        return None;
    }
    let mut last = 0;
    numbers
        .as_chunks::<4>()
        .0
        .iter()
        .map(|number| {
            // Numbered from 1, and rising
            let number = be(number);
            if number <= last {
                return None;
            }
            last = number;
            clock.shown(number - 1)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testfilms::{packets, Films};

    /// The times must be those of the packets ffprobe marks as keyframes
    fn agrees(film: &Path) {
        let ours = keyframes(film).unwrap_or_else(|| panic!("no index in {film:?}"));
        let (start, packets) = packets(film);
        let mut theirs: Vec<f64> = packets
            .iter()
            .filter(|p| p.key)
            .map(|p| p.pts - start)
            .collect();
        theirs.sort_by(f64::total_cmp);
        assert_eq!(ours.len(), theirs.len(), "{film:?}: {ours:?} {theirs:?}");
        for (a, b) in ours.iter().zip(&theirs) {
            assert!((a - b).abs() < 0.0015, "{film:?}: {ours:?} {theirs:?}");
        }
    }

    #[test]
    fn agrees_with_ffprobe() {
        let Some(films) = Films::new("keyframes") else {
            return;
        };
        // Pictures out of order (B-frames), with a keyframe about every half second
        let mkv = films.make("plain.mkv", &[], &[]);
        let mp4 = films.make("plain.mp4", &[], &[]);
        agrees(&mkv);
        agrees(&mp4);
        // The clock starts at 100 s
        agrees(&films.make("late.mkv", &[], &["-output_ts_offset", "100"]));
        // The picture starts after the sound: an edit list that waits, in MP4
        for name in ["waits.mkv", "waits.mp4"] {
            agrees(&films.make(name, &["-itsoffset", "0.7"], &[]));
        }
        // Cut without converting: an edit list that skips the start, between two pictures
        for at in ["0.7", "0.96", "1.3"] {
            let cut = films.copy(&format!("cut{at}.mp4"), &mp4, &["-ss", at]);
            agrees(&cut);
        }
        // Sound alone has no keyframes to speak of
        let sound = films.copy("sound.mp4", &mp4, &[]);
        let sound = films.copy_without_picture("alone.mp4", &sound);
        assert_eq!(keyframes(&sound), None);
    }

    fn atom(name: &[u8; 4], body: Vec<u8>) -> Vec<u8> {
        let size = (body.len() as u32 + 8).to_be_bytes();
        [size.to_vec(), name.to_vec(), body].concat()
    }
    /// Version and flags, the number of entries, the entries
    fn list(version: u8, entries: &[&[u32]]) -> Vec<u8> {
        let mut b = vec![version, 0, 0, 0];
        b.extend((entries.len() as u32).to_be_bytes());
        for n in entries.iter().flat_map(|e| e.iter()) {
            b.extend(n.to_be_bytes());
        }
        b
    }
    /// A track of 8 pictures at 100 units each, keyframes at the 1st and 5th, in `moov`
    fn moov(extra: Vec<u8>, stss: Option<&[&[u32]]>, ctts: Vec<u8>) -> Vec<u8> {
        let mut header = vec![0; 24];
        header[12..16].copy_from_slice(&1000u32.to_be_bytes());
        let mut handler = vec![0; 12];
        handler[8..12].copy_from_slice(b"vide");
        let mut tables = atom(b"stts", list(0, &[&[8, 100]]));
        tables.extend(ctts);
        if let Some(stss) = stss {
            tables.extend(atom(b"stss", list(0, stss)));
        }
        let mdia = [
            atom(b"mdhd", header.clone()),
            atom(b"hdlr", handler),
            atom(b"minf", atom(b"stbl", tables)),
        ]
        .concat();
        let trak = [extra, atom(b"mdia", mdia)].concat();
        [atom(b"mvhd", header), atom(b"trak", trak)].concat()
    }
    fn edits(entries: &[&[u32]]) -> Vec<u8> {
        atom(b"edts", atom(b"elst", list(0, entries)))
    }
    const SYNC: Option<&[&[u32]]> = Some(&[&[1], &[5]]);
    const NORMAL: u32 = 0x0001_0000;

    #[test]
    fn sample_tables_by_hand() {
        // Shown 200 units after they are decoded, and the edit list takes that off again
        let ctts = atom(b"ctts", list(0, &[&[8, 200]]));
        let plain = edits(&[&[800, 200, NORMAL]]);
        assert_eq!(mp4(&moov(plain, SYNC, ctts.clone())), Some(vec![0.0, 0.4]));
        // Newer files may say "earlier than decoded"
        let ctts = atom(b"ctts", list(1, &[&[4, 0], &[1, -50i32 as u32], &[3, 0]]));
        assert_eq!(mp4(&moov(vec![], SYNC, ctts)), Some(vec![0.0, 0.35]));
        // Cut between two pictures: time 0 is the next one shown
        let between = edits(&[&[800, 250, NORMAL]]);
        let ctts_200 = atom(b"ctts", list(0, &[&[8, 200]]));
        assert_eq!(mp4(&moov(between, SYNC, ctts_200)), Some(vec![-0.1, 0.3]));
        // Waiting is nothing to a film with nothing else: it starts where the picture does
        let waits = edits(&[&[500, u32::MAX, NORMAL], &[800, 0, NORMAL]]);
        assert_eq!(mp4(&moov(waits, SYNC, vec![])), Some(vec![0.0, 0.4]));
        // Without the list of keyframes every picture is one
        assert_eq!(mp4(&moov(vec![], None, vec![])).unwrap().len(), 8);
    }

    #[test]
    fn what_cannot_be_trusted_gives_nothing() {
        let two = edits(&[&[400, 0, NORMAL], &[400, 0, NORMAL]]);
        assert_eq!(mp4(&moov(two, SYNC, vec![])), None);
        let slow = edits(&[&[800, 0, NORMAL / 2]]);
        assert_eq!(mp4(&moov(slow, SYNC, vec![])), None);
        // Keyframes that are not there, out of order, or no number at all
        for stss in [&[&[9u32][..]][..], &[&[5], &[1]], &[&[0]]] {
            assert_eq!(mp4(&moov(vec![], Some(stss), vec![])), None);
        }
        // A table that says it holds far more than it does
        let mut lie = moov(vec![], SYNC, vec![]);
        let at = lie.windows(4).position(|w| w == b"stss").unwrap() + 8;
        lie[at..at + 4].fill(0xFF);
        assert_eq!(mp4(&lie), None);
        // Every sample a keyframe, and billions of them
        let mut many = moov(vec![], None, vec![]);
        let at = many.windows(4).position(|w| w == b"stts").unwrap() + 12;
        many[at..at + 4].fill(0xFF);
        assert_eq!(mp4(&many), None);
    }

    /// Cut short anywhere, or with any byte changed, nothing panics
    #[test]
    fn sounds_are_counted_as_the_file_has_them() {
        let trak = |number: u8, kind: &[u8; 4]| {
            let mut header = vec![0; 16];
            header[15] = number;
            let handler = [&[0; 8][..], kind].concat();
            let mdia = atom(b"mdia", atom(b"hdlr", handler));
            atom(b"trak", [atom(b"tkhd", header), mdia].concat())
        };
        // A picture, a sound, a data track between them, and two more sounds: the first of those
        // has nothing else in it, so a scan passes over it
        let moov = [
            trak(1, b"vide"),
            trak(2, b"soun"),
            trak(3, b"tmcd"),
            trak(4, b"soun"),
            trak(5, b"soun"),
        ]
        .concat();
        for (number, place) in [
            (2, Some(0)),
            (4, Some(1)),
            (5, Some(2)),
            (3, None),
            (9, None),
        ] {
            assert_eq!(mp4_sound_ordinal(&moov, number), place, "track {number}");
        }
    }

    #[test]
    fn films_are_cut_at_keyframes() {
        let every = |seconds: f64, count: u32| -> Vec<f64> {
            (0..count).map(|n| f64::from(n) * seconds).collect()
        };
        // A keyframe every 2 s: every third one. Every 10 s: each one.
        assert_eq!(cuts(&every(2.0, 10), 20.0), Ok(vec![0.0, 6.0, 12.0, 18.0]));
        assert_eq!(cuts(&every(10.0, 3), 30.0), Ok(vec![0.0, 10.0, 20.0]));
        // Uneven ones: the first that is far enough, however far
        let uneven = [0.0, 5.9, 6.1, 9.0, 12.0, 30.0];
        assert_eq!(cuts(&uneven, 40.0), Ok(vec![0.0, 6.1, 30.0]));
        // The picture starts after the sound: the first piece still begins at 0
        assert_eq!(cuts(&[1.5, 3.5, 7.5], 10.0), Ok(vec![0.0, 7.5]));
        assert_eq!(cuts(&[8.0, 14.0], 20.0), Ok(vec![0.0, 14.0]));
        // A keyframe at the very end, or past it, is no start of a piece
        assert_eq!(cuts(&[0.0, 6.0, 12.0], 12.2), Ok(vec![0.0, 6.0]));
        assert_eq!(cuts(&[0.0, 6.0, 12.0], 9.0), Ok(vec![0.0, 6.0]));
    }

    #[test]
    fn films_that_cannot_be_cut() {
        let far = "its keyframes are too far apart to cut it into pieces";
        assert_eq!(cuts(&[0.0, 40.0], 50.0), Err(far));
        // At the beginning and at the end too
        assert_eq!(cuts(&[40.0, 41.0], 50.0), Err(far));
        assert_eq!(cuts(&[0.0, 2.0], 50.0), Err(far));
        let unusable = "its index of keyframes cannot be used";
        assert_eq!(cuts(&[], 50.0), Err(unusable));
        assert_eq!(cuts(&[0.0], 0.0), Err(unusable));
        assert_eq!(cuts(&[0.0], f64::NAN), Err(unusable));
    }

    #[test]
    fn damaged_files_do_not_panic() {
        let ctts = atom(b"ctts", list(0, &[&[8, 200]]));
        let whole = moov(edits(&[&[800, 200, NORMAL]]), SYNC, ctts);
        let file = atom(b"moov", whole);
        let dir = std::env::temp_dir().join(format!("keyframes-broken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut films = vec![file];
        if let Some(made) = Films::new("keyframes-damaged") {
            films.push(std::fs::read(made.make("small.mkv", &[], &[])).unwrap());
            films.push(std::fs::read(made.make("small.mp4", &[], &[])).unwrap());
        }
        let path = dir.join("x");
        for film in films {
            // Every length for a small file, a few hundred for a larger one
            let step = (film.len() / 700).max(1);
            for length in (0..film.len()).step_by(step) {
                std::fs::write(&path, &film[..length]).unwrap();
                keyframes(&path);
            }
            for at in (0..film.len()).step_by(step) {
                for value in [0, 1, 0x7F, 0xFF] {
                    let mut broken = film.clone();
                    broken[at..].iter_mut().take(4).for_each(|b| *b = value);
                    std::fs::write(&path, &broken).unwrap();
                    keyframes(&path);
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
