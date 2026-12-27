//! Subtitles stored inside MKV and MP4 films. They are taken out when somebody first asks for them,
//! all languages in one go, and kept.
use crate::{
    mkv::{Mkv, Packing},
    platform::FileExt,
    probe::{self, be, boxes, find, Track},
    subtitles::{self, Cue},
    util::*,
};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// Text that can be turned into what every player knows. Subtitles made of pictures cannot.
pub fn text(codec: &str) -> bool {
    matches!(codec, "subrip" | "ass" | "webvtt" | "mov_text")
}
/// All the text taken out of one film. A whole series on one disc has less than a tenth of this.
const TEXT: usize = 32 << 20;
const LINES: usize = 500_000;
/// One film at a time: this reads through a whole film in the worst case, and a second request for
/// the same film should wait for the first.
static BUSY: Mutex<()> = Mutex::new(());

/// Where the subtitles of a film are kept, and the mark of its present state
fn place(dir: &Path, id: &str, film: &Path) -> Option<(PathBuf, String)> {
    let m = fs::metadata(film).ok()?;
    Some((
        dir.join("subtitles").join(id),
        format!("{}-{}", m.modified().map(to_ticks).unwrap_or(0), m.len()),
    ))
}
/// The subtitles of track `n`, if they were taken out before
pub fn kept(dir: &Path, id: &str, film: &Path, n: usize) -> Option<Vec<u8>> {
    let (keep, mark) = place(dir, id, film)?;
    fs::read(keep.join(format!("{mark}-{n}.srt"))).ok()
}
/// The same, and they are taken out now if they were not
pub fn get(dir: &Path, id: &str, film: &Path, tracks: &[Track], n: usize) -> Option<Vec<u8>> {
    if !text(&tracks.get(n)?.codec) {
        return None;
    }
    let (keep, mark) = place(dir, id, film)?;
    let file = keep.join(format!("{mark}-{n}.srt"));
    let _one = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(b) = fs::read(&file) {
        return Some(b);
    }
    let start = std::time::Instant::now();
    let all = extract(film, tracks)?;
    log(format!(
        "took {} subtitles out of {} in {:.1} s",
        all.len(),
        film.display(),
        start.elapsed().as_secs_f64()
    ));
    // What was kept for an earlier version of the film is no longer right
    let _ = fs::remove_dir_all(&keep);
    let save = || -> std::io::Result<()> {
        fs::create_dir_all(&keep)?;
        for (n, c) in &all {
            let part = keep.join(format!("{n}.part"));
            fs::write(&part, subtitles::write(c, "srt").unwrap().1)?;
            fs::rename(part, keep.join(format!("{mark}-{n}.srt")))?;
        }
        Ok(())
    };
    if let Err(e) = save() {
        log(format!("cannot keep subtitles: {e}"))
    }
    all.get(&n)
        .map(|c| subtitles::write(c, "srt").unwrap().1.into_bytes())
}
/// Forgets films that are gone
pub fn tidy(dir: &Path, known: impl Fn(&str) -> bool) {
    for e in fs::read_dir(dir.join("subtitles"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if !known(&e.file_name().to_string_lossy()) {
            let _ = fs::remove_dir_all(e.path());
        }
    }
}
/// Every text track of a film, by its place among the tracks
pub fn extract(film: &Path, tracks: &[Track]) -> Option<HashMap<usize, Vec<Cue>>> {
    let mut all = if probe::is_mkv(film) {
        mkv(film, tracks, true)?
    } else {
        mp4(film, tracks)?
    };
    for c in all.values_mut() {
        finish(c)
    }
    Some(all)
}
fn finish(c: &mut Vec<Cue>) {
    c.sort_by_key(|c| c.from);
    // A line without a stated end stays until the next one, five seconds at most
    let mut next = i64::MAX;
    for k in (0..c.len()).rev() {
        if let Some(n) = c.get(k + 1).filter(|n| n.from > c[k].from) {
            next = n.from
        }
        if c[k].to == i64::MAX {
            c[k].to = next.min(c[k].from.saturating_add(5 * TICKS))
        }
        // An empty line would end the text too early
        c[k].text = c[k]
            .text
            .replace('\r', "")
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
            .replace("-->", "->");
    }
    c.retain(|c| !c.text.is_empty() && c.to > c.from && c.from >= 0);
}
fn plain(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_matches('\0').to_string()
}
/// The words of a styled line: ReadOrder,Layer,Style,Name,MarginL,MarginR,MarginV,Effect,Text
fn ass(b: &[u8]) -> String {
    let s = plain(b);
    let Some(t) = s.splitn(9, ',').nth(8) else {
        return String::new();
    };
    let (mut out, mut rest, mut drawing) = (String::new(), t, false);
    while let Some(a) = rest.find('{') {
        let Some(z) = rest[a..].find('}') else { break };
        if !drawing {
            out.push_str(&rest[..a])
        }
        // \p1 starts a drawing made of numbers, \p0 ends it
        for tag in rest[a + 1..a + z].split('\\') {
            if let Some(d) = tag
                .strip_prefix('p')
                .and_then(|d| d.trim().parse::<u32>().ok())
            {
                drawing = d > 0
            }
        }
        rest = &rest[a + z + 1..];
    }
    if !drawing {
        out.push_str(rest)
    }
    out.replace("\\N", "\n")
        .replace("\\n", "\n")
        .replace("\\h", " ")
}
fn unpack(p: &Packing, d: Vec<u8>) -> Option<Vec<u8>> {
    match p {
        Packing::None => Some(d),
        Packing::Prefix(h) => Some([&h[..], &d].concat()),
        Packing::Zlib => {
            let mut o = vec![];
            flate2::read::ZlibDecoder::new(&d[..])
                .take(1 << 20)
                .read_to_end(&mut o)
                .ok()?;
            Some(o)
        }
        Packing::Unknown => None,
    }
}
fn mkv(film: &Path, tracks: &[Track], index: bool) -> Option<HashMap<usize, Vec<Cue>>> {
    let mut m = Mkv::open(film)?;
    // number inside the file -> (place, packing)
    let of: HashMap<u64, (usize, Packing)> = tracks
        .iter()
        .enumerate()
        .filter(|t| text(&t.1.codec))
        .filter_map(|(n, t)| {
            Some((
                t.number,
                (
                    n,
                    m.entries
                        .iter()
                        .find(|e| e.number == t.number)?
                        .packing
                        .clone(),
                ),
            ))
        })
        .collect();
    let wanted: Vec<u64> = of.keys().copied().collect();
    let run = |m: &mut Mkv, index: bool| {
        let (mut left, mut lines) = (TEXT, 0);
        let mut all: HashMap<usize, Vec<Cue>> = of.values().map(|o| (o.0, vec![])).collect();
        let mut out = |b: crate::mkv::Block| {
            let (n, packing) = &of[&b.track];
            if left == 0 || lines >= LINES {
                return;
            }
            let Some(d) = unpack(packing, b.data) else {
                return;
            };
            (left, lines) = (left.saturating_sub(d.len()), lines + 1);
            let text = if tracks[*n].codec == "ass" {
                ass(&d)
            } else {
                plain(&d)
            };
            all.get_mut(n).unwrap().push(Cue {
                from: b.at,
                to: b.length.map_or(i64::MAX, |l| b.at.saturating_add(l)),
                text,
            });
        };
        let whole = if index {
            m.indexed(&wanted, &mut out)
        } else {
            m.walk(&|t| wanted.contains(&t), &mut out)
        };
        (whole, all)
    };
    if index {
        if let (true, all) = run(&mut m, true) {
            return Some(all);
        }
    }
    let (whole, all) = run(&mut m, false);
    // A film that is still being copied gets its subtitles when it is complete
    if !whole && all.values().all(Vec::is_empty) {
        return None;
    }
    Some(all)
}
fn mp4(film: &Path, tracks: &[Track]) -> Option<HashMap<usize, Vec<Cue>>> {
    let mut f = fs::File::open(film).ok()?;
    let moov = probe::moov(&mut f)?;
    let film_scale = find(&moov, &[b"mvhd"]).and_then(probe::timing)?.0.max(1);
    let (mut all, mut left) = (HashMap::new(), TEXT);
    for (_, trak) in boxes(&moov).into_iter().filter(|b| b.0 == b"trak") {
        let number = probe::mp4_number(trak);
        let Some(n) = tracks
            .iter()
            .position(|t| t.number == number && t.codec == "mov_text")
        else {
            continue;
        };
        all.insert(
            n,
            mp4_track(&f, trak, film_scale, &mut left).unwrap_or_default(),
        );
    }
    Some(all)
}
/// Takes no more than `left` bytes of text. Many samples may point at one place in the file, so its
/// size says nothing.
pub fn mp4_track(f: &fs::File, trak: &[u8], film_scale: u64, left: &mut usize) -> Option<Vec<Cue>> {
    let scale = find(trak, &[b"mdia", b"mdhd"])
        .and_then(probe::timing)?
        .0
        .max(1);
    let stbl = find(trak, &[b"mdia", b"minf", b"stbl"])?;
    let table = |name: &[u8; 4], each: usize| {
        find(stbl, &[name])
            .and_then(|b| b.get(8..))
            .map(|b| b.chunks_exact(each).take(LINES).collect::<Vec<_>>())
    };
    let sizes = find(stbl, &[b"stsz"])?;
    let (same, count) = (
        be(sizes.get(4..8)?),
        (be(sizes.get(8..12)?) as usize).min(LINES),
    );
    let size = |k: usize| {
        if same > 0 {
            Some(same)
        } else {
            sizes.get(12 + k * 4..16 + k * 4).map(be)
        }
    };
    let chunks: Vec<u64> = table(b"stco", 4)
        .or_else(|| table(b"co64", 8))?
        .into_iter()
        .map(be)
        .collect();
    let runs: Vec<(u64, u64)> = table(b"stsc", 12)?
        .into_iter()
        .map(|b| (be(&b[..4]), be(&b[4..8])))
        .collect();
    // How much later or earlier the track starts than the film
    let mut shift = 0i128;
    if let Some(e) = find(trak, &[b"edts", b"elst"]) {
        let (wide, mut b) = (e.first() == Some(&1), e.get(8..)?);
        let (w, each) = if wide { (8, 20) } else { (4, 12) };
        while b.len() >= each {
            let start = if wide {
                be(&b[8..16]) as i64
            } else {
                be(&b[4..8]) as u32 as i32 as i64
            };
            if start != -1 {
                shift -= start as i128 * TICKS as i128 / scale as i128;
                break;
            }
            shift += be(&b[..w]) as i128 * TICKS as i128 / film_scale as i128;
            b = &b[each..];
        }
    }
    let mut times = table(b"stts", 8)?
        .into_iter()
        .flat_map(|b| std::iter::repeat_n(be(&b[4..8]), be(&b[..4]) as usize));
    let (mut out, mut k, mut at, mut run) = (vec![], 0, 0u64, 0);
    for (c, start) in chunks.iter().enumerate() {
        while runs.get(run + 1).is_some_and(|r| r.0 <= c as u64 + 1) {
            run += 1
        }
        let mut pos = *start;
        for _ in 0..runs.get(run)?.1 {
            if k >= count {
                return Some(out);
            }
            let (n, long) = (size(k)?, times.next()?);
            if n > 2 && n < 1 << 20 {
                *left = match left.checked_sub(n as usize) {
                    Some(l) => l,
                    None => return Some(out),
                };
                let mut b = vec![0; n as usize];
                f.read_exact_at(&mut b, pos).ok()?;
                let t = b.get(2..2 + be(&b[..2]) as usize).unwrap_or(&[]);
                let text = match t {
                    [0xFE, 0xFF, w @ ..] => String::from_utf16_lossy(
                        &w.as_chunks::<2>()
                            .0
                            .iter()
                            .map(|&c| u16::from_be_bytes(c))
                            .collect::<Vec<_>>(),
                    ),
                    _ => plain(t),
                };
                let tick = |t: u64| (t as i128 * TICKS as i128 / scale as i128 + shift) as i64;
                out.push(Cue {
                    from: tick(at),
                    to: tick(at.saturating_add(long)),
                    text,
                });
            }
            pos = pos.checked_add(n)?;
            at = at.saturating_add(long);
            k += 1;
        }
    }
    Some(out)
}

/// For checking by hand: `--subtitles film n` and `--subtitles-slow film n`
pub fn show(film: PathBuf, n: usize, index: bool) -> Option<String> {
    let p = probe::probe(&film);
    let mut c = if probe::is_mkv(&film) {
        mkv(&film, &p.tracks, index)?
    } else {
        mp4(&film, &p.tracks)?
    }
    .remove(&n)?;
    finish(&mut c);
    Some(subtitles::write(&c, "srt")?.1)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn styled_lines() {
        assert_eq!(
            ass(b"0,0,Default,,0,0,0,,{\\i1}Hello,{\\i0} you\\Nthere"),
            "Hello, you\nthere"
        );
        assert_eq!(
            ass(b"0,0,Default,,0,0,0,,{\\p1}m 0 0 l 1 1{\\p0}{\\pos(1,2)}Sign"),
            "Sign"
        );
        assert_eq!(ass(b"broken"), "");
    }
    #[test]
    fn ends_and_empty_lines() {
        let mut c = vec![
            Cue {
                from: 0,
                to: i64::MAX,
                text: "a\n\n\r\nb".into(),
            },
            Cue {
                from: 2 * TICKS,
                to: i64::MAX,
                text: "c".into(),
            },
            Cue {
                from: 3 * TICKS,
                to: 4 * TICKS,
                text: " ".into(),
            },
        ];
        finish(&mut c);
        assert_eq!(
            c.iter()
                .map(|c| (c.to / TICKS, c.text.as_str()))
                .collect::<Vec<_>>(),
            [(2, "a\nb"), (3, "c")]
        );
    }
    #[test]
    fn lines_without_an_end() {
        let of = |v: &[i64]| {
            let mut c: Vec<_> = v
                .iter()
                .map(|f| Cue {
                    from: *f,
                    to: i64::MAX,
                    text: "a".into(),
                })
                .collect();
            finish(&mut c);
            c.iter().map(|c| c.to).collect::<Vec<_>>()
        };
        assert_eq!(of(&[0, 0, 7, 7]), [7, 7, 7 + 5 * TICKS, 7 + 5 * TICKS]);
        let start = std::time::Instant::now();
        of(&vec![5; 200_000]);
        assert!(start.elapsed().as_secs() < 10);
    }
}
