//! Converting a film's sound with FFmpeg: what to ask it for, and how to take apart what it writes.
//! The picture is copied as it is.
//!
//! FFmpeg writes a fragmented MP4 to its standard output. Its times are those of the film, moved
//! `SHIFT` seconds later, and do not start again at zero after a seek.
use crate::probe::{be, boxes, find, mp4_number, timing};
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;

/// Added to every time in the output. The first sound of a film starts a moment before 0 (the AAC
/// encoder needs a run-up), and MP4 has no way to say "before 0".
pub const SHIFT: f64 = 10.0;

/// The kinds of file that can be converted
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Container {
    Matroska,
    Mp4,
}

/// One run of FFmpeg over one film
pub struct Job<'a> {
    pub input: &'a Path,
    pub container: Container,
    /// Where to start, in seconds of the film; see `start_for`
    pub start: f64,
    /// Which sound, counting the sound tracks only, from 0
    pub sound: usize,
    /// The picture's codec, as the probe names it
    pub video: &'a str,
}

/// Where to tell a run to start so that it makes everything from the keyframe at `cut` on.
/// `previous` is the keyframe before that one. Asking for a moment after it is what makes FFmpeg
/// begin there: asked for a keyframe's own time it may begin at the one before. What comes ahead of
/// the cut is dropped afterwards, along with the sound the encoder needs to get going.
pub fn start_for(previous: Option<f64>, cut: f64) -> f64 {
    match previous {
        Some(previous) if previous > 0.0 => previous + ((cut - previous) / 2.0).clamp(0.0, 0.5),
        _ => 0.0,
    }
}

/// FFmpeg's arguments, without the program's name. No shell is involved, and the film is named so
/// that nothing in its name is taken for anything else.
pub fn arguments(job: &Job) -> Vec<OsString> {
    fn add(all: &mut Vec<OsString>, some: &[&str]) {
        all.extend(some.iter().map(OsString::from));
    }
    let mut all = vec![];
    add(
        &mut all,
        &["-hide_banner", "-nostdin", "-loglevel", "error"],
    );
    add(&mut all, &["-protocol_whitelist", "file,pipe"]);
    let kind = match job.container {
        Container::Matroska => "matroska",
        Container::Mp4 => "mov",
    };
    add(&mut all, &["-f", kind]);
    // From the beginning means not seeking at all: "seek to 0" loses the first sound of some films
    if job.start > 0.0 {
        let start = format!("{:.6}", job.start);
        add(&mut all, &["-ss", &start, "-noaccurate_seek"]);
    }
    let mut input = OsString::from("file:");
    input.push(std::path::absolute(job.input).unwrap_or_else(|_| job.input.into()));
    add(&mut all, &["-i"]);
    all.push(input);
    let sound = format!("0:a:{}", job.sound);
    add(&mut all, &["-map", "0:V:0", "-map", &sound, "-sn", "-dn"]);
    add(&mut all, &["-map_metadata", "-1", "-map_chapters", "-1"]);
    add(&mut all, &["-c:v", "copy"]);
    // The name for HEVC that Apple's players and browsers ask for
    if job.video == "hevc" {
        add(&mut all, &["-tag:v", "hvc1"]);
    }
    add(&mut all, &["-c:a", "aac", "-ac", "2", "-b:a", "192k"]);
    // Keep the film's own times
    add(&mut all, &["-copyts", "-start_at_zero"]);
    add(&mut all, &["-avoid_negative_ts", "disabled"]);
    let shift = SHIFT.to_string();
    add(&mut all, &["-output_ts_offset", &shift]);
    add(&mut all, &["-max_muxing_queue_size", "2048"]);
    add(&mut all, &["-f", "mp4", "-movflags"]);
    add(
        &mut all,
        &["+frag_keyframe+empty_moov+default_base_moof+frag_discont+negative_cts_offsets"],
    );
    add(&mut all, &["pipe:1"]);
    all
}

/// Far above any real start piece, description of a fragment, and fragment: thirty seconds of the
/// largest films between two keyframes
const DESCRIPTION: u64 = 16 << 20;
const DATA: u64 = 512 << 20;

