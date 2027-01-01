//! Converting a film with FFmpeg: what to ask it for, and how to take apart what it writes. Either
//! the sound alone is converted and the picture is copied as it is, or both are converted, the
//! picture to a smaller H.264 one with x264 (see `Picture`).
//!
//! FFmpeg writes a fragmented MP4 to its standard output. Its times are those of the film, moved
//! `SHIFT` seconds later, and do not start again at zero after a seek.
use crate::platform;
use crate::probe::{be, boxes, find, mp4_number, timing};
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};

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
    /// Where to start, in seconds of the film; see `start_for`, and `start_of_picture` when the
    /// picture is converted
    pub start: f64,
    /// Which sound, counting the sound tracks only, from 0. None for a film without sound.
    pub sound: Option<usize>,
    /// The picture's codec, as the probe names it
    pub video: &'a str,
    /// What the picture is converted into. None: it is copied as it is.
    pub picture: Option<&'a Picture>,
}

/// The settings that a converted picture is made with, as a number in the cache's key. Raise it
/// whenever `arguments` changes what the pieces hold for the same film and size: the preset, the crf,
/// the key pictures, the sound's format. Otherwise old pieces would be served beside new ones.
pub const PICTURE_SETTINGS: u32 = 1;

/// A smaller H.264 picture made by x264
#[derive(Debug)]
pub struct Picture {
    /// The size the film's picture gets, as it is stored in the file. A film that is turned on its
    /// side by a note in the file is turned by FFmpeg, and gets these two swapped.
    pub width: u32,
    pub height: u32,
    /// The most picture bits a second
    pub bit_rate: u32,
    /// Where key pictures go, in seconds of the film, rising: the starts of the pieces. There are
    /// no others, so that every fragment FFmpeg writes is one piece. The first picture of a run is
    /// a key picture in any case.
    pub keys: Vec<f64>,
}

/// How far before its first piece a run that converts the picture begins, in seconds. The sound's
/// encoder needs a run-up, and what is made of this stretch is dropped.
const RUN_UP: f64 = 0.5;
/// How much earlier than a piece's start a key picture is asked for: files keep times to the
/// thousandth of a second, and a picture must not miss its piece by a rounding
const KEY_SLACK: f64 = 0.0015;

/// Where to tell a run that converts the picture to start, so that it makes everything from `cut`
/// on. FFmpeg seeks exactly then. The AAC encoder puts 1024 samples in a frame: starting on a whole
/// number of frames gives every run the same ones, so pieces of two runs join without a gap or an
/// overlap in the sound. `rate`: the sound's samples a second, 0 when there is none or it is not known.
pub fn start_of_picture(cut: f64, rate: u32) -> f64 {
    let start = cut - RUN_UP;
    if start <= 0.0 {
        return 0.0;
    }
    if rate == 0 {
        return start;
    }
    let frame = 1024.0 / f64::from(rate);
    (start / frame).floor() * frame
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

/// How FFmpeg is started, whatever it is asked. It gets nothing to read on its standard input,
/// which is the server's own, and nothing of the server's environment, which may hold keys.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env_clear().stdin(Stdio::null());
    for name in [
        "PATH",
        "LD_LIBRARY_PATH",
        "SystemRoot",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    platform::no_window(&mut command);
    command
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
        add(&mut all, &["-ss", &start]);
        // A copied picture can only begin at one of its key pictures
        if job.picture.is_none() {
            add(&mut all, &["-noaccurate_seek"]);
        }
    }
    let mut input = OsString::from("file:");
    input.push(std::path::absolute(job.input).unwrap_or_else(|_| job.input.into()));
    add(&mut all, &["-i"]);
    all.push(input);
    add(&mut all, &["-map", "0:V:0"]);
    if let Some(sound) = job.sound {
        add(&mut all, &["-map", &format!("0:a:{sound}")]);
    }
    add(&mut all, &["-sn", "-dn"]);
    add(&mut all, &["-map_metadata", "-1", "-map_chapters", "-1"]);
    match job.picture {
        Some(picture) => add_picture(&mut all, picture),
        None => {
            add(&mut all, &["-c:v", "copy"]);
            // The name for HEVC that Apple's players and browsers ask for
            if job.video == "hevc" {
                add(&mut all, &["-tag:v", "hvc1"]);
            }
        }
    }
    if job.sound.is_some() {
        add(&mut all, &["-c:a", "aac", "-ac", "2", "-b:a", "192k"]);
    }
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

/// How the picture is converted
fn add_picture(all: &mut Vec<OsString>, picture: &Picture) {
    let mut add = |some: &[&str]| all.extend(some.iter().map(OsString::from));
    let (width, height) = (picture.width, picture.height);
    // `iw` and `ih` are the picture's size as it arrives here: swapped, when it was turned
    let kept = format!("eq(gt(iw,ih),gt({width},{height}))");
    // The scaler keeps the film's shape: where the numbers do not fit it exactly, it says so in the
    // output. `yuv420p` is what every player shows; also a 10-bit film gets 8 bits.
    let filter = format!(
        "scale=w='if({kept},{width},{height})':h='if({kept},{height},{width})',format=yuv420p"
    );
    add(&["-vf", &filter]);
    // The preset and quality that Jellyfin uses, held to the size's bit rate as Jellyfin does it
    add(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "23"]);
    let most = picture.bit_rate.to_string();
    let buffer = (u64::from(picture.bit_rate) * 2).to_string();
    add(&["-maxrate", &most, "-bufsize", &buffer]);
    // The film's own times. Left to itself FFmpeg rounds them to whole frames of the usual rate,
    // which moves a picture that starts late or comes at uneven times.
    add(&["-enc_time_base:v", "1/90000"]);
    // No key pictures of x264's own, neither by count nor at a change of scene
    add(&["-g", "100000", "-sc_threshold", "0", "-forced-idr", "1"]);
    let keys: Vec<String> = picture
        .keys
        .iter()
        .map(|key| format!("{:.6}", (key - KEY_SLACK).max(0.0)))
        .collect();
    if !keys.is_empty() {
        add(&["-force_key_frames", &keys.join(",")]);
    }
}

