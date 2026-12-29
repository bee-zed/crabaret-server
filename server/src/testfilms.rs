//! Tiny films for tests, made on the spot by the computer's own FFmpeg. Where there is none, the
//! tests that need one are skipped with a note.
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Films {
    dir: PathBuf,
}
impl Drop for Films {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
impl Films {
    pub fn new(name: &str) -> Option<Films> {
        let works = |program| Command::new(program).arg("-version").output().is_ok();
        if !works("ffmpeg") || !works("ffprobe") {
            eprintln!("note: {name}: skipped, there is no ffmpeg and ffprobe here");
            return None;
        }
        let dir = std::env::temp_dir().join(format!("films-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Some(Films { dir })
    }
    /// Three seconds of a small picture with pictures out of order, and AC3 sound. `picture` goes
    /// before the picture's input, `out` before the output. Only encoders that every FFmpeg has.
    pub fn make(&self, name: &str, picture: &[&str], out: &[&str]) -> PathBuf {
        let path = self.dir.join(name);
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y"])
            .args(picture)
            .args(["-f", "lavfi", "-i", "testsrc2=s=64x64:r=25:d=3"])
            .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=3"])
            .args(["-c:v", "mpeg4", "-bf", "2", "-g", "12", "-c:a", "ac3"])
            .args(out)
            .arg(&path));
        path
    }
    /// The same streams in a new file; `from` goes before the input
    pub fn copy(&self, name: &str, film: &Path, from: &[&str]) -> PathBuf {
        let path = self.dir.join(name);
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y"])
            .args(from)
            .arg("-i")
            .arg(film)
            .args(["-c", "copy"])
            .arg(&path));
        path
    }
    pub fn copy_without_picture(&self, name: &str, film: &Path) -> PathBuf {
        let path = self.dir.join(name);
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(film)
            .args(["-vn", "-c", "copy"])
            .arg(&path));
        path
    }
}
/// Whether this FFmpeg has an encoder or a decoder: `has("encoder", "libx264")`
pub fn has(what: &str, name: &str) -> bool {
    let asked = format!("{what}={name}");
    Command::new("ffmpeg")
        .args(["-hide_banner", "-h", &asked])
        .output()
        .is_ok_and(|out| {
            let said = String::from_utf8_lossy(&out.stdout).to_lowercase();
            said.starts_with(&format!("{what} "))
        })
}
fn run(command: &mut Command) -> Vec<u8> {
    let done = command.output().unwrap();
    let said = String::from_utf8_lossy(&done.stderr);
    assert!(done.status.success(), "{command:?}: {said}");
    done.stdout
}

pub struct Packet {
    pub pts: f64,
    pub key: bool,
}
/// What ffprobe says: where the film's clock starts, and the picture's packets
pub fn packets(film: &Path) -> (f64, Vec<Packet>) {
    let ask = |what: &[&str]| {
        let out = run(Command::new("ffprobe")
            .args(["-v", "error", "-of", "csv=p=0"])
            .args(what)
            .arg(film));
        String::from_utf8(out).unwrap()
    };
    let start = ask(&["-show_entries", "format=start_time"]);
    let packets = ask(&[
        "-select_streams",
        "V:0",
        "-show_entries",
        "packet=pts_time,flags",
    ]);
    let packets = packets
        .lines()
        .filter_map(|line| {
            let mut parts = line.split(',');
            Some(Packet {
                pts: parts.next()?.parse().ok()?,
                key: parts.next()?.starts_with('K'),
            })
        })
        .collect();
    (start.trim().parse().unwrap(), packets)
}
