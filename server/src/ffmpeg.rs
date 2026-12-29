//! Converting a film's sound with FFmpeg: what to ask it for. The picture is copied as it is.
//!
//! FFmpeg writes a fragmented MP4 to its standard output. Its times are those of the film, moved
//! `SHIFT` seconds later, and do not start again at zero after a seek.
use std::ffi::OsString;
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

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn a_start_just_after_the_keyframe_before() {
        assert_eq!(start_for(None, 0.0), 0.0);
        assert_eq!(start_for(Some(0.0), 6.0), 0.0);
        assert_eq!(start_for(Some(10.0), 20.0), 10.5);
        assert_eq!(start_for(Some(10.0), 10.5), 10.25);
    }
}