/// A stretch of the output that starts with a keyframe: `moof` and `mdat`
pub struct Fragment {
    pub bytes: Vec<u8>,
    /// When its first picture is shown, in seconds of the film. None when it holds only sound.
    pub at: Option<f64>,
}

/// Takes FFmpeg's output apart as it arrives
pub struct Splitter<R> {
    from: R,
    /// The number the picture's track has in the output, and its units in a second
    picture: (u64, f64),
}

fn broken(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// One box of the output, as it arrived
struct Atom {
    name: [u8; 4],
    /// The whole box
    bytes: Vec<u8>,
    /// Where its contents begin
    head: usize,
}

/// The next box, or None at the end of the output. Ending in the middle of a box is an error.
fn next_box(from: &mut impl Read) -> io::Result<Option<Atom>> {
    let mut bytes = vec![];
    from.by_ref().take(8).read_to_end(&mut bytes)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let cut_short = || io::Error::from(io::ErrorKind::UnexpectedEof);
    if bytes.len() < 8 {
        return Err(cut_short());
    }
    let mut size = be(&bytes[..4]);
    let name: [u8; 4] = [bytes[4], bytes[5], bytes[6], bytes[7]];
    let mut head = 8;
    if size == 1 {
        from.by_ref().take(8).read_to_end(&mut bytes)?;
        size = be(bytes.get(8..16).ok_or_else(cut_short)?);
        head = 16;
    }
    let limit = if &name == b"mdat" { DATA } else { DESCRIPTION };
    if size < head as u64 || size > limit {
        return Err(broken("a box of an impossible size"));
    }
    // Read as far as the box goes; memory grows only with what really arrives
    let rest = size - head as u64;
    if from.by_ref().take(rest).read_to_end(&mut bytes)? as u64 != rest {
        return Err(cut_short());
    }
    Ok(Some(Atom { name, bytes, head }))
}

impl<R: Read> Splitter<R> {
    /// Reads the start piece, `ftyp` and `moov`, which players need before any fragment
    pub fn new(mut from: R) -> io::Result<(Vec<u8>, Splitter<R>)> {
        let mut start = vec![];
        // Only a few boxes can come before `moov`
        for _ in 0..8 {
            let Some(Atom { name, bytes, head }) = next_box(&mut from)? else {
                break;
            };
            if &name == b"moof" || &name == b"mdat" || start.len() as u64 > DESCRIPTION {
                break;
            }
            let picture = (&name == b"moov")
                .then(|| picture_of(&bytes[head..]))
                .flatten();
            start.extend(bytes);
            if &name == b"moov" {
                let picture = picture.ok_or_else(|| broken("no picture in the output"))?;
                return Ok((start, Splitter { from, picture }));
            }
        }
        Err(broken("the output does not start as an MP4 file"))
    }

    /// The next fragment, or None when FFmpeg has no more. Anything else it writes is skipped.
    pub fn next(&mut self) -> io::Result<Option<Fragment>> {
        let (mut bytes, at) = loop {
            let Some(Atom { name, bytes, head }) = next_box(&mut self.from)? else {
                return Ok(None);
            };
            if &name == b"moof" {
                let at = self.shown_at(&bytes[head..])?;
                break (bytes, at);
            }
        };
        match next_box(&mut self.from)? {
            Some(data) if &data.name == b"mdat" => bytes.extend(data.bytes),
            _ => return Err(broken("a fragment without its data")),
        }
        Ok(Some(Fragment { bytes, at }))
    }

    /// When the first picture of a `moof` is shown
    fn shown_at(&self, moof: &[u8]) -> io::Result<Option<f64>> {
        let (track, scale) = self.picture;
        for (name, traf) in boxes(moof) {
            let number = find(traf, &[b"tfhd"]).and_then(|h| h.get(4..8));
            if name != b"traf" || number.map(be) != Some(track) {
                continue;
            }
            let Some(later) = first_offset(traf) else {
                return Err(broken("a fragment that does not say when it starts"));
            };
            let decoded = decode_time(traf).ok_or_else(|| broken("a fragment without its time"))?;
            let shown = decoded.saturating_add(later);
            return Ok(Some(shown as f64 / scale - SHIFT));
        }
        Ok(None)
    }
}

/// The track number of the picture and its units in a second, from `moov`
fn picture_of(moov: &[u8]) -> Option<(u64, f64)> {
    let trak = boxes(moov).into_iter().find(|(name, trak)| {
        *name == b"trak"
            && find(trak, &[b"mdia", b"hdlr"]).and_then(|h| h.get(8..12)) == Some(b"vide")
    })?;
    let scale = timing(find(trak.1, &[b"mdia", b"mdhd"])?)?.0;
    (scale > 0).then(|| (mp4_number(trak.1), scale as f64))
}

/// `tfdt`: when the first sample of a track's part of a fragment is decoded
fn decode_time(traf: &[u8]) -> Option<i64> {
    let b = find(traf, &[b"tfdt"])?;
    // A time before 0 is written as a very large number, which reads back as negative
    match b.first()? {
        1 => Some(be(b.get(4..12)?) as i64),
        _ => Some(be(b.get(4..8)?) as i64),
    }
}

/// `trun`: how much later than decoded the first sample is shown
fn first_offset(traf: &[u8]) -> Option<i64> {
    let run = find(traf, &[b"trun"])?;
    let flags = be(run.get(1..4)?);
    if be(run.get(4..8)?) == 0 {
        return None;
    }
    if flags & 0x800 == 0 {
        return Some(0);
    }
    // Ahead of the first sample's offset: the data's place, the first sample's flags, and then its
    // own length, size and flags, each only when the run says so
    let fields = [0x001, 0x004, 0x100, 0x200, 0x400];
    let at = 8 + 4 * fields.iter().filter(|f| flags & **f != 0).count();
    let offset = be(run.get(at..at + 4)?) as u32;
    Some(i64::from(offset as i32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testfilms::{has_encoder, Films};

    fn job<'a>(input: &'a Path, start: f64, video: &'a str) -> Job<'a> {
        Job {
            input,
            container: Container::Matroska,
            start,
            sound: 1,
            video,
        }
    }
    fn words(job: &Job) -> String {
        let all: Vec<_> = arguments(job)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        all.join(" ")
    }

    pub(super) fn atom(name: &[u8; 4], body: Vec<u8>) -> Vec<u8> {
        let size = (body.len() as u32 + 8).to_be_bytes();
        [size.to_vec(), name.to_vec(), body].concat()
    }
    fn words32(all: &[u32]) -> Vec<u8> {
        all.iter().flat_map(|n| n.to_be_bytes()).collect()
    }
    /// A start piece with a picture as track 1, 1000 units a second, and a sound as track 2
    pub(super) fn start_piece() -> Vec<u8> {
        let trak = |number: u32, kind: &[u8; 4]| {
            let mut handler = vec![0; 12];
            handler[8..12].copy_from_slice(kind);
            let header = words32(&[0, 0, 0, number, 0, 0]);
            let media = words32(&[0, 0, 0, 1000, 0, 0]);
            let mdia = [atom(b"mdhd", media), atom(b"hdlr", handler)].concat();
            atom(
                b"trak",
                [atom(b"tkhd", header), atom(b"mdia", mdia)].concat(),
            )
        };
        let moov = [trak(1, b"vide"), trak(2, b"soun")].concat();
        [atom(b"ftyp", b"isom".to_vec()), atom(b"moov", moov)].concat()
    }
    /// One track's part of a `moof`: two samples, the first shown `later` after `decoded`
    fn traf(track: u32, decoded: i64, later: i32) -> Vec<u8> {
        let header = words32(&[0, track]);
        let time = [vec![1, 0, 0, 0], decoded.to_be_bytes().to_vec()].concat();
        // Data place, first flags, and for each sample: length, size, offset
        let run = words32(&[0x0100_0B05, 2, 100, 0, 40, 9, later as u32, 40, 9, 0]);
        atom(
            b"traf",
            [
                atom(b"tfhd", header),
                atom(b"tfdt", time),
                atom(b"trun", run),
            ]
            .concat(),
        )
    }
    /// A fragment whose picture is shown at `at` seconds, or one of sound alone
    pub(super) fn fragment(at: Option<f64>) -> Vec<u8> {
        let units = |t: f64| ((t + SHIFT) * 1000.0).round() as i64;
        let mut moof = traf(2, -1024, 0);
        if let Some(at) = at {
            // Decoded 80 ms before it would be shown, as with B-frames
            moof.extend(traf(1, units(at) + 80, -80));
        }
        [atom(b"moof", moof), atom(b"mdat", vec![7; 18])].concat()
    }
    /// Everything a splitter makes of some output
    fn taken_apart(output: &[u8]) -> io::Result<(Vec<u8>, Vec<Fragment>)> {
        let (start, mut splitter) = Splitter::new(output)?;
        let mut all = vec![];
        while let Some(fragment) = splitter.next()? {
            all.push(fragment);
        }
        Ok((start, all))
    }

    #[test]
    fn output_is_taken_apart() {
        let output = [
            start_piece(),
            fragment(Some(0.0)),
            atom(b"free", vec![0; 3]),
            fragment(Some(12.34)),
            fragment(None),
            atom(b"mfra", vec![0; 20]),
        ]
        .concat();
        let (start, all) = taken_apart(&output).unwrap();
        assert_eq!(start, start_piece());
        let times: Vec<_> = all.iter().map(|f| f.at).collect();
        assert_eq!(times, [Some(0.0), Some(12.34), None]);
        assert_eq!(all[1].bytes, fragment(Some(12.34)));
    }

    #[test]
    fn broken_output_is_an_error() {
        let whole = [start_piece(), fragment(Some(1.0))].concat();
        // Cut anywhere but between two parts, it is an error or simply ends early; never a panic
        for length in 0..whole.len() {
            let taken = taken_apart(&whole[..length]);
            assert_eq!(taken.is_ok(), length == start_piece().len(), "{length}");
        }
        // Sizes that cannot be: smaller than the box's own head, and far too large
        for size in [[0, 0, 0, 0], [0, 0, 0, 7], [0xFF, 0xFF, 0xFF, 0xF0]] {
            let mut lie = whole.clone();
            lie[..4].copy_from_slice(&size);
            assert!(taken_apart(&lie).is_err());
        }
        let huge = [&[0, 0, 0, 1], &b"mdat"[..], &u64::MAX.to_be_bytes()].concat();
        assert!(taken_apart(&[start_piece(), huge].concat()).is_err());
        // Data without its description, a description without data, no picture at all
        let moof = fragment(Some(1.0));
        let moof = &moof[..moof.len() - 26];
        assert!(taken_apart(&[start_piece(), moof.to_vec()].concat()).is_err());
        assert!(taken_apart(&atom(b"moov", vec![])).is_err());
        assert!(taken_apart(&fragment(Some(1.0))).is_err());
        // Any byte changed
        for at in 0..whole.len() {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut broken = whole.clone();
                broken[at] = value;
                let _ = taken_apart(&broken);
            }
        }
    }

    #[test]
    fn noise_is_not_output() {
        let mut seed = 7u32;
        for length in 0..300 {
            let noise: Vec<u8> = (0..length)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    (seed >> 24) as u8
                })
                .collect();
            assert!(taken_apart(&noise).is_err() || length == 0);
            let _ = taken_apart(&[start_piece(), noise].concat());
        }
    }

    #[test]
    fn what_ffmpeg_is_asked() {
        let film = std::env::temp_dir().join("-odd name; $(x) 'y'.mkv");
        let all = arguments(&job(&film, 0.0, "h264"));
        // The name stays in one piece, and cannot be taken for an option or a protocol
        let input = all.iter().position(|a| a == "-i").unwrap() + 1;
        let mut named = OsString::from("file:");
        named.push(&film);
        assert_eq!(all[input], named);
        let from_the_start = words(&job(&film, 0.0, "h264"));
        assert!(!from_the_start.contains("-ss") && !from_the_start.contains("hvc1"));
        assert!(from_the_start.contains("-map 0:V:0 -map 0:a:1 -sn -dn"));
        assert!(from_the_start.contains("-c:v copy -c:a aac -ac 2"));
        let later = words(&job(&film, 61.5, "hevc"));
        assert!(later.contains("-f matroska -ss 61.500000 -noaccurate_seek -i file:"));
        assert!(later.contains("-c:v copy -tag:v hvc1 -c:a aac"));
    }

    /// Runs the system's FFmpeg as the server will, and takes apart what it writes
    fn converted(film: &Path, start: f64, video: &str) -> (Vec<u8>, Vec<Fragment>) {
        let container = match film.extension().and_then(|e| e.to_str()) {
            Some("mkv") => Container::Matroska,
            _ => Container::Mp4,
        };
        let job = Job {
            input: film,
            container,
            start,
            sound: 0,
            video,
        };
        let done = std::process::Command::new("ffmpeg")
            .args(arguments(&job))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "{film:?} from {start}: {said}");
        taken_apart(&done.stdout).unwrap()
    }

    /// From the start, the middle and near the end, the times are those of the film's own keyframes
    /// and the start piece is always the same
    fn keeps_the_films_times(film: &Path, video: &str) {
        let keys = crate::keyframes::keyframes(film).unwrap();
        let (start_piece, whole) = converted(film, 0.0, video);
        for from in [0, keys.len() / 2, keys.len() - 2] {
            let previous = from.checked_sub(1).map(|n| keys[n]);
            let (start, fragments) = converted(film, start_for(previous, keys[from]), video);
            assert_eq!(start, start_piece, "{film:?}: start piece from {from}");
            let times: Vec<f64> = fragments.iter().filter_map(|f| f.at).collect();
            // It begins no later than asked and misses no keyframe from there on
            assert!(
                times[0] <= keys[from] + 0.0015,
                "{film:?} {from}: {times:?}"
            );
            let wanted = &keys[from..];
            let got: Vec<f64> = times
                .into_iter()
                .filter(|t| *t >= keys[from] - 0.0015)
                .collect();
            assert_eq!(got.len(), wanted.len(), "{film:?} {from}: {got:?} {keys:?}");
            for (a, b) in got.iter().zip(wanted) {
                assert!((a - b).abs() < 0.0015, "{film:?} {from}: {got:?} {keys:?}");
            }
        }
        assert_eq!(whole.iter().filter(|f| f.at.is_some()).count(), keys.len());
    }

    #[test]
    fn real_films_keep_their_times() {
        let Some(films) = Films::new("ffmpeg") else {
            return;
        };
        let eac3: &[&str] = &["-c:a", "eac3"];
        for name in ["pictures.mkv", "pictures.mp4"] {
            keeps_the_films_times(&films.make(name, &[], eac3), "mpeg4");
        }
        // A clock that starts at 100 s, and a picture that starts after the sound
        let late = films.make("late.mkv", &[], &["-output_ts_offset", "100"]);
        keeps_the_films_times(&late, "mpeg4");
        let waits = films.make("waits.mp4", &["-itsoffset", "0.7"], &[]);
        keeps_the_films_times(&waits, "mpeg4");
    }

    /// The codecs people's films use, both with B-frames. Not every FFmpeg can make them.
    #[test]
    fn real_h264_and_hevc_keep_their_times() {
        let Some(films) = Films::new("ffmpeg-codecs") else {
            return;
        };
        let h264 = ["-c:v", "libx264", "-bf", "3", "-g", "12"];
        let hevc = [
            "-c:v",
            "libx265",
            "-x265-params",
            "log-level=none:bframes=3",
        ];
        let hevc = [&hevc[..], &["-g", "12"]].concat();
        for (video, encoder, out) in [("h264", "libx264", &h264[..]), ("hevc", "libx265", &hevc)] {
            if !has_encoder(encoder) {
                eprintln!("note: {video}: skipped, this FFmpeg has no {encoder}");
                continue;
            }
            let film = films.make(&format!("{video}.mkv"), &[], out);
            keeps_the_films_times(&film, video);
        }
    }

    #[test]
    fn a_start_just_after_the_keyframe_before() {
        assert_eq!(start_for(None, 0.0), 0.0);
        assert_eq!(start_for(Some(0.0), 6.0), 0.0);
        assert_eq!(start_for(Some(10.0), 20.0), 10.5);
        assert_eq!(start_for(Some(10.0), 10.5), 10.25);
    }
}
