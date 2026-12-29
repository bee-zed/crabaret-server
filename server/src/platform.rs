//! Everything that differs between Linux (with Android) and Windows. The rest of the program asks
//! here and does not look at the system itself.
use std::{
    fs, io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::{Path, PathBuf},
};

/// Names Windows gives another meaning: C:, streams (film.mp4:x), devices (NUL, COM1), and what it
/// changes silently (a dot at the end)
fn odd_on_windows(s: &str) -> bool {
    let base = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let numbered = |d: &str| {
        base.strip_prefix(d).is_some_and(|n| {
            n.chars().count() == 1 && n.chars().all(|c| matches!(c, '0'..='9' | '¹' | '²' | '³'))
        })
    };
    s.contains([':', '\\', '/', '*', '?', '"', '<', '>', '|', '\0'])
        || s.ends_with(['.', ' '])
        || ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str())
        || numbered("COM")
        || numbered("LPT")
}
/// Whether one part of a path from outside could mean something other than a file with that name
pub fn odd_name(s: &str) -> bool {
    cfg!(windows) && odd_on_windows(s)
}

/// Listens on one address, or without one on IPv6 and IPv4 with one socket. Windows has to be asked
/// for that. Without IPv6: IPv4 only.
pub fn listen(port: u16, only: Option<IpAddr>) -> io::Result<std::net::TcpListener> {
    let both = || -> io::Result<socket2::Socket> {
        let s = socket2::Socket::new(socket2::Domain::IPV6, socket2::Type::STREAM, None)?;
        s.set_only_v6(false)?;
        Ok(s)
    };
    let ready = |s: socket2::Socket, a: SocketAddr| -> io::Result<std::net::TcpListener> {
        // On Linux: a port that was in use a moment ago can be taken again. On Windows the same
        // option would let two programs share it.
        #[cfg(unix)]
        s.set_reuse_address(true)?;
        s.bind(&a.into())?;
        s.listen(1024)?;
        s.set_nonblocking(true)?;
        Ok(s.into())
    };
    if let Some(a) = only {
        return ready(
            socket2::Socket::new(
                socket2::Domain::for_address((a, port).into()),
                socket2::Type::STREAM,
                None,
            )?,
            (a, port).into(),
        );
    }
    // Windows lets a socket for both share its port with another program's IPv4 socket, so ask for
    // IPv4 alone first
    #[cfg(windows)]
    drop(std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))?);
    match both().and_then(|s| ready(s, (Ipv6Addr::UNSPECIFIED, port).into())) {
        Err(e) if e.kind() != io::ErrorKind::AddrInUse => ready(
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None)?,
            (Ipv4Addr::UNSPECIFIED, port).into(),
        ),
        r => r,
    }
}

#[cfg(unix)]
mod system {
    use super::*;
    pub use std::os::unix::fs::FileExt;
    use std::os::{
        fd::AsRawFd,
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    };

