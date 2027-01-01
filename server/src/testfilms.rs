//! Tiny films for tests, made on the spot by the computer's own FFmpeg. Where there is none, the
//! tests that need one are skipped with a note.
use std::path::{Path, PathBuf};
use std::process::Command;

/// An MP4 file that says nothing but this, without FFmpeg: when it was made, in seconds since 1970,
/// and tags such as `b"\xa9day"`
pub fn mp4_saying(made: Option<u64>, tags: &[(&[u8], &str)]) -> Vec<u8> {
    let atom = |kind: &[u8], body: &[u8]| {
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, body].concat()
    };
    let mut mvhd = vec![0; 4];
    mvhd.extend((made.map_or(0, |t| t + 2_082_844_800) as u32).to_be_bytes());
    mvhd.resize(100, 0);
    let list: Vec<u8> = tags
        .iter()
        .flat_map(|(kind, value)| {
            let data = [&[0, 0, 0, 1, 0, 0, 0, 0], value.as_bytes()].concat();
            atom(kind, &atom(b"data", &data))
        })
        .collect();
    let meta = [vec![0; 4], atom(b"ilst", &list)].concat();
    let moov = [atom(b"mvhd", &mvhd), atom(b"udta", &atom(b"meta", &meta))].concat();
    [atom(b"ftyp", b"isom"), atom(b"moov", &moov)].concat()
}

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
    /// A longer film with H.264 picture and AC3 sound, `rate` pictures a second. Needs an FFmpeg
    /// with libx264.
    pub fn long(&self, name: &str, rate: &str, seconds: u32) -> PathBuf {
        let path = self.dir.join(name);
        let picture = format!("testsrc2=s=320x180:r={rate}:d={seconds}");
        let sound = format!("sine=f=440:r=48000:d={seconds}");
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", &picture])
            .args(["-f", "lavfi", "-i", &sound])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-c:a", "ac3"])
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
    /// Two sounds of different pitch with something else between them: in MKV a track of words, and
    /// an attached picture besides; in MOV a data track
    pub fn with_two_sounds(&self, name: &str) -> PathBuf {
        let path = self.dir.join(name);
        let mkv = name.ends_with(".mkv");
        let (words, cover) = (self.dir.join("words.srt"), self.dir.join("cover.png"));
        std::fs::write(&words, "1\n00:00:00,100 --> 00:00:01,000\nwords\n").unwrap();
        run(Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=64x64"])
            .args(["-frames:v", "1"])
            .arg(&cover));
        let mut command = Command::new("ffmpeg");
        command
            .args(["-v", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=s=64x64:r=25:d=3"])
            .args(["-f", "lavfi", "-i", "sine=f=440:r=48000:d=3"])
            .args(["-f", "lavfi", "-i", "sine=f=1760:r=48000:d=3"])
            .arg("-i")
            .arg(&words)
            .args(["-c:v", "mpeg4", "-g", "12", "-c:a", "ac3"]);
        if mkv {
            command
                .args(["-map", "0:v", "-map", "1:a", "-map", "3:s", "-map", "2:a"])
                .args(["-c:s", "srt", "-attach"])
                .arg(&cover)
                .args(["-metadata:s:t", "mimetype=image/png"]);
            run(command.arg(&path));
        } else {
            // The data track that a time code makes is written last: copied once more to move it
            let first = self.dir.join("with-timecode.mov");
            command
                .args(["-map", "0:v", "-map", "1:a", "-map", "2:a"])
                .args(["-timecode", "00:00:00:00"]);
            run(command.arg(&first));
            run(Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-i"])
                .arg(&first)
                .args([
                    "-map", "0:v", "-map", "0:a:0", "-map", "0:d", "-map", "0:a:1",
                ])
                .args(["-c", "copy", "-map_metadata", "-1"])
                .arg(&path));
        }
        path
    }
    /// How many times a second the sound goes up and down, after it was converted as `-map 0:a:N`
    /// takes it
    pub fn pitch_of_converted(&self, film: &Path, ordinal: usize) -> f64 {
        let samples = run(Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(film)
            .args(["-map", &format!("0:a:{ordinal}"), "-ac", "1", "-ar", "8000"])
            .args(["-t", "2", "-f", "s16le", "-"]));
        let samples: Vec<i16> = samples
            .as_chunks::<2>()
            .0
            .iter()
            .map(|two| i16::from_le_bytes(*two))
            .collect();
        let rises = samples.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        rises as f64 * 8000.0 / samples.len() as f64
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