/// Far above any real start piece and description of a fragment
const DESCRIPTION: u64 = 16 << 20;
/// The most that one fragment, or one piece gathered from several, may take in memory. A film whose
/// pieces would come near it is not converted in the first place.
pub const DATA: u64 = 256 << 20;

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

/// How far a fragment's time may be from the keyframe list's and still be that keyframe: MKV keeps
/// times to the thousandth of a second
const NEAR: f64 = 0.002;

/// Puts the fragments of one run together into the pieces of the playlist. Every piece from the
/// wanted one to the last is given out once, in order; one that the film turns out to have nothing
/// for is empty.
pub struct Pieces {
    /// Where each piece starts, in seconds of the film, rising. The first starts at 0 and takes
    /// everything before the second.
    cuts: Vec<f64>,
    /// The first piece this run is for. What comes before it is dropped.
    first: usize,
    /// The piece being gathered, and what there is of it
    number: usize,
    gathered: Vec<u8>,
    /// Whether a picture from before the first piece has been seen, and one from it or later
    early: bool,
    reached: bool,
    /// Whether the run seeked exactly, so that it cannot have begun too late
    exact: bool,
}

impl Pieces {
    pub fn new(cuts: Vec<f64>, first: usize) -> Pieces {
        Pieces {
            cuts,
            first,
            number: first,
            gathered: vec![],
            early: false,
            reached: false,
            exact: false,
        }
    }

    /// For a run that converts the picture: it begins at the picture it is told, never later, so a
    /// first picture after its piece's start is the film's own gap
    pub fn exact(mut self) -> Pieces {
        self.exact = true;
        self
    }

    /// For a run that writes one fragment for each piece, asked after `add`: the piece that is
    /// being gathered is whole, without waiting for the next fragment to show it
    pub fn hand_over(&mut self) -> Option<(usize, Vec<u8>)> {
        if !self.reached || self.gathered.is_empty() {
            return None;
        }
        self.number += 1;
        Some((self.number - 1, std::mem::take(&mut self.gathered)))
    }

