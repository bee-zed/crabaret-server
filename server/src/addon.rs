//! The "Converter (FFmpeg)" add-on: finding an FFmpeg on this computer and making sure that it can
//! do the job. FFmpeg is not part of this program (the packages put one beside it), and no film is
//! handed to one that has not passed these checks.
use crate::{ffmpeg, install, live, platform, probe, util::*, App};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};

/// Longer than any honest answer takes, also on an old computer
const LIMIT: Duration = Duration::from_secs(20);
/// A second of a tiny picture with AC3 sound
const SAMPLE: &[u8] = include_bytes!("../assets/converter-selftest.mkv");
/// Sounds worth converting that an FFmpeg may lack. It is used without them, for the other films.
const MAY_LACK: [(&str, &str); 3] = [
    ("eac3", "Dolby Digital Plus"),
    ("dts", "DTS"),
    ("truehd", "Dolby TrueHD"),
];

/// What is known about the converter
#[derive(Debug, Default)]
pub enum State {
    /// Still looking, just after the start
    #[default]
    Looking,
    /// Not on this kind of device
    Unavailable,
    /// There is no FFmpeg
    Absent,
    /// There is one, or more, and why none of them can be used
    Failed(String),
    Ready(Arc<Found>),
}
impl State {
    pub fn found(&self) -> Option<Arc<Found>> {
        match self {
            State::Ready(found) => Some(found.clone()),
            _ => None,
        }
    }
}

/// Where an FFmpeg came from
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    /// Named in config.json, or found on the computer
    System,
    /// Beside the server's program, put there by the package
    Included,
    /// Downloaded by this server: see install.rs
    Added,
}
impl Source {
    fn name(self) -> &'static str {
        match self {
            Source::System => "system",
            Source::Included => "included",
            Source::Added => "added",
        }
    }
}

/// An FFmpeg that passed
#[derive(Debug)]
pub struct Found {
    pub program: PathBuf,
    pub source: Source,
    /// It is the one that config.json names
    pub configured: bool,
    pub version: String,
    /// Tells this program from any other put in its place: its path, version, size and time. A
    /// new build may well call itself by the same version.
    pub identity: String,
    /// The kinds of sound and picture it can read, by its own names
    decoders: HashSet<String>,
    /// Whether it can convert a film's picture too, and why not
    pub pictures: Result<(), String>,
}
impl Found {
    /// Whether it can read a sound or picture of this kind, as the probe names it
    pub fn reads(&self, codec: &str) -> bool {
        let has = |name: &str| self.decoders.contains(name);
        match codec {
            "dts" => has("dca"),
            "pcm" => self.decoders.iter().any(|d| d.starts_with("pcm_")),
            name => has(name) || has(&format!("lib{name}")),
        }
    }
    /// What it cannot read of the sounds people would want converted
    pub fn lacks(&self) -> Vec<&'static str> {
        MAY_LACK
            .iter()
            .filter(|(codec, _)| !self.reads(codec))
            .map(|(_, name)| *name)
            .collect()
    }
}

// A reason, as `Why` of the status gives it, goes into a sentence of the reader's: it begins with
// a small letter, unless it begins with a name or a path, and has no full stop at its end.

/// Why there is no converter in the phone app
pub const PHONE: &str = "the phone app already converts with the phone's own video chip";
pub const NO_BUILD: &str = "a download is not available for this system yet";

/// A reason as a sentence of its own, for a refusal
pub fn sentence(reason: &str) -> String {
    let mut letters = reason.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).chain(Some('.')).collect()
}

#[cfg(test)]
pub fn assert_reason(why: &str) {
    let first = why.chars().next().expect("there is a reason");
    let name = why.starts_with("FFmpeg");
    assert!(first.is_lowercase() || first == '/' || name, "{why}");
    assert!(!why.ends_with('.') && !why.contains(".;"), "{why}");
}
/// Without anything for this long, a download is given up
const STALL: Duration = Duration::from_secs(60);

/// Work on the converter. There is one piece of it at a time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Job {
    Downloading,
    Testing,
    Removing,
}

