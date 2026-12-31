//! The FFmpeg that comes with the server's packages, or that it adds for itself when an
//! administrator asks for it: what it has to be is compiled into the server, and nothing else is run
//! as one of these two. packaging/ffmpeg.sh reads the same table.
use crate::{platform, update, util::*};
use ring::digest;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

/// Left free beside the download and what comes out of it
const SPARE: u64 = 50 << 20;
/// However slowly it comes, the download is given up after this
const LONGEST: Duration = Duration::from_secs(30 * 60);

/// The build for one kind of computer: where it is and what it has to be. It is published as one
/// gzip file that holds the program alone.
#[derive(Clone, Copy, Debug)]
pub struct Build {
    /// As `std::env::consts` names them: "linux" or "windows", "x86_64" or "aarch64"
    pub os: &'static str,
    pub arch: &'static str,
    /// Names the folder it is put in: digits, letters, dots and dashes
    pub version: &'static str,
    /// The gzip file: an https address that `update::may_ask` allows
    pub url: &'static str,
    /// Size and SHA-256 (64 hex digits) of the gzip file
    pub packed: u64,
    pub packed_sha256: &'static str,
    /// Size and SHA-256 of the program in it
    pub unpacked: u64,
    pub sha256: &'static str,
}

/// The builds that are published, from `server-table.txt` of their release (how they are made: `scripts/ffmpeg` in the
/// main repository). A computer that is not listed here cannot install one
pub static BUILDS: &[Build] = &[
    Build {
        os: "linux",
        arch: "x86_64",
        version: "8.1.4-1",
        url: "https://github.com/bee-zed/crabaret/releases/download/ffmpeg-8.1.4-1/crabaret-ffmpeg-8.1.4-1-linux-x86_64.gz",
        packed: 1993845,
        packed_sha256: "6c7af0eb382ff987d2a0880af3349ee442e4b03d65fa8246f189d0923ac6a05c",
        unpacked: 4528920,
        sha256: "f9d7307734c0e8c6819b5f7098f99b8ae4c421be5a65ad1b66c26aa597de5738",
    },
    Build {
        os: "linux",
        arch: "aarch64",
        version: "8.1.4-1",
        url: "https://github.com/bee-zed/crabaret/releases/download/ffmpeg-8.1.4-1/crabaret-ffmpeg-8.1.4-1-linux-aarch64.gz",
        packed: 1926190,
        packed_sha256: "a53a95cb36cbef1c89ef734be5640fc6e3bb62720a76a62a3379fbf7766b3dbf",
        unpacked: 3934944,
        sha256: "431950310d26b1e874688980cd89d384ac5d745eb15f55dab941fb9ecdfc1072",
    },
    Build {
        os: "windows",
        arch: "x86_64",
        version: "8.1.4-1",
        url: "https://github.com/bee-zed/crabaret/releases/download/ffmpeg-8.1.4-1/crabaret-ffmpeg-8.1.4-1-windows-x86_64.gz",
        packed: 1749778,
        packed_sha256: "2cd56c08bcb169904355225b48810a12f13c4cdc5db908841c53c4ce309f5cee",
        unpacked: 4132864,
        sha256: "cd2502a52c431a9f27da12d28fe2f7ab69ca39411d8b77fd34078e3426c5adf4",
    },
];

/// The build for this computer
pub fn ours() -> Option<Build> {
    BUILDS
        .iter()
        .find(|b| (b.os, b.arch) == (std::env::consts::OS, std::env::consts::ARCH))
        .copied()
}

/// The page of the release that the build is published in, where its source code and licence are.
/// None for an address that is not a release's download.
pub fn about(build: &Build) -> Option<String> {
    let (repository, rest) = build.url.split_once("/releases/download/")?;
    let (tag, _file) = rest.split_once('/')?;
    Some(format!("{repository}/releases/tag/{tag}"))
}