    /// Takes the next fragment and gives the pieces that are complete with it, with their numbers.
    /// An error when the run began too late to make its first piece.
    pub fn add(&mut self, fragment: Fragment) -> io::Result<Vec<(usize, Vec<u8>)>> {
        let mut done = vec![];
        if let Some(at) = fragment.at {
            let number = self
                .cuts
                .partition_point(|cut| *cut <= at + NEAR)
                .saturating_sub(1);
            if number < self.first {
                self.early = true;
                return Ok(done);
            }
            // With nothing dropped, nothing shows that the piece's own beginning was not missed
            let late = self.cuts.get(self.first).is_some_and(|cut| at > cut + NEAR);
            if self.first > 0 && !self.exact && !self.early && !self.reached && late {
                return Err(broken("the run began after the piece it is for"));
            }
            self.reached = true;
            while self.number < number {
                done.push((self.number, std::mem::take(&mut self.gathered)));
                self.number += 1;
            }
        } else if self.first > 0 && !self.reached {
            return Ok(done);
        }
        if self.gathered.len() as u64 + fragment.bytes.len() as u64 > DATA {
            return Err(broken("a piece of an impossible size"));
        }
        self.gathered.extend(fragment.bytes);
        Ok(done)
    }

    /// Whether a picture of the first piece or a later one has arrived
    pub fn reached(&self) -> bool {
        self.reached
    }