/// The work is its holder's until this is gone, also when that ends in a panic
pub struct Claim(Arc<Mutex<Option<Job>>>);
impl Claim {
    /// The work has come to another part of it
    fn now(&self, job: Job) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(job);
    }
}
impl Drop for Claim {
    fn drop(&mut self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// The server's converter: what was found, and what is being done about it
pub struct Converter {
    /// The server's folder for add-ons, `<data>/addons`
    addons: PathBuf,
    state: Mutex<State>,
    job: Arc<Mutex<Option<Job>>>,
    /// The folder of the server's program, where a package puts its FFmpeg
    beside: Option<PathBuf>,
    /// What was wrong with those passed over, when another one is used
    passed_over: Mutex<String>,
    /// What this server may add on this computer, if there is such a thing
    build: Option<install::Build>,
    /// Why the last installation did not happen
    failed: Mutex<Option<String>>,
    /// Bytes of the download that have arrived
    done: AtomicU64,
    /// Tests download from this computer. Never otherwise.
    local: bool,
    stall: Duration,
}
impl Converter {
    pub fn new(data: &Path) -> Converter {
        Converter {
            addons: data.join("addons"),
            state: Default::default(),
            job: Default::default(),
            beside: std::env::current_exe()
                .ok()
                .and_then(|program| program.parent().map(Path::to_path_buf)),
            passed_over: Default::default(),
            build: install::ours(),
            failed: Default::default(),
            done: Default::default(),
            local: false,
            stall: STALL,
        }
    }
    /// One with a build of a test's own making, downloaded from this computer
    #[cfg(test)]
    pub fn for_test(data: &Path, build: install::Build, stall: Duration) -> Converter {
        Converter {
            build: Some(build),
            local: true,
            stall,
            ..Converter::new(data)
        }
    }
    pub fn can_install(&self) -> bool {
        self.build.is_some() && !self.uses_included()
    }
    /// Whether the FFmpeg that came with the server is the one in use: one that was added would
    /// never be run
    pub fn uses_included(&self) -> bool {
        self.found().is_some_and(|f| f.source == Source::Included)
    }
    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// The FFmpeg to convert with, if there is one
    pub fn found(&self) -> Option<Arc<Found>> {
        self.state().found()
    }
    /// Where the added FFmpeg lives
    pub fn folder(&self) -> PathBuf {
        self.addons.join("ffmpeg")
    }
    /// Takes the work, unless somebody has it
    pub fn claim(&self, job: Job) -> Result<Claim, String> {
        let mut held = self.job.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_some() {
            return Err("The converter is busy. Try again in a moment.".into());
        }
        *held = Some(job);
        self.done.store(0, Ordering::Relaxed);
        Ok(Claim(self.job.clone()))
    }
    fn job(&self) -> Option<Job> {
        *self.job.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// What an administrator is told. `phone`: this is the server inside the phone app.
    pub fn status(&self, phone: bool) -> Value {
        let job = self.job();
        let found = self.found().filter(|_| !phone);
        let build = self.build.filter(|_| !phone);
        let passed_over = self.passed_over.lock().unwrap().clone();
        let failed = self.failed.lock().unwrap().clone();
        let included = found.as_ref().is_some_and(|f| f.source == Source::Included);
        let (state, why) = match (&*self.state(), job) {
            _ if phone => ("unavailable", Some(PHONE.to_string())),
            (_, Some(Job::Downloading)) => ("downloading", None),
            (_, Some(_)) | (State::Looking, _) => ("testing", None),
            (State::Unavailable, _) => ("unavailable", Some(PHONE.to_string())),
            (State::Ready(_), _) => {
                let why: Vec<_> = failed
                    .into_iter()
                    .chain(Some(passed_over).filter(|w| !w.is_empty()))
                    .collect();
                ("ready", Some(why.join("; ")).filter(|w| !w.is_empty()))
            }
            (State::Absent, _) if failed.is_none() => ("absent", None),
            (State::Absent, _) => ("failed", failed),
            (State::Failed(why), _) => ("failed", failed.or_else(|| Some(why.clone()))),
        };
        json!({
            "State": state,
            "Source": found.as_ref().map(|f| f.source.name()),
            "Version": found.as_ref().map(|f| &f.version),
            // Whether it converts a film's picture too, not only its sound, and why not
            "Pictures": found.as_ref().is_some_and(|f| f.pictures.is_ok()),
            "PicturesWhy": found.as_ref().and_then(|f| f.pictures.as_ref().err()),
            "Configured": found.as_ref().is_some_and(|f| f.configured),
            "DownloadBytes": build.map(|b| b.packed),
            "InstalledBytes": build.map(|b| b.unpacked),
            "Done": match job {
                Some(Job::Downloading) => self.done.load(Ordering::Relaxed),
                _ => 0,
            },
            "CanInstall": build.is_some() && !included,
            // Whether there is something to remove, in use or not, working or not
            "Added": !phone && install::holds_one(&self.folder()),
            // Where the source code and licence of what would be downloaded are
            "About": build.as_ref().and_then(install::about),
            "Why": why,
        })
    }
    /// Downloads this computer's build, tries it, and only then puts it where it is run from. It
    /// takes long: not for a thread that answers requests. What goes wrong is kept for `status`.
    /// `close` as for `remove`.
    pub fn install(
        &self,
        claim: &Claim,
        configured: &str,
        path: Option<&OsStr>,
        close: impl FnOnce(&Path),
    ) {
        *self.failed.lock().unwrap() = None;
        let installed = self.try_install(claim, configured, path, close);
        if let Err(why) = &installed {
            log(format!("the converter was not installed: {why}"));
        }
        *self.failed.lock().unwrap() = installed.err();
    }
    fn try_install(
        &self,
        claim: &Claim,
        configured: &str,
        path: Option<&OsStr>,
        close: impl FnOnce(&Path),
    ) -> Result<(), String> {
        let build = self.build.ok_or(NO_BUILD)?;
        let folder = self.folder();
        let from = install::From {
            build: &build,
            local: self.local,
            stall: self.stall,
        };
        let program = install::fetch(&from, &folder, &self.done)?;
        claim.now(Job::Testing);
        check(&program.0, Source::Added, &self.addons, LIMIT)
            .map_err(|why| format!("the downloaded FFmpeg does not work here: {why}"))?;
        // An added one that is there already goes: nobody new starts with it, and Windows cannot
        // replace a program that runs
        if self.found().is_some_and(|f| f.source == Source::Added) {
            *self.state() = State::Looking;
        }
        close(&folder);
        let kept = install::keep(&folder, &build, &program.0);
        self.detect(configured, path);
        kept.map_err(|e| format!("it cannot be put in its place: {e}"))
    }
    /// Removes what this server added, and looks what is left. `close` stops those who watch with
    /// an FFmpeg from the folder it is given.
    pub fn remove(
        &self,
        configured: &str,
        path: Option<&OsStr>,
        close: impl FnOnce(&Path),
    ) -> Result<(), String> {
        if !install::holds_one(&self.folder()) {
            return Err(match self.found() {
                Some(f) if f.source == Source::Included => {
                    "It is not removed: this FFmpeg came with the server.".into()
                }
                Some(_) => {
                    "It is not ours to remove: this FFmpeg was on the computer already.".into()
                }
                None => "No converter was added here, so there is nothing to remove.".into(),
            });
        }
        // Nobody new starts with what is about to go
        *self.failed.lock().unwrap() = None;
        *self.state() = State::Looking;
        let folder = self.folder();
        close(&folder);
        let removed = std::fs::remove_dir_all(&folder);
        self.detect(configured, path);
        removed.map_err(|e| format!("The added converter cannot be removed: {e}"))
    }
    /// Takes this program for an FFmpeg that converts pictures, without asking it: for tests whose
    /// "FFmpeg" is a script
    #[cfg(test)]
    pub fn stand_in_for_test(&self, program: &Path) {
        *self.state() = State::Ready(Arc::new(Found {
            program: program.into(),
            source: Source::System,
            configured: false,
            version: "stand-in".into(),
            identity: "stand-in".into(),
            decoders: ["h264", "hevc", "aac", "ac3"].map(String::from).into(),
            pictures: Ok(()),
        }));
    }
    #[cfg(test)]
    pub fn detect_for_test(&self, path: Option<&OsStr>) {
        self.detect("", path)
    }
    /// Looks for an FFmpeg and writes down what it found. It runs other programs and waits for
    /// them: not for a thread that answers requests.
    fn detect(&self, configured: &str, path: Option<&OsStr>) {
        let build = self.build.as_ref();
        let own = Own {
            included: self
                .beside
                .as_deref()
                .and_then(|folder| install::included(folder, build)),
            added: install::added(&self.folder(), build),
        };
        let (state, passed_over) = look(configured, own, path, &self.addons, LIMIT);
        *self.passed_over.lock().unwrap() = passed_over.join("; ");
        *self.state() = state;
        for why in passed_over {
            log(why)
        }
    }
}

/// Looks for the converter, as at the start and when an administrator asks for a test
pub fn look_for_one(app: &App, _claim: Claim) {
    if cfg!(target_os = "android") {
        // The phone app converts with the phone's own video chip
        *app.converter.state() = State::Unavailable;
    } else {
        let configured = app.config().ffmpeg_path.clone();
        let path = std::env::var_os("PATH");
        install::tidy(&app.converter.folder());
        *app.converter.failed.lock().unwrap() = None;
        app.converter.detect(&configured, path.as_deref());
    }
    // What could not be converted before may be now
    app.unfit.lock().unwrap().clear();
    if let Some(found) = app.converter.found() {
        app.speeds.using(&found.identity);
    }
    match &*app.converter.state() {
        State::Ready(found) => {
            let lacks = found.lacks();
            log(format!(
                "the converter is ready: FFmpeg {} ({}){}{}",
                found.version,
                found.program.display(),
                match &found.pictures {
                    Ok(()) => "; it converts pictures too".to_string(),
                    Err(why) => format!("; it converts sound only: {why}"),
                },
                if lacks.is_empty() {
                    String::new()
                } else {
                    format!("; it cannot read {} sound", lacks.join(" or "))
                }
            ))
        }
        State::Failed(why) => log(format!("the converter cannot be used: {why}")),
        _ => {}
    }
}

/// Adds this computer's build, for an administrator who asked
pub fn add_one(app: &App, claim: Claim) {
    let configured = app.config().ffmpeg_path.clone();
    let path = std::env::var_os("PATH");
    let close = |folder: &Path| live::close_using(app, folder);
    app.converter
        .install(&claim, &configured, path.as_deref(), close);
    app.unfit.lock().unwrap().clear();
    if let Some(found) = app.converter.found() {
        app.speeds.using(&found.identity);
    }
}

/// An FFmpeg to try, or what is said of one that is not to be run
type Candidate = Result<(PathBuf, Source), String>;

/// The server's own two FFmpegs, each if it has one: see install.rs
#[derive(Default)]
struct Own {
    included: Option<Result<PathBuf, String>>,
    added: Option<Result<PathBuf, String>>,
}

/// The FFmpegs to try, the best first: the one named in config.json, the included one, the added one,
/// the one on the PATH
fn candidates(configured: &str, own: Own, path: Option<&OsStr>) -> Vec<Candidate> {
    let mut all = vec![];
    if !configured.is_empty() {
        all.push(Ok((PathBuf::from(configured), Source::System)));
    }
    for (one, source) in [(own.included, Source::Included), (own.added, Source::Added)] {
        all.extend(one.map(|one| {
            one.map(|program| (program, source))
                .map_err(|why| format!("the {} FFmpeg: {why}", source.name()))
        }));
    }
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    // The first on the PATH, as a shell would take it. A folder that is not written out in full
    // depends on where the server happens to be, and is passed over.
    let on_path = path
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| folder.is_absolute())
        .map(|folder| folder.join(&name))
        .find(|program| program.is_file());
    all.extend(on_path.map(|program| Ok((program, Source::System))));
    all
}

/// The first FFmpeg that passes, and why those before it did not
fn look(
    configured: &str,
    own: Own,
    path: Option<&OsStr>,
    scratch: &Path,
    limit: Duration,
) -> (State, Vec<String>) {
    let mut wrong = vec![];
    for candidate in candidates(configured, own, path) {
        let (program, source) = match candidate {
            Ok(candidate) => candidate,
            Err(why) => {
                wrong.push(why);
                continue;
            }
        };
        let checked = if program.is_absolute() {
            check(&program, source, scratch, limit)
        } else {
            Err("it is not written as a full path".into())
        };
        match checked {
            Ok(mut found) => {
                found.configured = !configured.is_empty() && program == Path::new(configured);
                return (State::Ready(Arc::new(found)), wrong);
            }
            Err(why) => wrong.push(format!("{}: {why}", program.display())),
        }
    }
    if wrong.is_empty() {
        (State::Absent, wrong)
    } else {
        (State::Failed(wrong.join("; ")), vec![])
    }
}

/// Whether this program has everything that is needed, and says which thing is missing
fn check(program: &Path, source: Source, scratch: &Path, limit: Duration) -> Result<Found, String> {
    let ask = |what: &str| -> Result<String, String> {
        let args = ["-hide_banner".into(), what.into()];
        Ok(String::from_utf8_lossy(&run(program, &args, limit)?).into_owned())
    };
    let version = ask("-version")?
        .strip_prefix("ffmpeg version ")
        .and_then(|rest| rest.split_whitespace().next())
        .map(String::from)
        .ok_or("it is not FFmpeg")?;
    let decoders = ask("-decoders")?;
    // What every FFmpeg has unless it was left out on purpose, and what the self-test needs
    if !listed(&decoders, Some('A')).contains("ac3") {
        return Err("it has no decoder for AC3 sound".into());
    }
    let encoders = ask("-encoders")?;
    if !listed(&encoders, Some('A')).contains("aac") {
        return Err("it has no AAC encoder".into());
    }
    if !listed(&ask("-muxers")?, None).contains("mp4") {
        return Err("it cannot write MP4 files".into());
    }
    let demuxers = listed(&ask("-demuxers")?, None);
    for (name, files) in [("matroska", "MKV"), ("mov", "MP4")] {
        if !demuxers.contains(name) {
            return Err(format!("it cannot read {files} files"));
        }
    }
    let protocols = ask("-protocols")?;
    let (reads, writes) = protocols
        .split_once("Output:")
        .ok_or("it does not say which protocols it has")?;
    if !reads.split_whitespace().any(|p| p == "file") {
        return Err("it cannot read files (no \"file\" protocol)".into());
    }
    if !writes.split_whitespace().any(|p| p == "pipe") {
        return Err("it cannot write to a pipe (no \"pipe\" protocol)".into());
    }
    self_test(program, scratch, None, limit)?;
    // Not a reason to refuse it: without these it still converts sound
    let pictures = can_convert_pictures(program, scratch, &encoders, limit);
    Ok(Found {
        program: program.into(),
        source,
        configured: false,
        identity: identity(program, &version),
        version,
        decoders: listed(&decoders, None),
        pictures,
    })
}

/// See `Found::identity`
fn identity(program: &Path, version: &str) -> String {
    let file = std::fs::metadata(program).ok();
    let size = file.as_ref().map_or(0, |f| f.len());
    let time = file.and_then(|f| f.modified().ok());
    let time = time.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    let time = time.map_or(0, |t| t.as_secs());
    format!("{} {version} {size} {time}", program.display())
}

/// Whether this FFmpeg can convert a film's picture as well, and why not
fn can_convert_pictures(
    program: &Path,
    scratch: &Path,
    encoders: &str,
    limit: Duration,
) -> Result<(), String> {
    if !listed(encoders, Some('V')).contains("libx264") {
        return Err("it has no x264 encoder (libx264)".into());
    }
    let args = ["-hide_banner".into(), "-filters".into()];
    // A list without a line of dashes: each line has flags, then the name
    let filters = String::from_utf8_lossy(&run(program, &args, limit)?).into_owned();
    if !filters
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some("scale"))
    {
        return Err("it has no scaler (the scale filter)".into());
    }
    let picture = ffmpeg::Picture {
        width: 64,
        height: 64,
        bit_rate: 500_000,
        keys: vec![],
    };
    self_test(program, scratch, Some(&picture), limit)
        .map_err(|why| format!("its test conversion of a picture did not work: {why}"))
}

/// The names in one of FFmpeg's lists. Each line after the line of dashes has its flags, then the
/// name, or several names with commas between them. `kind`: only those whose flags begin with it.
fn listed(list: &str, kind: Option<char>) -> HashSet<String> {
    let dashes = |line: &&str| {
        let line = line.trim();
        !line.is_empty() && line.chars().all(|c| c == '-')
    };
    list.lines()
        .skip_while(|line| !dashes(line))
        .skip(1)
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let flags = words.next()?;
            words
                .next()
                .filter(|_| kind.is_none_or(|k| flags.starts_with(k)))
        })
        .flat_map(|names| names.split(','))
        .map(String::from)
        .collect()
}