/// Where the build's program is kept, in the add-on's folder
pub fn place(folder: &Path, build: &Build) -> PathBuf {
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    folder.join(build.version).join(name)
}

/// The name of the FFmpeg that the packages put beside the server's program
pub fn included_name() -> String {
    format!("crabaret-ffmpeg{}", std::env::consts::EXE_SUFFIX)
}

/// The FFmpeg that came with the server, if the file in `folder` is this computer's build; or why it
/// is not run. None: there is no such file.
pub fn included(folder: &Path, build: Option<&Build>) -> Option<Result<PathBuf, String>> {
    let program = folder.join(included_name());
    if !program.exists() {
        return None;
    }
    Some(match build {
        Some(build) if is(&program, build.unpacked, build.sha256) => Ok(program),
        Some(_) => Err(
            "it is not the FFmpeg that this version of the server was made for, so it is not used"
                .into(),
        ),
        None => Err("this server has no build to compare it with, so it is not used".into()),
    })
}

/// Whether anything was added: each version has a folder of its own
pub fn holds_one(folder: &Path) -> bool {
    fs::read_dir(folder).is_ok_and(|all| all.flatten().any(|x| x.path().is_dir()))
}

/// The added FFmpeg, if it is what was installed; or why it is not run. None: nothing was added.
pub fn added(folder: &Path, build: Option<&Build>) -> Option<Result<PathBuf, String>> {
    if !holds_one(folder) {
        return None;
    }
    let Some(build) = build else {
        return Some(Err(
            "this server has no build to compare it with, so it is not used".into(),
        ));
    };
    let program = place(folder, build);
    Some(if !program.is_file() {
        Err("it is from another version of this server; install it again".into())
    } else if is(&program, build.unpacked, build.sha256) {
        Ok(program)
    } else {
        Err(
            "it has been changed since it was installed, so it is not used; install it again"
                .into(),
        )
    })
}

/// A file that is still being made. It is deleted unless it was given its real name first.
pub struct Part(pub PathBuf);
impl Drop for Part {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Deletes what an earlier run of the server left unfinished. Only for whoever holds the
/// converter's work.
pub fn tidy(folder: &Path) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        if file.file_name().to_string_lossy().contains(".part") {
            let _ = fs::remove_file(file.path());
        }
    }
}

/// Where a build is downloaded from, and how
pub struct From<'a> {
    pub build: &'a Build,
    /// Tests download from this computer. Never true otherwise.
    pub local: bool,
    /// Without anything for this long, the download is given up
    pub stall: Duration,
}

/// Downloads the build and unpacks it, in the add-on's folder. What it gives back has the pinned
/// size and SHA-256, and only its owner may run it. `done`: counts the bytes that have arrived.
pub fn fetch(from: &From, folder: &Path, done: &AtomicU64) -> Result<Part, String> {
    let build = from.build;
    let written = |e: std::io::Error| format!("it cannot be written here: {e}");
    fs::create_dir_all(folder).map_err(written)?;
    let needed = build
        .packed
        .saturating_add(build.unpacked)
        .saturating_add(SPARE);
    if platform::space(folder).map_or(0, |space| space.0) < needed {
        return Err("the server has too little free space for it".into());
    }
    let packed = Part(folder.join(format!("download-{}.part", random_hex(4))));
    download(from, &packed.0, done)?;
    // The same ending as the real name, which Windows wants to run it
    let name = format!("new-{}.part{}", random_hex(4), std::env::consts::EXE_SUFFIX);
    let program = Part(folder.join(name));
    unpack(build, &packed.0, &program.0)?;
    platform::make_runnable(&program.0).map_err(written)?;
    Ok(program)
}