    /// Where choosing a folder begins when nothing else is set
    pub fn top() -> PathBuf {
        "/".into()
    }
    pub fn drives() -> Vec<PathBuf> {
        vec![]
    }
    pub fn real(p: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(p)
    }
    /// A path in the one way this system writes it
    pub fn plain(p: PathBuf) -> PathBuf {
        p
    }
    pub fn hidden(_: &fs::Metadata) -> bool {
        false
    }
    /// Opens for reading, without waiting for the other end of what is no real file
    pub fn open(p: &Path) -> io::Result<fs::File> {
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(p)
    }
    /// Where an open file really lies. `p`: the name it was opened by. Err: nowhere any more.
    pub fn place(f: &fs::File, p: &Path) -> io::Result<PathBuf> {
        let gone = || io::Error::from(io::ErrorKind::NotFound);
        match fs::read_link(format!("/proc/self/fd/{}", f.as_raw_fd())) {
            Ok(r) if r.is_absolute() => {
                if r.as_os_str().as_bytes().ends_with(b" (deleted)")
                    && fs::symlink_metadata(&r).is_err()
                {
                    Err(gone())
                } else {
                    Ok(r)
                }
            }
            // A system without that: the file with this name has to be the open one
            _ => {
                let (r, m) = (real(p)?, f.metadata()?);
                let n = fs::symlink_metadata(&r)?;
                if (n.dev(), n.ino()) == (m.dev(), m.ino()) {
                    Ok(r)
                } else {
                    Err(gone())
                }
            }
        }
    }
    /// Bytes this program may still use, and used bytes, on the disk that holds `p`
    pub fn space(p: &Path) -> Option<(u64, u64)> {
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        // SAFETY: A struct of plain numbers, for which all zeros is a valid value.
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a C string that ends in a zero byte, and `s` is a struct of the right kind
        // that the call may write to. Both live until it returns.
        if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
            return None;
        }
        Some((
            s.f_bavail as u64 * s.f_frsize as u64,
            (s.f_blocks as u64).saturating_sub(s.f_bfree as u64) * s.f_frsize as u64,
        ))
    }
    /// How many files and connections this program may have open. Asks for more first, as the usual
    /// limit is often far below what is allowed.
    pub fn files() -> u64 {
        // SAFETY: A struct of plain numbers, for which all zeros is a valid value.
        let mut l: libc::rlimit = unsafe { std::mem::zeroed() };
        // SAFETY: `l` is a struct of the right kind that the call may write to.
        if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) } != 0 {
            return 1024;
        }
        let more = libc::rlimit {
            rlim_cur: l.rlim_max.min(8192).max(l.rlim_cur),
            rlim_max: l.rlim_max,
        };
        // SAFETY: The call only reads `more`, which lives until it returns.
        if unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &more) } == 0 {
            l = more
        }
        l.rlim_cur as u64
    }
    /// Memory in use now, as the system counts it
    pub fn memory() -> u64 {
        let s = fs::read_to_string("/proc/self/status").unwrap_or_default();
        s.lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or(0)
            * 1024
    }
    /// Processor time used so far, in milliseconds
    pub fn processor() -> u64 {
        // SAFETY: A struct of plain numbers, for which all zeros is a valid value.
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        // SAFETY: `t` is a struct of the right kind that the call may write to.
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
        t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000
    }
    /// Milliseconds since the device was switched on, sleep included
    pub fn uptime() -> u64 {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        const CLOCK: libc::clockid_t = libc::CLOCK_BOOTTIME;
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
        // SAFETY: A struct of plain numbers, for which all zeros is a valid value.
        let mut t: libc::timespec = unsafe { std::mem::zeroed() };
        // SAFETY: `t` is a struct of the right kind that the call may write to.
        unsafe { libc::clock_gettime(CLOCK, &mut t) };
        t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000
    }
    /// A name for the time since the device was switched on, empty where the system has none
    pub fn this_start() -> String {
        fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .map(|s| s.trim().into())
            .unwrap_or_default()
    }
    /// A new file that only this user can read
    pub fn create_private(p: &Path) -> io::Result<fs::File> {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(p)
    }
    /// Closes a file to the computer's other users
    pub fn make_private(p: &Path) {
        if fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o077 != 0) {
            fs::set_permissions(p, fs::Permissions::from_mode(0o600)).ok();
        }
    }
    /// Lets this user, and nobody else, run a program
    pub fn make_runnable(p: &Path) -> io::Result<()> {
        fs::set_permissions(p, fs::Permissions::from_mode(0o700))
    }
    /// Puts a finished file in the place of an older one
    pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
    /// Lets a helper program give way to everything else
    pub fn lower_priority(child: &std::process::Child) {
        // SAFETY: The call takes three plain numbers and touches no memory of ours.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, child.id(), 10) };
    }
    /// Only Windows gives a helper program a window of its own
    pub fn no_window(_: &mut std::process::Command) {}
    /// Waits until the system asks this program to end
    pub async fn asked_to_stop() {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("signals")
            .recv()
            .await;
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows_sys::Win32::{
        Foundation::FILETIME,
        Storage::FileSystem::{
            GetDiskFreeSpaceExW, GetLogicalDrives, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM,
        },
        System::{
            ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            SystemInformation::GetTickCount64,
            Threading::{
                GetCurrentProcess, GetProcessTimes, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
            },
        },
    };

    /// Reading at a place in a file, as Linux has it
    pub trait FileExt {
        fn read_at(&self, b: &mut [u8], at: u64) -> io::Result<usize>;
        fn read_exact_at(&self, b: &mut [u8], at: u64) -> io::Result<()>;
    }
    impl FileExt for fs::File {
        fn read_at(&self, b: &mut [u8], at: u64) -> io::Result<usize> {
            std::os::windows::fs::FileExt::seek_read(self, b, at)
        }
        fn read_exact_at(&self, mut b: &mut [u8], mut at: u64) -> io::Result<()> {
            while !b.is_empty() {
                match self.read_at(b, at) {
                    Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                    Ok(n) => {
                        b = &mut b[n..];
                        at += n as u64
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
    }
    /// The empty path: above all drives. Every path begins with it.
    pub fn top() -> PathBuf {
        PathBuf::new()
    }
    pub fn drives() -> Vec<PathBuf> {
        // SAFETY: The call takes no arguments and touches no memory of ours.
        let n = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| n >> i & 1 == 1)
            .map(|i| format!("{}:\\", (b'A' + i) as char).into())
            .collect()
    }
    /// The real place of a file, written the way people write it: C:\Films and not \\?\C:\Films.
    /// Names that only work with that sign keep it.
    pub fn real(p: &Path) -> io::Result<PathBuf> {
        let r = fs::canonicalize(p)?;
        let short = r
            .to_str()
            .and_then(|s| {
                s.strip_prefix(r"\\?\")
                    .map(|s| match s.strip_prefix(r"UNC\") {
                        Some(u) => format!(r"\\{u}"),
                        None => s.into(),
                    })
            })
            .map(PathBuf::from);
        Ok(match short {
            Some(s) if fs::canonicalize(&s).is_ok_and(|x| x == r) => s,
            _ => r,
        })
    }
    pub fn open(p: &Path) -> io::Result<fs::File> {
        fs::File::open(p)
    }
    /// Making links takes the rights of an administrator here, so looking at the name again is
    /// enough
    pub fn place(_: &fs::File, p: &Path) -> io::Result<PathBuf> {
        real(p)
    }
    /// C:/Films, as somebody may write it in the settings file, is C:\Films. Ids are made from
    /// paths, so one place needs one name.
    pub fn plain(p: PathBuf) -> PathBuf {
        p.components().collect()
    }
    /// What Windows hides: the recycle bin and folders of the system. The top of a drive counts as
    /// hidden too, so only ask about what is inside a folder.
    pub fn hidden(m: &fs::Metadata) -> bool {
        m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
    }
    pub fn space(p: &Path) -> Option<(u64, u64)> {
        let mut w: Vec<u16> = p.as_os_str().encode_wide().collect();
        if w.contains(&0) {
            return None;
        }
        w.push(0);
        // SAFETY: `w` is wide text that ends in a zero and has no zero inside, and the three
        // numbers are ours to write to. All live until the call returns.
        let (mut mine, mut all, mut free) = (0u64, 0u64, 0u64);
        (unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut mine, &mut all, &mut free) } != 0)
            .then_some((mine, all.saturating_sub(free)))
    }
    pub fn files() -> u64 {
        8192
    }
    pub fn memory() -> u64 {
        // SAFETY: A struct of plain numbers, for which all zeros is a valid value.
        let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: `m` is a struct of the right kind, and its size is passed along, so the call
        // writes no further. The handle for this process is always valid.
        if unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, m.cb) } == 0 {
            return 0;
        }
        m.WorkingSetSize as u64
    }
    pub fn processor() -> u64 {
        // SAFETY: An array of structs of plain numbers, for which all zeros is a valid value.
        let mut t: [FILETIME; 4] = unsafe { std::mem::zeroed() };
        let [made, ended, kernel, user] = &mut t;
        // SAFETY: The call writes to four different structs of `t`. The handle for this process is
        // always valid.
        if unsafe { GetProcessTimes(GetCurrentProcess(), made, ended, kernel, user) } == 0 {
            return 0;
        }
        let ms = |t: &FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) / 10_000;
        ms(kernel) + ms(user)
    }
    pub fn uptime() -> u64 {
        // SAFETY: The call takes no arguments and touches no memory of ours.
        unsafe { GetTickCount64() }
    }
    pub fn this_start() -> String {
        String::new()
    }
    // Files get the rights of the folder they are in. The installed program keeps its data in the
    // user's own profile, which other users cannot read.
    pub fn create_private(p: &Path) -> io::Result<fs::File> {
        fs::OpenOptions::new().write(true).create_new(true).open(p)
    }
    pub fn make_private(_: &Path) {}
    /// Its name says that it is a program
    pub fn make_runnable(_: &Path) -> io::Result<()> {
        Ok(())
    }
    /// Lets a helper program give way to everything else
    pub fn lower_priority(child: &std::process::Child) {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: The handle is the child's own and open as long as `child` is.
        unsafe { SetPriorityClass(child.as_raw_handle(), BELOW_NORMAL_PRIORITY_CLASS) };
    }
    /// Without this a console program opens a window when the server has none
    pub fn no_window(command: &mut std::process::Command) {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    /// A virus scanner may hold a new file for a moment
    pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
        for _ in 0..10 {
            match fs::rename(from, to) {
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    std::thread::sleep(std::time::Duration::from_millis(50))
                }
                r => return r,
            }
        }
        fs::rename(from, to)
    }
    /// The console window is closed, or the computer shuts down
    pub async fn asked_to_stop() {
        use tokio::signal::windows::{ctrl_break, ctrl_close, ctrl_shutdown};
        let (mut a, mut b, mut c) = (
            ctrl_break().expect("signals"),
            ctrl_close().expect("signals"),
            ctrl_shutdown().expect("signals"),
        );
        tokio::select! { _ = a.recv() => {} _ = b.recv() => {} _ = c.recv() => {} }
    }
}
pub use system::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::random_hex;
    #[test]
    fn names_with_another_meaning() {
        for s in [
            "C:",
            "c:",
            "a:b",
            "film.mp4::$DATA",
            "NUL",
            "nul.txt",
            "Com1.js",
            "lpt9",
            "a\\b",
            "x.",
            "x ",
            "con .txt",
            "CONIN$",
        ] {
            assert!(odd_on_windows(s), "{s}")
        }
        for s in [
            "index.html",
            "main.a1b2.chunk.js",
            "console.js",
            "com.js",
            "COM10",
            "Amélie (2001).mp4",
            "nullen.m4s",
        ] {
            assert!(!odd_on_windows(s), "{s}")
        }
    }
    #[test]
    fn listens_on_both_kinds_of_address_and_refuses_a_second_program() {
        let l = listen(0, None).unwrap();
        let p = l.local_addr().unwrap().port();
        std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, p)).unwrap();
        if l.local_addr().unwrap().is_ipv6() {
            std::net::TcpStream::connect((Ipv6Addr::LOCALHOST, p)).unwrap();
        }
        assert_eq!(
            listen(p, None).unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        let other = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        assert_eq!(
            listen(other.local_addr().unwrap().port(), None)
                .unwrap_err()
                .kind(),
            io::ErrorKind::AddrInUse
        );
    }
    #[test]
    fn numbers_and_files() {
        let d = std::env::temp_dir().join(format!("platform-{}", random_hex(4)));
        fs::create_dir_all(d.join("Größe 映画")).unwrap();
        let r = real(&d.join("Größe 映画")).unwrap();
        assert!(!r.to_string_lossy().starts_with(r"\\?\") && r.ends_with("Größe 映画"));
        let (free, used) = space(&d).unwrap();
        assert!(free > 0 && used > 0 && memory() > 100_000);
        let (a, b) = (d.join("a"), d.join("b"));
        io::Write::write_all(&mut create_private(&a).unwrap(), b"0123456789").unwrap();
        assert!(create_private(&a).is_err());
        fs::write(&b, "old").unwrap();
        // Also while somebody reads the old one
        let _open = fs::File::open(&b).unwrap();
        replace(&a, &b).unwrap();
        let (f, mut t) = (fs::File::open(&b).unwrap(), [0; 4]);
        f.read_exact_at(&mut t, 3).unwrap();
        assert!(
            &t == b"3456"
                && f.read_exact_at(&mut t, 8).is_err()
                && f.read_at(&mut t, 10).unwrap() == 0
        );
        // A path longer than the 260 letters Windows once allowed
        let long = (0..12).fold(d.clone(), |p, n| {
            p.join(format!("a folder with a rather long name {n}"))
        });
        fs::create_dir_all(&long).unwrap();
        fs::write(long.join("x.txt"), "x").unwrap();
        assert!(fs::read(real(&long).unwrap().join("x.txt")).is_ok());
        drop((_open, f));
        fs::remove_dir_all(d).unwrap();
    }
}