    /// The rest, once FFmpeg has reached the end of the film. Not for a run that was stopped: its
    /// last piece is not whole.
    pub fn finish(mut self) -> Vec<(usize, Vec<u8>)> {
        (self.number..self.cuts.len())
            .map(|number| (number, std::mem::take(&mut self.gathered)))
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testfilms::{has, Films};

    fn job<'a>(input: &'a Path, start: f64, video: &'a str) -> Job<'a> {
        Job {
            input,
            container: Container::Matroska,
            start,
            sound: Some(1),
            video,
            picture: None,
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
    pub(crate) fn start_piece() -> Vec<u8> {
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
    pub(crate) fn fragment(at: Option<f64>) -> Vec<u8> {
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

    fn piece(at: Option<f64>, mark: u8) -> Fragment {
        Fragment {
            bytes: vec![mark],
            at,
        }
    }
    /// Feeds fragments to `Pieces` and collects everything it gives out
    fn gathered(first: usize, all: &[(Option<f64>, u8)], whole: bool) -> Vec<(usize, Vec<u8>)> {
        let mut pieces = Pieces::new(vec![0.0, 6.0, 12.0, 18.0], first);
        let mut done = vec![];
        for (at, mark) in all {
            done.extend(pieces.add(piece(*at, *mark)).unwrap());
        }
        if whole {
            done.extend(pieces.finish());
        }
        done
    }

    #[test]
    fn fragments_become_pieces() {
        let film = [
            (None, 1),
            (Some(1.5), 2),
            (Some(4.0), 3),
            // A keyframe written a little early is still the cut's
            (Some(5.999), 4),
            (None, 5),
            (Some(8.0), 6),
            (Some(18.0), 7),
            (None, 8),
        ];
        let all = vec![
            (0, vec![1, 2, 3]),
            (1, vec![4, 5, 6]),
            (2, vec![]),
            (3, vec![7, 8]),
        ];
        assert_eq!(gathered(0, &film, true), all);
        // A stopped run has not finished its last piece
        assert_eq!(gathered(0, &film, false), all[..3]);
        // A run for a later piece drops what comes before it
        assert_eq!(gathered(1, &film, true), all[1..]);
        assert_eq!(gathered(3, &film, true), all[3..]);
        // A film that ends before the list says it will
        assert_eq!(
            gathered(1, &film[..4], true),
            [(1, vec![4]), (2, vec![]), (3, vec![])]
        );
    }

    #[test]
    fn each_fragment_is_a_piece_of_its_own() {
        let mut pieces = Pieces::new(vec![0.0, 3.0, 6.0, 9.0], 1).exact();
        // The run-up is dropped, and gives nothing to hand over
        assert!(pieces.add(piece(Some(2.5), 1)).unwrap().is_empty());
        assert_eq!(pieces.hand_over(), None);
        assert!(pieces.add(piece(Some(3.0), 2)).unwrap().is_empty());
        assert_eq!(pieces.hand_over(), Some((1, vec![2])));
        // A stretch without any picture leaves its piece empty
        assert_eq!(pieces.add(piece(Some(9.0), 3)).unwrap(), [(2, vec![])]);
        assert_eq!(pieces.hand_over(), Some((3, vec![3])));
        assert!(pieces.finish().is_empty());
        // Nothing to miss: an exact run may begin with a picture after its piece's start
        let mut pieces = Pieces::new(vec![0.0, 3.0], 1).exact();
        assert!(pieces.add(piece(Some(3.5), 1)).is_ok());
    }

    #[test]
    fn a_run_that_began_too_late() {
        let mut pieces = Pieces::new(vec![0.0, 6.0, 12.0], 1);
        assert!(pieces.add(piece(Some(7.0), 1)).is_err());
        // From the start of the film there is nothing to miss
        let mut pieces = Pieces::new(vec![0.0, 6.0], 0);
        assert!(pieces.add(piece(Some(1.5), 1)).is_ok());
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
            sound: Some(0),
            video,
            picture: None,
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
        pieces_agree(film, video, &keys);
    }

    /// A run from the start and one from the middle make the same pieces of picture
    fn pieces_agree(film: &Path, video: &str, keys: &[f64]) {
        // A cut at every second keyframe
        let mut cuts = vec![0.0];
        cuts.extend(keys.iter().skip(2).step_by(2));
        let made = |first: usize| {
            let previous = keys.iter().rev().find(|k| **k < cuts[first] - NEAR);
            let (start, fragments) =
                converted(film, start_for(previous.copied(), cuts[first]), video);
            let mut pieces = Pieces::new(cuts.clone(), first);
            let mut done = vec![];
            for fragment in fragments {
                done.extend(pieces.add(fragment).unwrap());
            }
            done.extend(pieces.finish());
            done.into_iter()
                .map(|(number, bytes)| {
                    let (_, inside) = taken_apart(&[start.clone(), bytes].concat()).unwrap();
                    let times: Vec<f64> = inside.iter().filter_map(|f| f.at).collect();
                    (number, times)
                })
                .collect::<Vec<_>>()
        };
        let all = made(0);
        assert_eq!(all.len(), cuts.len(), "{film:?}");
        for (number, times) in &all[1..] {
            assert!((times[0] - cuts[*number]).abs() < NEAR, "{film:?}: {all:?}");
        }
        let middle = cuts.len() / 2;
        assert_eq!(made(middle), all[middle..], "{film:?}");
    }

    #[test]
    fn real_films_keep_their_times() {
        let Some(films) = Films::new("ffmpeg") else {
            return;
        };
        // Dolby Digital Plus where this FFmpeg can read it back, else the plain AC3 of `make`
        let eac3: &[&str] = if has("decoder", "eac3") {
            &["-c:a", "eac3"]
        } else {
            &[]
        };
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
            if !has("encoder", encoder) {
                eprintln!("note: {video}: skipped, this FFmpeg has no {encoder}");
                continue;
            }
            let film = films.make(&format!("{video}.mkv"), &[], out);
            keeps_the_films_times(&film, video);
        }
    }

    /// Which sound FFmpeg's `-map 0:a:N` takes is the one counted from the file, also with other
    /// things among the tracks: words and an attached picture in MKV, a data track in MOV
    #[test]
    fn the_sounds_are_counted_as_ffmpeg_counts_them() {
        let Some(films) = Films::new("ffmpeg-sounds") else {
            return;
        };
        for name in ["sounds.mkv", "sounds.mov"] {
            let film = films.with_two_sounds(name);
            let tracks = crate::probe::probe(&film).tracks;
            let sounds: Vec<_> = tracks.iter().filter(|t| t.kind == "Audio").collect();
            assert_eq!(sounds.len(), 2, "{name}");
            // The first beeps at 440 a second, the second at 1760
            for (sound, hertz) in sounds.iter().zip([440.0, 1760.0]) {
                let ordinal = crate::keyframes::sound_ordinal(&film, sound.number).unwrap();
                let heard = films.pitch_of_converted(&film, ordinal);
                assert!(
                    (heard - hertz).abs() < hertz * 0.05,
                    "{name}: {heard} {hertz}"
                );
            }
        }
    }

    #[test]
    fn what_ffmpeg_is_asked_for_a_picture() {
        let film = Path::new("/films/a.mkv");
        let picture = Picture {
            width: 854,
            height: 356,
            bit_rate: 1_200_000,
            keys: vec![6.0, 9.0],
        };
        let mut job = job(film, 2.5, "hevc");
        job.picture = Some(&picture);
        let all = words(&job);
        assert!(all.contains("-ss 2.500000 -i file:"), "{all}");
        assert!(all.contains("-c:v libx264 -preset veryfast -crf 23 -maxrate 1200000"));
        assert!(all.contains("-bufsize 2400000"));
        assert!(all.contains("-enc_time_base:v 1/90000"));
        assert!(all.contains("-force_key_frames 5.998500,8.998500"));
        assert!(all.contains("format=yuv420p"));
        assert!(!all.contains("copy ") && !all.contains("hvc1"));
        job.sound = None;
        let all = words(&job);
        assert!(!all.contains("0:a:") && !all.contains("-c:a"), "{all}");
        assert!(all.contains("-map 0:V:0 -sn -dn"));
    }

    #[test]
    fn a_picture_run_starts_on_the_sounds_own_frames() {
        assert_eq!(start_of_picture(0.0, 48_000), 0.0);
        assert_eq!(start_of_picture(0.5, 48_000), 0.0);
        let start = start_of_picture(60.0, 44_100);
        let frames = start * 44_100.0 / 1024.0;
        assert!((frames - frames.round()).abs() < 1e-6);
        assert!(start <= 59.5 && start > 59.4, "{start}");
        assert_eq!(start_of_picture(60.0, 0), 59.5);
    }

    /// The pieces of one run that converts the picture, from piece `first` on: for each, when its
    /// picture is first shown and when its sound is first decoded, both in seconds of the film
    fn pictured(film: &Path, cuts: &[f64], first: usize) -> (Vec<u8>, Vec<(f64, f64)>) {
        let picture = Picture {
            width: 160,
            height: 90,
            bit_rate: 300_000,
            keys: cuts[first.max(1)..].to_vec(),
        };
        let start = match first {
            0 => 0.0,
            n => start_of_picture(cuts[n], 48_000),
        };
        let job = Job {
            input: film,
            container: Container::Matroska,
            start,
            sound: Some(0),
            video: "h264",
            picture: Some(&picture),
        };
        let done = std::process::Command::new("ffmpeg")
            .args(arguments(&job))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "from {start}: {said}");
        let (start_piece, fragments) = taken_apart(&done.stdout).unwrap();
        let pieces = fragments.iter().filter_map(|f| {
            let moof = boxes(&f.bytes)
                .into_iter()
                .find(|(name, _)| *name == b"moof")?
                .1;
            let sound = boxes(moof).into_iter().find(|(name, traf)| {
                *name == b"traf"
                    && find(traf, &[b"tfhd"]).and_then(|h| h.get(4..8)).map(be) == Some(2)
            })?;
            let sound = decode_time(sound.1)? as f64 / 48_000.0 - SHIFT;
            // The run-up before the first piece is dropped by `Pieces`
            f.at.filter(|at| *at > cuts[first] - NEAR)
                .map(|at| (at, sound))
        });
        (start_piece, pieces.collect())
    }

    /// Runs from the start and from the middle make pieces that fit each other: one fragment for
    /// each piece, the same start piece, the same times
    #[test]
    fn converted_pictures_join() {
        let Some(films) = Films::new("ffmpeg-pictures") else {
            return;
        };
        if !has("encoder", "libx264") {
            eprintln!("note: skipped, this FFmpeg has no libx264");
            return;
        }
        for rate in ["24", "30000/1001"] {
            let film = films.long("pictures.mkv", rate, 12);
            let fps = if rate == "24" {
                24.0
            } else {
                30_000.0 / 1001.0
            };
            let length = f64::round(fps) * 2.0 / fps;
            let cuts: Vec<f64> = (0..5).map(|n| f64::from(n) * length).collect();
            let (start, whole) = pictured(&film, &cuts, 0);
            // The film goes on past the last cut: its last piece is all the rest
            assert_eq!(whole.len(), cuts.len(), "{rate}: {whole:?}");
            for (n, (picture, _)) in whole.iter().enumerate() {
                assert!((picture - cuts[n]).abs() < NEAR, "{rate}: {whole:?}");
            }
            for first in [1, 3] {
                let (again, later) = pictured(&film, &cuts, first);
                assert_eq!(again, start, "{rate}: the start piece from {first}");
                assert_eq!(later.len(), cuts.len() - first, "{rate}: {later:?}");
                for (a, b) in later.iter().zip(&whole[first..]) {
                    assert!(
                        (a.0 - b.0).abs() < NEAR,
                        "{rate} {first}: {later:?} {whole:?}"
                    );
                    // Never more than one frame of sound apart
                    assert!(
                        (a.1 - b.1).abs() <= 1024.0 / 48_000.0 + NEAR,
                        "{rate} {first}: {later:?} {whole:?}"
                    );
                }
            }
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