/// Converts the sample as a film would be converted, and looks at what comes out. `picture`: what
/// the picture is converted into, or none when only the sound is converted.
fn self_test(
    program: &Path,
    scratch: &Path,
    picture: Option<&ffmpeg::Picture>,
    limit: Duration,
) -> Result<(), String> {
    let film = scratch.join(format!("selftest-{}.mkv", random_hex(4)));
    std::fs::create_dir_all(scratch)
        .and_then(|()| std::fs::write(&film, SAMPLE))
        .map_err(|e| format!("its test file cannot be written: {e}"))?;
    let args = ffmpeg::arguments(&ffmpeg::Job {
        input: &film,
        container: ffmpeg::Container::Matroska,
        start: 0.0,
        sound: Some(0),
        video: "h264",
        picture,
    });
    let out = run(program, &args, limit);
    let _ = std::fs::remove_file(&film);
    if converted_well(&out?) {
        Ok(())
    } else {
        Err("its test conversion did not give what was expected".into())
    }
}

/// A start piece that describes an H.264 picture and AAC sound, and at least one fragment
fn converted_well(out: &[u8]) -> bool {
    let Ok((start, mut fragments)) = ffmpeg::Splitter::new(out) else {
        return false;
    };
    let kinds: Vec<&[u8]> = probe::find(&start, &[b"moov"])
        .map(probe::boxes)
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, _)| *name == b"trak")
        .filter_map(|(_, trak)| probe::find(trak, &[b"mdia", b"minf", b"stbl", b"stsd"]))
        // The first entry's name, after version, count and its size
        .filter_map(|list| list.get(12..16))
        .collect();
    kinds.contains(&&b"avc1"[..])
        && kinds.contains(&&b"mp4a"[..])
        && matches!(fragments.next(), Ok(Some(_)))
}