fn download(from: &From, to: &Path, done: &AtomicU64) -> Result<(), String> {
    const BROKE: &str = "the download broke off";
    let build = from.build;
    let http = update::agent();
    let answer = update::follow(build.url.into(), from.local, |url| {
        http.get(url)
            // The bytes as they are kept there: their size and hash are what is pinned
            .header("accept-encoding", "identity")
            .config()
            .timeout_resolve(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_per_read(Some(from.stall))
            .timeout_recv_body(Some(LONGEST))
            .build()
            .call()
            .map_err(|_| update::Problem::Offline)
    });
    let mut answer = answer.map_err(|problem| match problem {
        update::Problem::Offline => "the download could not be reached",
        update::Problem::Nothing => "the download was not found",
        update::Problem::Refused => "the download was refused; try again later",
        update::Problem::Strange => "the download led to an address that is not allowed",
    })?;
    let mut body = answer.body_mut().as_reader();
    copy(&mut body, to, build.packed, build.packed_sha256, |n| {
        done.store(n, Ordering::Relaxed)
    })
    .map_err(|wrong| match wrong {
        Wrong::Reading => BROKE.into(),
        Wrong::Short => BROKE.into(),
        Wrong::Long => "the download is larger than it should be".into(),
        Wrong::Other => "the download is not what it should be".into(),
        Wrong::Writing(e) => format!("it cannot be written here: {e}"),
    })
}

fn unpack(build: &Build, from: &Path, to: &Path) -> Result<(), String> {
    let file = fs::File::open(from).map_err(|e| format!("it cannot be read again: {e}"))?;
    let mut program = flate2::read::GzDecoder::new(file);
    copy(&mut program, to, build.unpacked, build.sha256, |_| {}).map_err(|wrong| match wrong {
        Wrong::Writing(e) => format!("it cannot be written here: {e}"),
        _ => "the downloaded file does not unpack into what it should".into(),
    })
}

/// Why what was read is not the file that was to come
enum Wrong {
    Reading,
    Short,
    Long,
    /// The right size and another content
    Other,
    Writing(std::io::Error),
}

/// Writes what is read into a new file, never more than `size` bytes, and checks it
fn copy(
    from: &mut impl Read,
    to: &Path,
    size: u64,
    sha256: &str,
    mut arrived: impl FnMut(u64),
) -> Result<(), Wrong> {
    let mut file = platform::create_private(to).map_err(Wrong::Writing)?;
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 64 << 10];
    let mut total = 0;
    loop {
        let n = match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(Wrong::Reading),
        };
        total += n as u64;
        if total > size {
            return Err(Wrong::Long);
        }
        hash.update(&buffer[..n]);
        file.write_all(&buffer[..n]).map_err(Wrong::Writing)?;
        arrived(total);
    }
    if total < size {
        Err(Wrong::Short)
    } else if !hex(hash.finish().as_ref()).eq_ignore_ascii_case(sha256) {
        Err(Wrong::Other)
    } else {
        Ok(())
    }
}

/// Gives the program that was checked its real name, and deletes the other versions
pub fn keep(folder: &Path, build: &Build, program: &Path) -> std::io::Result<()> {
    let to = place(folder, build);
    fs::create_dir_all(folder.join(build.version))?;
    platform::replace(program, &to)?;
    for other in fs::read_dir(folder)?.flatten() {
        if other.path().is_dir() && other.file_name() != build.version {
            let _ = fs::remove_dir_all(other.path());
        }
    }
    Ok(())
}