/// Reads a pipe to its end on a thread of its own, keeping what is not too much
fn drain(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let mut all = vec![];
        let _ = pipe.by_ref().take(4 << 20).read_to_end(&mut all);
        let _ = std::io::copy(&mut pipe, &mut std::io::sink());
        let _ = send.send(all);
    });
    receive
}

/// Runs the program to its end and gives what it wrote, unless it takes too long or fails
fn run(program: &Path, args: &[OsString], limit: Duration) -> Result<Vec<u8>, String> {
    let mut command = ffmpeg::command(program);
    command
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A file that was written a moment ago can be "busy" while another program is being started
    let mut tries = 0;
    let mut child = loop {
        match command.spawn() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            spawned => break spawned,
        }
    }
    .map_err(|e| format!("it cannot be started: {e}"))?;
    platform::lower_priority(&child);
    let out = drain(child.stdout.take().expect("asked for above"));
    let errors = drain(child.stderr.take().expect("asked for above"));
    let end = Instant::now() + limit;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("it did not answer in time".into());
            }
        }
    };
    // Something it started may still hold the pipes open: not waited for without end
    let rest = || end.saturating_duration_since(Instant::now()) + Duration::from_secs(1);
    let out = out
        .recv_timeout(rest())
        .map_err(|_| "it did not answer in time")?;
    if !status.success() {
        let said = errors.recv_timeout(rest()).unwrap_or_default();
        let said = String::from_utf8_lossy(&said);
        let last = said
            .lines()
            .rev()
            .map(|line| line.trim_end_matches(['.', ' ']))
            .find(|line| !line.is_empty());
        return Err(format!(
            "it failed: {}",
            last.map_or_else(
                || status.to_string(),
                |line| {
                    let cut: String = line.chars().take(200).collect();
                    cut.trim_end_matches(['.', ' ']).into()
                }
            )
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own, gone at the end
    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Folder {
            let folder = std::env::temp_dir().join(format!("addon-{}", random_hex(6)));
            std::fs::create_dir_all(&folder).unwrap();
            Folder(folder)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn lists_are_read() {
        let list =
            "Decoders:\n V..... = Video\n ------\n V....D aasc x\n A....D ac3 x\n A....D dca x\n";
        assert_eq!(
            listed(list, Some('A')),
            ["ac3", "dca"].map(String::from).into()
        );
        let list = "Formats:\n D.. = Demuxing\n ---\n D   matroska,webm   Matroska / WebM\n";
        assert_eq!(
            listed(list, None),
            ["matroska", "webm"].map(String::from).into()
        );
    }

    #[test]
    fn what_an_administrator_is_told() {
        let folder = Folder::new();
        let converter = Converter::new(&folder.0);
        let told = |c: &Converter| {
            let v = c.status(false);
            (
                v["State"].as_str().unwrap().to_string(),
                v["Why"].as_str().map(String::from),
            )
        };
        assert_eq!(told(&converter), ("testing".into(), None));
        *converter.state() = State::Absent;
        assert_eq!(told(&converter), ("absent".into(), None));
        *converter.state() = State::Failed("no luck".into());
        assert_eq!(told(&converter), ("failed".into(), Some("no luck".into())));
        let held = converter.claim(Job::Testing).unwrap();
        assert!(converter.claim(Job::Removing).is_err());
        assert_eq!(told(&converter), ("testing".into(), None));
        drop(held);
        assert!(converter.claim(Job::Removing).is_ok());
        assert_eq!(converter.status(false)["Added"], false);
        std::fs::create_dir_all(converter.folder().join("1.0")).unwrap();
        assert_eq!(converter.status(false)["Added"], true);
        let v = converter.status(true);
        assert_eq!(v["Added"], false);
        assert_eq!(v["State"], "unavailable");
        assert_eq!(v["CanInstall"], false);
        assert_eq!(v["Why"], PHONE);
        assert_reason(PHONE);
        assert_eq!(
            sentence(NO_BUILD),
            "A download is not available for this system yet."
        );
    }

    #[test]
    fn only_what_was_added_is_removed() {
        let folder = Folder::new();
        let converter = Converter::new(&folder.0);
        let path = std::env::var_os("PATH");
        converter.detect("", path.as_deref());
        let nothing = |_: &Path| panic!("nothing to close");
        let said = converter.remove("", path.as_deref(), nothing).unwrap_err();
        match converter.found() {
            Some(_) => assert!(said.contains("not ours"), "{said}"),
            None => assert!(said.contains("nothing to remove"), "{said}"),
        }
        let added = converter.folder().join("1.0");
        std::fs::create_dir_all(&added).unwrap();
        let mut closed = None;
        converter
            .remove("", path.as_deref(), |f| closed = Some(f.to_path_buf()))
            .unwrap();
        assert_eq!(closed, Some(converter.folder()));
        assert!(!converter.folder().exists());
        assert!(!matches!(*converter.state(), State::Looking));
    }

    #[test]
    fn which_sounds_it_reads() {
        let found = Found {
            program: "/x".into(),
            source: Source::System,
            configured: false,
            version: "1".into(),
            identity: "1".into(),
            decoders: ["ac3", "dca", "libopus", "pcm_s16le"]
                .map(String::from)
                .into(),
            pictures: Ok(()),
        };
        for codec in ["ac3", "dts", "opus", "pcm"] {
            assert!(found.reads(codec), "{codec}");
        }
        for codec in ["eac3", "truehd", "unknown"] {
            assert!(!found.reads(codec), "{codec}");
        }
        assert_eq!(found.lacks(), ["Dolby Digital Plus", "Dolby TrueHD"]);
    }

    #[cfg(unix)]
    mod with_stand_ins {
        use super::*;

        const ANSWERS: [(&str, &str); 6] = [
            ("-version", "ffmpeg version 9.9 stand-in"),
            ("-decoders", " ------\n A....D ac3 x"),
            ("-encoders", " ------\n A....D aac x"),
            ("-muxers", " ---\n  E  mp4 x"),
            (
                "-demuxers",
                " ---\n D   matroska,webm x\n D   mov,mp4,m4a x",
            ),
            ("-protocols", "Input:\n  file\nOutput:\n  pipe"),
        ];

        /// A script that answers like FFmpeg, except for one question, and runs `then` when asked
        /// to convert
        fn stand_in(folder: &Folder, instead: Option<(&str, &str)>, then: &str) -> PathBuf {
            let mut script = "#!/bin/sh\ncase \"$2\" in\n".to_string();
            for (question, usual) in ANSWERS {
                let answer = instead.filter(|i| i.0 == question).map_or(usual, |i| i.1);
                script += &format!("{question}) printf '%s\\n' '{answer}';;\n");
            }
            script += &format!("*) {then};;\nesac\n");
            let path = folder.0.join(format!("ffmpeg-{}", random_hex(4)));
            // Written by another process: a file that this one still holds open for writing cannot
            // be run, and tests that run beside this one pass such handles on for a moment
            let mut writer = std::process::Command::new("/bin/sh")
                .args(["-c", "cat > \"$0\" && chmod 700 \"$0\""])
                .arg(&path)
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            std::io::Write::write_all(&mut writer.stdin.take().unwrap(), script.as_bytes())
                .unwrap();
            assert!(writer.wait().unwrap().success());
            path
        }

        fn refusal(instead: Option<(&str, &str)>, then: &str, limit: Duration) -> String {
            let folder = Folder::new();
            let program = stand_in(&folder, instead, then);
            let said = check(&program, Source::System, &folder.0, limit).unwrap_err();
            assert_reason(&said);
            said
        }

        #[test]
        fn what_is_missing_is_named() {
            for (question, answer, why) in [
                ("-version", "something else", "it is not FFmpeg"),
                ("-decoders", " ------\n A....D dca x", "no decoder for AC3"),
                ("-encoders", " ------\n V....D aac x", "no AAC encoder"),
                ("-muxers", " ---\n  E  mpegts x", "cannot write MP4"),
                ("-demuxers", " ---\n D   mov,mp4 x", "cannot read MKV"),
                ("-demuxers", " ---\n D   matroska x", "cannot read MP4"),
                (
                    "-protocols",
                    "Input:\n  pipe\nOutput:\n  pipe",
                    "cannot read files",
                ),
                (
                    "-protocols",
                    "Input:\n  file\nOutput:\n  file",
                    "cannot write to a pipe",
                ),
                ("-protocols", "nothing", "which protocols"),
            ] {
                let said = refusal(Some((question, answer)), "true", LIMIT);
                assert!(said.contains(why), "{why}: {said}");
            }
        }

        #[test]
        fn a_test_conversion_that_goes_wrong() {
            let said = refusal(None, "echo not a film", LIMIT);
            assert!(said.contains("did not give what was expected"), "{said}");
            let said = refusal(None, "echo 'broken: no luck' >&2; exit 3", LIMIT);
            assert_eq!(said, "it failed: broken: no luck");
            let said = refusal(None, "echo 'No luck. ' >&2; exit 3", LIMIT);
            assert_eq!(said, "it failed: No luck");
            let began = Instant::now();
            let said = refusal(None, "exec sleep 30", Duration::from_secs(1));
            assert_eq!(said, "it did not answer in time");
            assert!(began.elapsed() < Duration::from_secs(10));
        }

        /// As little of an MP4 file as passes for a converted film
        fn converted() -> Vec<u8> {
            fn boxed(name: &str, parts: &[&[u8]]) -> Vec<u8> {
                let inside = parts.concat();
                let size = (inside.len() as u32 + 8).to_be_bytes();
                [&size, name.as_bytes(), &inside].concat()
            }
            let track = |kind: &str, codec: &str| {
                let handler = boxed("hdlr", &[&[0; 8], kind.as_bytes()]);
                let units = 1000u32.to_be_bytes();
                let times = boxed("mdhd", &[&[0; 12], &units, &[0; 8]]);
                let list = boxed("stsd", &[&[0; 12], codec.as_bytes()]);
                let tables = boxed("minf", &[&boxed("stbl", &[&list])]);
                boxed("trak", &[&boxed("mdia", &[&handler, &times, &tables])])
            };
            let tracks = [track("vide", "avc1"), track("soun", "mp4a")];
            [
                boxed("ftyp", &[b"isom"]),
                boxed("moov", &[&tracks[0], &tracks[1]]),
                boxed("moof", &[]),
                boxed("mdat", &[]),
            ]
            .concat()
        }

        /// A stand-in that passes all of `check`
        fn passing(folder: &Folder) -> PathBuf {
            let film = folder.0.join(format!("converted-{}.mp4", random_hex(4)));
            std::fs::write(&film, converted()).unwrap();
            stand_in(folder, None, &format!("cat '{}'", film.display()))
        }

        /// A build that says this file is the right one
        fn build_of(program: &Path) -> install::Build {
            let bytes = std::fs::read(program).unwrap();
            let hash = ring::digest::digest(&ring::digest::SHA256, &bytes);
            install::Build {
                unpacked: bytes.len() as u64,
                sha256: hex(hash.as_ref()).leak(),
                ..install::BUILDS[0]
            }
        }

        /// A converter that looks for the included one in `folder`, which holds a stand-in of
        /// that version under its name, and takes it for the right one
        fn with_included(folder: &Folder) -> (Converter, PathBuf) {
            let program = folder.0.join(install::included_name());
            std::fs::rename(passing(folder), &program).unwrap();
            let mut converter = Converter::new(&folder.0);
            converter.build = Some(build_of(&program));
            converter.beside = Some(folder.0.clone());
            (converter, program)
        }

        /// An FFmpeg without what converting pictures takes converts sound as before, and says why
        /// it does no more
        #[test]
        fn whether_it_converts_pictures() {
            let folder = Folder::new();
            let film = folder.0.join("converted.mp4");
            std::fs::write(&film, converted()).unwrap();
            let x264 = ("-encoders", " ------\n A....D aac x\n V....D libx264 x");
            let scale = "echo ' .. scale V->V x'";
            for (encoders, filters, why) in [
                (None, scale, Some("no x264 encoder")),
                (Some(x264), "echo ' .. crop V->V x'", Some("no scaler")),
                (Some(x264), scale, None),
            ] {
                let then = format!(
                    "case \"$2\" in -filters) {filters};; *) cat '{}';; esac",
                    film.display()
                );
                let program = stand_in(&folder, encoders, &then);
                let found = check(&program, Source::System, &folder.0, LIMIT).unwrap();
                match (why, &found.pictures) {
                    (None, Ok(())) => {}
                    (Some(why), Err(said)) => {
                        assert!(said.contains(why), "{said}");
                        assert_reason(said);
                    }
                    other => panic!("{other:?}"),
                }
            }
        }

        #[test]
        fn the_order_they_are_tried_in() {
            let one = |name: &str| Some(Ok(PathBuf::from(name)));
            let path = Folder::new();
            let on_path = passing(&path);
            let name = path.0.join("ffmpeg");
            std::fs::rename(on_path, &name).unwrap();
            let own = Own {
                included: one("/included"),
                added: one("/added"),
            };
            let tried = candidates("/named", own, Some(path.0.as_os_str()));
            assert_eq!(
                tried,
                [
                    Ok((PathBuf::from("/named"), Source::System)),
                    Ok((PathBuf::from("/included"), Source::Included)),
                    Ok((PathBuf::from("/added"), Source::Added)),
                    Ok((name, Source::System)),
                ]
            );
        }

        #[test]
        fn the_included_one_is_used_before_an_added_one() {
            let folder = Folder::new();
            let (converter, program) = with_included(&folder);
            // What an earlier version left: it is not looked into, and it is still there to remove
            std::fs::create_dir_all(converter.folder().join("1.0")).unwrap();
            converter.detect("", None);
            let found = converter.found().expect("the included one passes");
            assert_eq!(found.source, Source::Included);
            assert_eq!(found.program, program);
            let v = converter.status(false);
            assert_eq!(v["State"], "ready");
            assert_eq!(v["Source"], "included");
            assert_eq!(v["Version"], "9.9");
            assert_eq!(v["CanInstall"], false);
            assert_eq!(v["Added"], true);
            assert_eq!(v["Why"], Value::Null);
            assert!(!converter.can_install());
            // Remove takes the added one only, and then says that this one stays
            converter.remove("", None, |_| {}).unwrap();
            assert_eq!(converter.status(false)["Added"], false);
            assert!(converter.uses_included() && program.is_file());
            let said = converter.remove("", None, |_| {}).unwrap_err();
            assert!(said.contains("came with the server"), "{said}");
            // The one named in config.json goes first
            let named = passing(&folder);
            converter.detect(named.to_str().unwrap(), None);
            let found = converter.found().unwrap();
            assert!(found.configured && found.source == Source::System);
            assert!(converter.can_install());
        }

        #[test]
        fn another_file_beside_the_program_is_passed_over() {
            let folder = Folder::new();
            let (converter, program) = with_included(&folder);
            // The same size, and one letter another
            let changed = std::fs::read_to_string(&program)
                .unwrap()
                .replace("9.9", "9.8");
            std::fs::write(&program, changed).unwrap();
            let path = Folder::new();
            std::fs::rename(passing(&path), path.0.join("ffmpeg")).unwrap();
            converter.detect("", Some(path.0.as_os_str()));
            let v = converter.status(false);
            assert_eq!(v["Source"], "system");
            assert_eq!(v["CanInstall"], true);
            let why = v["Why"].as_str().unwrap();
            assert!(why.starts_with("the included FFmpeg: it is not"), "{why}");
            assert_reason(why);
            // Nothing else there: that is why it does not work, and one can still be added
            converter.detect("", None);
            let v = converter.status(false);
            assert_eq!(v["State"], "failed");
            assert_eq!(v["CanInstall"], true);
            assert_reason(v["Why"].as_str().unwrap());
        }

        #[test]
        fn garbage_and_nothing() {
            let folder = Folder::new();
            let garbage = folder.0.join("ffmpeg");
            std::fs::write(&garbage, [0, 159, 146, 150]).unwrap();
            assert_reason(&check(&garbage, Source::System, &folder.0, LIMIT).unwrap_err());
            // No room for the test film: the place for it is a file
            let program = stand_in(&folder, None, "true");
            let said = check(&program, Source::System, &garbage, LIMIT).unwrap_err();
            assert!(said.contains("test file cannot be written"), "{said}");
            assert_reason(&said);
            let none = |path: &str| {
                let path = Some(OsStr::new(path));
                look("", Own::default(), path, &folder.0, LIMIT).0
            };
            assert!(matches!(none("/nowhere"), State::Absent));
            // A folder that is not written out in full is passed over
            assert!(matches!(none("."), State::Absent));
            let named = look("ffmpeg", Own::default(), None, &folder.0, LIMIT).0;
            let State::Failed(why) = named else {
                panic!("{named:?}");
            };
            assert!(why.contains("full path"), "{why}");
            assert_reason(&why);
        }
    }

    #[test]
    fn the_computers_own_ffmpeg_passes() {
        let folder = Folder::new();
        let path = std::env::var_os("PATH");
        let Some(Ok((program, source))) = candidates("", Own::default(), path.as_deref()).pop()
        else {
            eprintln!("note: skipped, there is no ffmpeg here");
            return;
        };
        let found = check(&program, source, &folder.0, LIMIT).unwrap();
        assert!(found.reads("ac3") && found.reads("aac"));
        // Whether it is in use because config.json names it
        let named = |configured: &str| {
            let own = Own::default();
            match look(configured, own, path.as_deref(), &folder.0, LIMIT).0 {
                State::Ready(found) => found.configured,
                state => panic!("{state:?}"),
            }
        };
        assert!(named(program.to_str().unwrap()));
        assert!(!named(""));
        // An added one that was changed is passed over for it, and that is said
        let own = Own {
            added: Some(Err("it has been changed".to_string())),
            ..Own::default()
        };
        let (state, passed_over) = look("", own, path.as_deref(), &folder.0, LIMIT);
        assert!(matches!(state, State::Ready(f) if f.source == Source::System));
        assert_eq!(passed_over, ["the added FFmpeg: it has been changed"]);
    }
}