/// Whether the file has this size and this SHA-256
fn is(file: &Path, size: u64, sha256: &str) -> bool {
    let read = || -> std::io::Result<bool> {
        let file = crate::platform::open(file)?;
        if file.metadata()?.len() != size {
            return Ok(false);
        }
        let mut file = file.take(size);
        let mut hash = digest::Context::new(&digest::SHA256);
        let mut buffer = vec![0; 64 << 10];
        loop {
            let n = file.read(&mut buffer)?;
            if n == 0 {
                return Ok(hex(hash.finish().as_ref()).eq_ignore_ascii_case(sha256));
            }
            hash.update(&buffer[..n]);
        }
    };
    read().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::addon::{assert_reason, Converter, Job};
    use serde_json::Value;
    use std::{
        ffi::OsString,
        net::{TcpListener, TcpStream},
        sync::{Arc, Mutex},
        time::Instant,
    };

    /// SHA-256 of "abc"
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn sha256(bytes: &[u8]) -> String {
        hex(digest::digest(&digest::SHA256, bytes).as_ref())
    }
    fn leak(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }
    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut out = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        out.write_all(bytes).unwrap();
        out.finish().unwrap()
    }

    /// A web server on this computer. It notes what is asked, and `answer` writes what comes back.
    struct Site {
        port: u16,
        asked: Arc<Mutex<Vec<String>>>,
    }
    fn site(answer: impl Fn(&str, &mut TcpStream) + Send + 'static) -> Site {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let asked: Arc<Mutex<Vec<String>>> = Default::default();
        let notes = asked.clone();
        std::thread::spawn(move || {
            for mut one in listener.incoming().flatten() {
                let (mut request, mut byte) = (vec![], [0]);
                while !request.ends_with(b"\r\n\r\n") && matches!(one.read(&mut byte), Ok(1)) {
                    request.push(byte[0]);
                }
                let request = String::from_utf8_lossy(&request);
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                notes.lock().unwrap().push(path.clone());
                answer(&path, &mut one);
            }
        });
        Site { port, asked }
    }
    /// Sends `body`, saying that it is `length` bytes long
    fn send(one: &mut TcpStream, length: usize, body: &[u8]) {
        let _ = write!(
            one,
            "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n"
        );
        let _ = one.write_all(body);
    }
    fn sent_on(one: &mut TcpStream, to: &str) {
        let _ = write!(
            one,
            "HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: \
             close\r\n\r\n"
        );
    }

    /// This computer's FFmpeg as the thing to download, and a data folder of its own
    struct Case {
        data: PathBuf,
        program: Vec<u8>,
        packed: Arc<Vec<u8>>,
    }
    impl Drop for Case {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.data);
        }
    }
    impl Case {
        fn new() -> Option<Case> {
            let path = std::env::var_os("PATH")?;
            let ffmpeg = std::env::split_paths(&path)
                .map(|folder| folder.join("ffmpeg"))
                .find(|p| p.is_file());
            let Some(ffmpeg) = ffmpeg.filter(|_| cfg!(unix)) else {
                eprintln!("note: skipped, there is no ffmpeg here");
                return None;
            };
            Some(Case::of(fs::read(ffmpeg).unwrap()))
        }
        fn of(program: Vec<u8>) -> Case {
            Case {
                data: std::env::temp_dir().join(format!("fetch-{}", random_hex(6))),
                packed: Arc::new(gzip(&program)),
                program,
            }
        }
        fn build(&self, url: String) -> Build {
            Build {
                os: std::env::consts::OS,
                arch: std::env::consts::ARCH,
                version: "8.1-1",
                url: leak(url),
                packed: self.packed.len() as u64,
                packed_sha256: leak(sha256(&self.packed)),
                unpacked: self.program.len() as u64,
                sha256: leak(sha256(&self.program)),
            }
        }
        /// A site that gives the file as it should
        fn honest(&self) -> Site {
            let packed = self.packed.clone();
            site(move |_, one| send(one, packed.len(), &packed))
        }
        fn url(site: &Site) -> String {
            format!("http://127.0.0.1:{}/ffmpeg.gz", site.port)
        }
        fn converter(&self, build: Build) -> Converter {
            let converter = Converter::for_test(&self.data, build, Duration::from_secs(2));
            // As at the start, without any FFmpeg on the computer
            converter.detect_for_test(None);
            converter
        }
        /// Every file that is left in the add-on's folder
        fn files(&self) -> Vec<OsString> {
            fn walk(folder: &Path, all: &mut Vec<OsString>) {
                for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
                    if entry.path().is_dir() {
                        walk(&entry.path(), all)
                    } else {
                        all.push(entry.file_name())
                    }
                }
            }
            let mut all = vec![];
            walk(&self.data, &mut all);
            all
        }
    }

    fn install(converter: &Converter) -> Value {
        let claim = converter.claim(Job::Downloading).unwrap();
        converter.install(&claim, "", None, |_| {});
        drop(claim);
        converter.status(false)
    }

    /// The installation fails with these words, and leaves nothing behind
    fn refused(case: &Case, build: Build, why: &str) {
        let converter = case.converter(build);
        let told = install(&converter);
        assert_eq!(told["State"], "failed", "{told}");
        assert!(told["Why"].as_str().unwrap().contains(why), "{why}: {told}");
        assert_reason(told["Why"].as_str().unwrap());
        assert!(converter.found().is_none());
        assert_eq!(case.files(), Vec::<OsString>::new(), "{why}");
    }

    #[test]
    fn a_good_download_is_installed() {
        let Some(case) = Case::new() else { return };
        let site = case.honest();
        let converter = case.converter(case.build(Case::url(&site)));
        let told = converter.status(false);
        eprintln!("absent: {told}");
        assert_eq!(told["State"], "absent");
        assert_eq!(told["CanInstall"], true);
        // An older version that goes
        let old = converter.folder().join("7.0");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("ffmpeg"), "old").unwrap();
        let told = install(&converter);
        eprintln!("ready: {told}");
        assert_eq!(told["State"], "ready", "{told}");
        assert_eq!(told["Source"], "added");
        assert_eq!(told["Why"], Value::Null);
        let program = converter.found().unwrap().program.clone();
        assert_eq!(program, converter.folder().join("8.1-1").join("ffmpeg"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&program).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        assert_eq!(case.files(), ["ffmpeg"].map(OsString::from));
        assert!(!old.exists());

        // The next start of the server, and one after somebody changed the file
        converter.detect_for_test(None);
        assert_eq!(converter.status(false)["State"], "ready");
        let mut changed = case.program.clone();
        *changed.last_mut().unwrap() ^= 1;
        fs::write(&program, changed).unwrap();
        let after = case.converter(case.build(Case::url(&site)));
        let told = after.status(false);
        eprintln!("changed: {told}");
        assert_eq!(told["State"], "failed");
        assert!(told["Why"].as_str().unwrap().contains("has been changed"));
        assert_reason(told["Why"].as_str().unwrap());
        assert!(after.found().is_none());
    }

    #[test]
    fn a_failed_installation_leaves_a_working_ffmpeg_at_work() {
        let Some(case) = Case::new() else { return };
        let site = case.honest();
        let build = Build {
            packed_sha256: ABC,
            ..case.build(Case::url(&site))
        };
        let converter = case.converter(build);
        let path = std::env::var_os("PATH");
        converter.detect_for_test(path.as_deref());
        let claim = converter.claim(Job::Downloading).unwrap();
        converter.install(&claim, "", path.as_deref(), |_| panic!("nobody is stopped"));
        drop(claim);
        let told = converter.status(false);
        assert_eq!(
            (told["State"].as_str(), told["Source"].as_str()),
            (Some("ready"), Some("system")),
            "{told}"
        );
        assert!(told["Why"]
            .as_str()
            .unwrap()
            .contains("not what it should be"));
        assert_reason(told["Why"].as_str().unwrap());
        assert_eq!(case.files(), Vec::<OsString>::new());
    }

    #[test]
    fn what_is_not_the_pinned_file_is_not_taken() {
        let case = Case::of(b"abc".repeat(1000));
        let site = case.honest();
        let good = case.build(Case::url(&site));
        let wrong = Build {
            packed_sha256: ABC,
            ..good
        };
        refused(&case, wrong, "not what it should be");
        let wrong = Build {
            sha256: ABC,
            ..good
        };
        refused(&case, wrong, "does not unpack");
        for unpacked in [good.unpacked - 1, good.unpacked + 1] {
            refused(&case, Build { unpacked, ..good }, "does not unpack");
        }
        // Longer than pinned
        let packed = good.packed - 1;
        refused(&case, Build { packed, ..good }, "larger than it should be");
        // Whole, and shorter than pinned
        let packed = good.packed + 1;
        refused(&case, Build { packed, ..good }, "broke off");
        // Not a program that can do the job: it passes the download and fails its test
        refused(&case, good, "does not work here");
    }

    #[test]
    fn a_download_that_breaks_off_or_stands_still() {
        let case = Case::of(b"abc".repeat(1000));
        let body = case.packed.clone();
        let broken = site(move |_, one| send(one, body.len(), &body[..body.len() / 2]));
        refused(&case, case.build(Case::url(&broken)), "broke off");
        let body = case.packed.clone();
        let stuck = site(move |_, one| {
            send(one, body.len(), &body[..body.len() / 2]);
            std::thread::sleep(Duration::from_secs(20));
        });
        let began = Instant::now();
        refused(&case, case.build(Case::url(&stuck)), "broke off");
        assert!(began.elapsed() < Duration::from_secs(10));
        refused(&case, case.build("http://127.0.0.1:9/x".into()), "reached");
        let gone = site(|_, one| {
            let _ = write!(one, "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
        });
        refused(&case, case.build(Case::url(&gone)), "not found");
        let shut = site(|_, one| {
            let _ = write!(one, "HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n");
        });
        refused(&case, case.build(Case::url(&shut)), "was refused");
    }

    #[test]
    fn where_it_may_be_sent_on_to() {
        let case = Case::of(b"abc".repeat(1000));
        // This computer by another name is not allowed, and is not asked
        let other = case.honest();
        let to = format!("http://localhost:{}/ffmpeg.gz", other.port);
        let first = site(move |_, one| sent_on(one, &to));
        refused(&case, case.build(Case::url(&first)), "not allowed");
        assert!(other.asked.lock().unwrap().is_empty());
        let elsewhere = site(|_, one| sent_on(one, "https://example.invalid/ffmpeg.gz"));
        refused(&case, case.build(Case::url(&elsewhere)), "not allowed");
        // Five requests at most: four times sent on is followed, five times is not
        for (times, why) in [(4, "does not work here"), (5, "not allowed")] {
            let packed = case.packed.clone();
            let port = Arc::new(Mutex::new(0));
            let own = port.clone();
            let chain = site(move |path, one| {
                let n: usize = path[1..].parse().unwrap_or(0);
                if n < times {
                    sent_on(
                        one,
                        &format!("http://127.0.0.1:{}/{}", own.lock().unwrap(), n + 1),
                    )
                } else {
                    send(one, packed.len(), &packed)
                }
            });
            *port.lock().unwrap() = chain.port;
            let url = format!("http://127.0.0.1:{}/0", chain.port);
            refused(&case, case.build(url), why);
            assert_eq!(chain.asked.lock().unwrap().len(), 5);
        }
    }

    #[test]
    fn too_little_space_is_said_before_anything_is_asked() {
        let case = Case::of(b"abc".into());
        let site = case.honest();
        let build = Build {
            unpacked: u64::MAX,
            ..case.build(Case::url(&site))
        };
        refused(&case, build, "too little free space");
        assert!(site.asked.lock().unwrap().is_empty());
    }

    #[test]
    fn the_reasons_for_not_installing_read_well() {
        let told = |converter: &Converter, why: &str| {
            let told = install(converter);
            let said = told["Why"].as_str().unwrap_or_default();
            assert!(said.contains(why), "{why}: {told}");
            assert_reason(said);
        };
        // No build for this computer
        let case = Case::of(b"abc".into());
        let none = Converter::new(&case.data);
        none.detect_for_test(None);
        if !none.can_install() {
            told(&none, "not available");
        }
        // A data folder that is a file
        let site = case.honest();
        fs::write(&case.data, "x").unwrap();
        told(
            &case.converter(case.build(Case::url(&site))),
            "cannot be written here",
        );
        fs::remove_file(&case.data).unwrap();
        // A folder where the program is to go
        let Some(case) = Case::new() else { return };
        let site = case.honest();
        let build = case.build(Case::url(&site));
        let converter = case.converter(build);
        let taken = place(&converter.folder(), &build).join("taken");
        fs::create_dir_all(taken).unwrap();
        told(&converter, "cannot be put in its place");
    }

    #[test]
    fn one_installation_at_a_time_and_how_far_it_is() {
        let case = Case::of(b"abc".repeat(1000));
        let body = case.packed.clone();
        let half = body.len() / 2;
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let slow = site(move |_, one| {
            send(one, body.len(), &body[..half]);
            let _ = wait.recv();
            let _ = one.write_all(&body[half..]);
        });
        let converter = Arc::new(case.converter(case.build(Case::url(&slow))));
        let claim = converter.claim(Job::Downloading).unwrap();
        let other = converter.clone();
        let running = std::thread::spawn(move || other.install(&claim, "", None, |_| {}));
        let began = Instant::now();
        let told = loop {
            let told = converter.status(false);
            if told["Done"].as_u64() == Some(half as u64) {
                break told;
            }
            assert!(began.elapsed() < Duration::from_secs(10), "{told}");
            std::thread::sleep(Duration::from_millis(10));
        };
        eprintln!("downloading: {told}");
        assert_eq!(told["State"], "downloading");
        assert!(converter.claim(Job::Downloading).is_err());
        assert!(converter.claim(Job::Removing).is_err());
        go.send(()).unwrap();
        running.join().unwrap();
        assert!(converter.claim(Job::Testing).is_ok());
    }

    #[test]
    fn only_what_was_installed_is_taken() {
        let folder = std::env::temp_dir().join(format!("install-{}", random_hex(6)));
        let build = Build {
            os: "linux",
            arch: "x86_64",
            version: "8.1-1",
            url: "",
            packed: 1,
            packed_sha256: ABC,
            unpacked: 3,
            sha256: ABC,
        };
        assert!(added(&folder, Some(&build)).is_none());
        let program = place(&folder, &build);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        let why = |b| {
            let why = added(&folder, b).unwrap().unwrap_err();
            assert_reason(&why);
            why
        };
        assert!(why(Some(&build)).contains("another version"));
        fs::write(&program, "abc").unwrap();
        assert_eq!(added(&folder, Some(&build)).unwrap().unwrap(), program);
        assert!(why(None).contains("no build"));
        for changed in ["abd", "abcd", ""] {
            fs::write(&program, changed).unwrap();
            assert!(why(Some(&build)).contains("changed"), "{changed}");
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn where_the_source_and_licence_are() {
        let at = |url| {
            about(&Build {
                os: "linux",
                arch: "x86_64",
                version: "8.1-1",
                url,
                packed: 1,
                packed_sha256: ABC,
                unpacked: 1,
                sha256: ABC,
            })
        };
        let release = "https://github.com/bee-zed/crabaret/releases";
        assert_eq!(
            at("https://github.com/bee-zed/crabaret/releases/download/ffmpeg-8.1-1/ffmpeg.gz"),
            Some(format!("{release}/tag/ffmpeg-8.1-1"))
        );
        assert_eq!(at("http://127.0.0.1:9/ffmpeg.gz"), None);
        assert_eq!(at(""), None);
    }

    #[test]
    fn the_table_is_sound() {
        for b in BUILDS {
            assert!(b
                .url
                .starts_with("https://github.com/bee-zed/crabaret/releases/"));
            assert!(!b.version.is_empty() && !b.version.starts_with('.'));
            assert!(b
                .version
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-".contains(&c)));
            for hash in [b.packed_sha256, b.sha256] {
                assert!(hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()));
            }
            assert!(b.packed > 0 && b.unpacked > 0 && b.unpacked < 1 << 30);
            assert!(about(b).is_some());
        }
    }
}
