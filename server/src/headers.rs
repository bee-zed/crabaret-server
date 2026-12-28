//! What a picture or sound stream says about itself at its start: its size, its speed, its
//! channels. For AVI and transport streams, which do not say it anywhere else. A number that is not
//! found stays 0: nothing is guessed.
use crate::probe::Track;

/// Fills in what the start of a stream says. `es`: the stream itself, taken out of the file.
/// False: nothing was found, and more of the stream may help.
pub fn describe(t: &mut Track, es: &[u8]) -> bool {
    match t.codec.as_str() {
        "h264" => h264(t, es),
        "hevc" => hevc(t, es),
        "mpeg1video" | "mpeg2video" => mpeg2(t, es),
        "vc1" => vc1(t, es),
        "ac3" | "eac3" => dolby(t, es),
        "aac" => adts(t, es),
        "mp2" | "mp3" => mpeg_audio(t, es),
        "dts" => dts(t, es),
        "pcm_bluray" => bluray_pcm(t, es),
        // Nothing is known how to read, so reading on is of no use
        _ => return true,
    }
    .is_some()
}

/// Reads numbers that need not fill whole bytes, from the highest bit on
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}
impl Bits<'_> {
    fn get(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u64;
        for _ in 0..n {
            let byte = *self.b.get(self.at / 8)?;
            v = v << 1 | u64::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        u32::try_from(v).ok()
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n)?;
        (self.at <= self.b.len() * 8).then_some(())
    }
    fn flag(&mut self) -> Option<bool> {
        Some(self.get(1)? == 1)
    }
    /// A number that says its own length (Exp-Golomb)
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        Some((1u32 << zeros) - 1 + self.get(zeros)?)
    }
    /// The same with a sign
    fn se(&mut self) -> Option<i32> {
        let n = i64::from(self.ue()?);
        i32::try_from(if n % 2 == 1 { n / 2 + 1 } else { -n / 2 }).ok()
    }
}

/// What follows each start code (0, 0, 1)
fn units(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    b.windows(3)
        .enumerate()
        .filter(|w| w.1 == [0, 0, 1])
        .filter_map(move |w| b.get(w.0 + 3..))
}

/// The start of a unit up to the next start code, without the bytes that are only there so that no
/// start code appears inside it (0, 0, 3 stands for 0, 0)
fn unit(b: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = vec![];
    for (n, &x) in b.iter().take(1024).enumerate() {
        if b.get(n..n + 3) == Some(&[0, 0, 1]) {
            break;
        }
        // Looked for in the bytes as they came: a 3 that follows the added one is a real one
        if x == 3 && n >= 2 && b[n - 2..n] == [0, 0] {
            continue;
        }
        out.push(x);
    }
    out
}

/// A size that a picture can have
fn size(t: &mut Track, width: u32, height: u32) -> Option<()> {
    let fits = 1..=16_384;
    (fits.contains(&width) && fits.contains(&height)).then(|| (t.width, t.height) = (width, height))
}
/// Pictures a second, to three places
fn speed(t: &mut Track, fps: f64) {
    if (1.0..=300.0).contains(&fps) {
        t.fps = usual(fps);
    }
}

/// The speeds that films have. A speed that was worked out from whole ticks of a clock is a little
/// beside the true one: 23.976 comes out as 23.974 or 23.981. 23.976 and 24 stay apart.
pub fn usual(fps: f64) -> f64 {
    let film = [24.0, 30.0, 60.0];
    let known = film
        .into_iter()
        .chain(film.map(|r| r * 1000.0 / 1001.0))
        .chain([25.0, 50.0])
        .find(|r| (fps - r).abs() < r * 0.0004);
    (known.unwrap_or(fps) * 1000.0).round() / 1000.0
}

/// So many parameter sets are tried: a damaged stream could claim one at every few bytes
const TRIES: usize = 16;

/// From the sequence parameter set, unit type 7
pub fn h264(t: &mut Track, es: &[u8]) -> Option<()> {
    units(es)
        .filter(|u| u.first().is_some_and(|x| x & 0x9F == 7))
        .take(TRIES)
        .find_map(|u| sps(t, &unit(u)))
}

/// Profiles whose parameter sets also say how colour is stored
const WITH_COLOUR: [u8; 13] = [44, 83, 86, 100, 110, 118, 122, 128, 134, 135, 138, 139, 244];

fn sps(t: &mut Track, nal: &[u8]) -> Option<()> {
    let profile = *nal.get(1)?;
    let mut b = Bits { b: nal, at: 32 };
    b.ue()?;
    // Without saying so: colour at half the width and height, eight bits
    let (mut chroma, mut depth) = (1, 8);
    if WITH_COLOUR.contains(&profile) {
        chroma = b.ue()?;
        if chroma == 3 {
            b.skip(1)?;
        }
        depth = b.ue()?.checked_add(8)?;
        b.ue()?;
        b.skip(1)?;
        if b.flag()? {
            scaling_lists(&mut b, if chroma == 3 { 12 } else { 8 })?;
        }
    }
    b.ue()?;
    order_of_pictures(&mut b)?;
    b.ue()?;
    b.skip(1)?;
    // In blocks of 16 by 16. A film of fields counts the height of one field.
    let wide = b.ue()?.checked_add(1)?;
    let high = b.ue()?.checked_add(1)?;
    let fields = if b.flag()? { 1 } else { 2 };
    if fields == 2 {
        b.skip(1)?;
    }
    b.skip(1)?;
    let mut cut = [0u32; 4];
    if b.flag()? {
        for c in &mut cut {
            *c = b.ue()?;
        }
    }
    let step_x = if matches!(chroma, 1 | 2) { 2 } else { 1 };
    let step_y = if chroma == 1 { 2 } else { 1 } * fields;
    let width = wide
        .checked_mul(16)?
        .checked_sub(cut[0].checked_add(cut[1])?.checked_mul(step_x)?)?;
    let height = high
        .checked_mul(16 * fields)?
        .checked_sub(cut[2].checked_add(cut[3])?.checked_mul(step_y)?)?;
    size(t, width, height)?;
    // Profile and level as an MP4 or MKV file states them: the same three bytes
    crate::probe::avc(nal, t);
    t.bit_depth = depth.min(16);
    if let Some(fps) = timing(&mut b) {
        speed(t, fps);
    }
    Some(())
}

/// Lists that change how the picture is packed, of no interest but in the way
fn scaling_lists(b: &mut Bits, lists: u32) -> Option<()> {
    for n in 0..lists {
        if !b.flag()? {
            continue;
        }
        let (mut last, mut next) = (8i32, 8i32);
        for _ in 0..if n < 6 { 16 } else { 64 } {
            if next != 0 {
                next = last.wrapping_add(b.se()?).rem_euclid(256);
            }
            if next != 0 {
                last = next;
            }
        }
    }
    Some(())
}

/// How pictures are numbered, also only in the way
fn order_of_pictures(b: &mut Bits) -> Option<()> {
    match b.ue()? {
        0 => {
            b.ue()?;
        }
        1 => {
            b.skip(1)?;
            b.se()?;
            b.se()?;
            for _ in 0..b.ue()?.min(256) {
                b.se()?;
            }
        }
        _ => {}
    }
    Some(())
}

/// Pictures a second, if the extra part at the end says it
fn timing(b: &mut Bits) -> Option<f64> {
    if !b.flag()? {
        return None;
    }
    // Shape of the dots
    if b.flag()? && b.get(8)? == 255 {
        b.skip(32)?;
    }
    if b.flag()? {
        b.skip(1)?;
    }
    // Colours
    if b.flag()? {
        b.skip(4)?;
        if b.flag()? {
            b.skip(24)?;
        }
    }
    if b.flag()? {
        b.ue()?;
        b.ue()?;
    }
    if !b.flag()? {
        return None;
    }
    let (units, scale) = (b.get(32)?, b.get(32)?);
    // The clock counts fields, two to a picture
    (units > 0).then(|| f64::from(scale) / f64::from(units) / 2.0)
}

/// From the sequence parameter set, unit type 33
fn hevc(t: &mut Track, es: &[u8]) -> Option<()> {
    units(es)
        .filter(|u| u.first().is_some_and(|x| x >> 1 == 33))
        .take(TRIES)
        .find_map(|u| hevc_sps(t, &unit(u)))
}
fn hevc_sps(t: &mut Track, nal: &[u8]) -> Option<()> {
    let mut b = Bits { b: nal, at: 16 };
    b.skip(4)?;
    let layers = b.get(3)? as usize;
    b.skip(1 + 3)?;
    let profile = b.get(5)?;
    b.skip(32 + 48)?;
    let level = b.get(8)?;
    // The same again for parts of the stream, each only if announced
    let mut extra = 0;
    for _ in 0..layers {
        extra += if b.flag()? { 88 } else { 0 };
        extra += if b.flag()? { 8 } else { 0 };
    }
    if layers > 0 {
        b.skip(2 * (8 - layers))?;
    }
    b.skip(extra)?;
    b.ue()?;
    let chroma = b.ue()?;
    if chroma == 3 {
        b.skip(1)?;
    }
    let (mut width, mut height) = (b.ue()?, b.ue()?);
    if b.flag()? {
        let step_x = if matches!(chroma, 1 | 2) { 2 } else { 1 };
        let step_y = if chroma == 1 { 2 } else { 1 };
        let (left, right) = (b.ue()?, b.ue()?);
        let (top, bottom) = (b.ue()?, b.ue()?);
        width = width.checked_sub(left.checked_add(right)?.checked_mul(step_x)?)?;
        height = height.checked_sub(top.checked_add(bottom)?.checked_mul(step_y)?)?;
    }
    size(t, width, height)?;
    t.bit_depth = b.ue()?.min(8) + 8;
    t.level = level;
    t.profile = match profile {
        1 => Some("Main".into()),
        2 => Some("Main 10".into()),
        _ => None,
    };
    Some(())
}

/// From the sequence header, start code B3, and what MPEG-2 adds to it, B5
fn mpeg2(t: &mut Track, es: &[u8]) -> Option<()> {
    let head = units(es).find(|u| u.first() == Some(&0xB3))?;
    let mut b = Bits {
        b: head.get(1..)?,
        at: 0,
    };
    let (width, height) = (b.get(12)?, b.get(12)?);
    b.skip(4)?;
    let rates = [23.976, 24.0, 25.0, 29.97, 30.0, 50.0, 59.94, 60.0];
    let fps = (b.get(4)? as usize)
        .checked_sub(1)
        .and_then(|n| rates.get(n));
    size(t, width, height)?;
    if let Some(&fps) = fps {
        speed(t, fps);
    }
    let added =
        units(head).find(|u| u.first() == Some(&0xB5) && u.get(1).is_some_and(|x| x >> 4 == 1));
    if let Some(x) = added.and_then(|u| u.get(1..3)) {
        let (profile, level) = ((x[0] & 7), x[1] >> 4);
        t.profile = match profile {
            1 => Some("High".into()),
            4 => Some("Main".into()),
            5 => Some("Simple".into()),
            _ => None,
        };
        t.level = level.into();
    }
    Some(())
}

/// From the sequence header of the Advanced profile, the one that discs use, start code 0F
fn vc1(t: &mut Track, es: &[u8]) -> Option<()> {
    let head = unit(units(es).find(|u| u.first() == Some(&0x0F))?);
    let mut b = Bits { b: &head, at: 8 };
    if b.get(2)? != 3 {
        return None;
    }
    let level = b.get(3)?;
    b.skip(2 + 3 + 5 + 1)?;
    let (width, height) = (b.get(12)?, b.get(12)?);
    size(t, width * 2 + 2, height * 2 + 2)?;
    t.profile = Some("Advanced".into());
    t.level = level;
    if let Some(fps) = vc1_speed(&mut b) {
        speed(t, fps);
    }
    Some(())
}
fn vc1_speed(b: &mut Bits) -> Option<f64> {
    b.skip(6)?;
    // How it is to be shown
    if !b.flag()? {
        return None;
    }
    b.skip(14 + 14)?;
    if b.flag()? && b.get(4)? == 15 {
        b.skip(16)?;
    }
    if !b.flag()? {
        return None;
    }
    if b.flag()? {
        return Some(f64::from(b.get(16)? + 1) / 32.0);
    }
    let rates = [24.0, 25.0, 30.0, 50.0, 60.0, 48.0, 72.0];
    let rate = rates.get((b.get(8)? as usize).checked_sub(1)?)?;
    match b.get(4)? {
        1 => Some(*rate),
        2 => Some(rate * 1000.0 / 1001.0),
        _ => None,
    }
}

/// Where a frame begins that looks like the one wanted
fn frame<'a>(es: &'a [u8], starts: impl Fn(&[u8]) -> bool + 'a) -> Option<&'a [u8]> {
    (0..es.len()).map(|n| &es[n..]).find(|f| starts(f))
}
/// Where a sound frame begins that another like it follows. Looking for one alone is not enough:
/// the few bytes that begin a frame also turn up by chance. `key`: what two frames of one stream
/// have in common, or None where no frame begins. `reach`: how far apart they may be.
fn repeated(es: &[u8], reach: usize, key: impl Fn(&[u8]) -> Option<[u8; 3]>) -> Option<&[u8]> {
    // The latest places, few of them: chance matches must not add up
    let mut seen: Vec<([u8; 3], usize)> = vec![];
    for n in 0..es.len() {
        let Some(k) = key(&es[n..]) else { continue };
        match seen.iter_mut().find(|s| s.0 == k) {
            // Frames are longer than this
            Some(s) if n - s.1 < 8 => {}
            Some(s) if n - s.1 <= reach => return es.get(s.1..),
            Some(s) => s.1 = n,
            None => {
                if seen.len() == 64 {
                    seen.remove(0);
                }
                seen.push((k, n));
            }
        }
    }
    None
}
/// For AAC and MPEG audio, whose frames follow each other closely
const NEAR: usize = 8 << 10;

/// Channels and samples a second
fn sound(t: &mut Track, channels: u32, rate: u32) {
    (t.channels, t.rate) = (channels, rate);
}

const DOLBY_RATES: [u32; 3] = [48_000, 44_100, 32_000];
const DOLBY_CHANNELS: [u32; 8] = [2, 1, 2, 3, 3, 4, 4, 5];

/// What two frames of one AC-3 or E-AC-3 stream share. The sixth byte tells the two kinds apart.
fn dolby_key(f: &[u8]) -> Option<[u8; 3]> {
    let f = f.get(..8).filter(|f| f[..2] == [0x0B, 0x77])?;
    match f[5] >> 3 {
        // A rate and a frame size that exist
        0..=10 => (f[4] >> 6 != 3 && f[4] & 63 < 38).then_some([0, f[4], f[5]]),
        // Not a frame that only adds to the one before
        11..=16 => (f[2] >> 6 != 1 && f[2] >> 6 != 3).then_some([1, f[4], f[5] >> 3]),
        _ => None,
    }
}

/// AC-3 and E-AC-3 begin alike, and are told apart by a number in the sixth byte
fn dolby(t: &mut Track, es: &[u8]) -> Option<()> {
    // Any distance: a Blu-ray has all of TrueHD between one AC-3 frame and the next
    let head = repeated(es, usize::MAX, dolby_key)?;
    if head[5] >> 3 > 10 {
        return eac3(t, head);
    }
    let rate = DOLBY_RATES[usize::from(head[4] >> 6)];
    // A Blu-ray's E-AC-3 begins with plain AC-3, and what comes after may add channels
    if t.codec == "eac3" {
        t.rate = rate;
        return Some(());
    }
    let mut b = Bits { b: head, at: 48 };
    let mode = b.get(3)?;
    // Levels for mixing down, present only with some layouts
    if mode & 1 == 1 && mode != 1 {
        b.skip(2)?;
    }
    if mode & 4 != 0 {
        b.skip(2)?;
    }
    if mode == 2 {
        b.skip(2)?;
    }
    let low = b.get(1)?;
    sound(t, DOLBY_CHANNELS[mode as usize] + low, rate);
    Some(())
}
fn eac3(t: &mut Track, head: &[u8]) -> Option<()> {
    let mut b = Bits { b: head, at: 16 };
    b.skip(2 + 3)?;
    let length = (b.get(11)? as usize + 1) * 2;
    let first = b.get(2)?;
    let rate = match first {
        3 => DOLBY_RATES.get(b.get(2)? as usize)? / 2,
        n => {
            b.skip(2)?;
            DOLBY_RATES[n as usize]
        }
    };
    let mode = b.get(3)?;
    let low = b.get(1)?;
    // A second frame that depends on this one adds channels, and how many is not read here
    let more = head
        .get(length..length + 3)
        .is_some_and(|n| n[..2] == [0x0B, 0x77] && n[2] >> 6 == 1);
    let channels = if more {
        0
    } else {
        DOLBY_CHANNELS[mode as usize] + low
    };
    sound(t, channels, rate);
    Some(())
}

/// AAC as it is broadcast, each frame with its own header (ADTS)
fn adts(t: &mut Track, es: &[u8]) -> Option<()> {
    let rates = [
        96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
        8000, 7350,
    ];
    let head = repeated(es, NEAR, |f| {
        let found =
            f.len() >= 4 && f[0] == 0xFF && f[1] & 0xF6 == 0xF0 && usize::from(f[2] >> 2 & 15) < 13;
        found.then(|| [f[1], f[2], f[3] >> 6])
    })?;
    let rate = rates[usize::from(head[2] >> 2 & 15)];
    // 0: said elsewhere; 7 means eight
    let channels = match (head[2] & 1) << 2 | head[3] >> 6 {
        7 => 8,
        n => u32::from(n),
    };
    sound(t, channels, rate);
    Some(())
}

/// MP1, MP2 and MP3, which only the header of a frame tells apart
fn mpeg_audio(t: &mut Track, es: &[u8]) -> Option<()> {
    let rates = [44_100, 48_000, 32_000];
    let head = repeated(es, NEAR, |f| {
        let found = f.len() >= 4
            && f[0] == 0xFF
            && f[1] & 0xE0 == 0xE0
            // A version, a layer, a speed and a rate that exist
            && f[1] >> 3 & 3 != 1
            && f[1] >> 1 & 3 != 0
            && !matches!(f[2] >> 4, 0 | 15)
            && f[2] >> 2 & 3 != 3;
        // The speed may change from frame to frame, and so may the kind of stereo
        found.then(|| [f[1], f[2] & 0x0C, u8::from(f[3] >> 6 == 3)])
    })?;
    let slower = match head[1] >> 3 & 3 {
        3 => 1,
        2 => 2,
        _ => 4,
    };
    let rate = rates[usize::from(head[2] >> 2 & 3)] / slower;
    t.codec = match head[1] >> 1 & 3 {
        1 => "mp3",
        2 => "mp2",
        _ => "mp1",
    }
    .into();
    sound(t, if head[3] >> 6 == 3 { 1 } else { 2 }, rate);
    Some(())
}

/// The core of DTS. DTS-HD adds to it, and what it adds is not read, so then nothing is said.
fn dts(t: &mut Track, es: &[u8]) -> Option<()> {
    if es.windows(4).any(|w| w == [0x64, 0x58, 0x20, 0x25]) {
        return Some(());
    }
    let head = frame(es, |f| f.len() >= 14 && f[..4] == [0x7F, 0xFE, 0x80, 0x01])?;
    let mut b = Bits { b: head, at: 32 };
    b.skip(1 + 5 + 1 + 7 + 14)?;
    let layout = b.get(6)? as usize;
    let rate = [
        0, 8000, 16_000, 32_000, 0, 0, 11_025, 22_050, 44_100, 0, 0, 12_000, 24_000, 48_000,
    ];
    let rate = *rate.get(b.get(4)? as usize)?;
    b.skip(5 + 1 + 1 + 1 + 1 + 1 + 3 + 1 + 1)?;
    // The channel for the deep sounds
    let low = u32::from(matches!(b.get(2)?, 1 | 2));
    let main = [1, 2, 2, 2, 2, 3, 3, 4, 4, 5, 6, 6, 6, 7, 8, 8];
    sound(t, *main.get(layout)? + low, rate);
    Some(())
}

/// The four bytes in front of the sound on a Blu-ray
fn bluray_pcm(t: &mut Track, es: &[u8]) -> Option<()> {
    let head = es.get(..4)?;
    let channels = [0, 1, 0, 2, 3, 3, 4, 4, 5, 6, 7, 8];
    let channels = *channels.get(usize::from(head[2] >> 4))?;
    let rate = match head[2] & 15 {
        1 => 48_000,
        4 => 96_000,
        5 => 192_000,
        _ => return None,
    };
    sound(t, channels, rate);
    (channels > 0).then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Bytes from numbers and how many bits each takes
    fn bits(parts: &[(u32, u32)]) -> Vec<u8> {
        let mut o = vec![];
        let mut n = 0;
        for &(value, width) in parts {
            for k in (0..width).rev() {
                if n % 8 == 0 {
                    o.push(0);
                }
                *o.last_mut().unwrap() |= ((value >> k & 1) as u8) << (7 - n % 8);
                n += 1;
            }
        }
        o
    }
    /// A number as `Bits::ue` reads it
    fn ue(n: u32) -> (u32, u32) {
        (n + 1, 2 * (n + 1).ilog2() + 1)
    }
    fn of(codec: &str, es: &[u8]) -> Track {
        let mut t = Track {
            codec: codec.into(),
            ..Default::default()
        };
        describe(&mut t, es);
        t
    }
    /// 1920 by 1080, High profile, level 4.0, 25 pictures a second
    fn full_hd() -> Vec<u8> {
        let mut parts = vec![(0x67, 8), (100, 8), (0, 8), (40, 8), ue(0), ue(1)];
        parts.extend([ue(0), ue(0), (0, 1), (0, 1), ue(0), ue(0), ue(4), ue(4)]);
        // 120 by 68 blocks, with 8 lines cut off below
        parts.extend([(0, 1), ue(119), ue(67), (1, 1), (1, 1), (1, 1)]);
        parts.extend([ue(0), ue(0), ue(0), ue(4)]);
        parts.extend([(1, 1), (0, 1), (0, 1), (0, 1), (0, 1), (1, 1)]);
        parts.extend([(1, 32), (50, 32), (1, 1)]);
        let mut o = vec![0, 0, 1];
        // With the bytes that keep start codes out
        let mut zeros = 0;
        for x in bits(&parts) {
            if zeros >= 2 && x <= 3 {
                o.push(3);
                zeros = 0;
            }
            zeros = if x == 0 { zeros + 1 } else { 0 };
            o.push(x);
        }
        o
    }
    #[test]
    fn only_the_added_bytes_are_taken_out() {
        assert_eq!(
            unit(&[1, 0, 0, 3, 3, 0, 0, 3, 0, 0, 1, 9]),
            [1, 0, 0, 3, 0, 0]
        );
    }
    #[test]
    fn pictures() {
        let t = of("h264", &full_hd());
        assert_eq!((t.width, t.height, t.fps), (1920, 1080, 25.0));
        assert_eq!(
            (t.profile.as_deref(), t.level, t.bit_depth),
            (Some("High"), 40, 8)
        );
        let mpeg = [
            0, 0, 1, 0xB3, 0x5A, 0x04, 0x38, 0x33, 0, 0, 1, 0xB5, 0x14, 0x6A,
        ];
        let t = of("mpeg2video", &mpeg);
        assert_eq!((t.width, t.height, t.fps), (1440, 1080, 25.0));
        assert_eq!((t.profile.as_deref(), t.level), (Some("Main"), 6));
        // Advanced, level 1, 720 by 480, 25 a second
        let vc1 = bits(&[
            (0x0000010F, 32),
            (3, 2),
            (1, 3),
            (0, 11),
            (359, 12),
            (239, 12),
            (0, 6),
            (1, 1),
            (719, 14),
            (479, 14),
            (0, 1),
            (1, 1),
            (0, 1),
            (2, 8),
            (1, 4),
            (0, 8),
        ]);
        let t = of("vc1", &vc1);
        assert_eq!((t.width, t.height, t.fps, t.level), (720, 480, 25.0, 1));
        let mut h = vec![
            (0, 16),
            (0, 4),
            (0, 3),
            (1, 1),
            (0, 3),
            (2, 5),
            (0, 32),
            (0, 32),
            (0, 16),
        ];
        h.extend([(150, 8), ue(0), ue(1), ue(3840), ue(2160), (0, 1), ue(2)]);
        let t = of(
            "hevc",
            &[vec![0, 0, 1, 0x42, 1], bits(&h)[2..].to_vec()].concat(),
        );
        assert_eq!((t.width, t.height, t.bit_depth), (3840, 2160, 10));
        assert_eq!((t.profile.as_deref(), t.level), (Some("Main 10"), 150));
    }
    #[test]
    fn sounds() {
        // Two frames of the kind given, as in a stream
        let heard = |codec: &str, frame: &[u8]| {
            let mut frame = frame.to_vec();
            frame.resize(frame.len().max(16), 0);
            let t = of(codec, &[frame.clone(), frame].concat());
            (t.codec, t.channels, t.rate)
        };
        let ac3 = [0x0B, 0x77, 0, 0, 0x1E, 0x40, 0xE1, 0];
        assert_eq!(heard("ac3", &ac3), ("ac3".into(), 6, 48_000));
        // 5.1 at 48 kHz, one frame of 768 bytes
        let eac3 = [0x0B, 0x77, 0x01, 0x7F, 0x3F, 0x86, 0, 0];
        assert_eq!(heard("eac3", &eac3), ("eac3".into(), 6, 48_000));
        assert_eq!(
            heard("aac", &[0, 0xFF, 0xF1, 0x4C, 0x80]),
            ("aac".into(), 2, 48_000)
        );
        assert_eq!(
            heard("mp2", &[0xFF, 0xFB, 0x90, 0xC0]),
            ("mp3".into(), 1, 44_100)
        );
        let dts = bits(&[
            (0x7FFE8001, 32),
            (1, 1),
            (31, 5),
            (0, 1),
            (15, 7),
            (2012, 14),
            (9, 6),
            (13, 4),
            (0, 15),
            (1, 2),
            (0, 32),
        ]);
        assert_eq!(heard("dts", &dts), ("dts".into(), 6, 48_000));
        assert_eq!(
            heard("pcm_bluray", &[0, 0, 0x91, 0x40]),
            ("pcm_bluray".into(), 6, 48_000)
        );
        assert_eq!(heard("truehd", &[1, 2, 3]), ("truehd".into(), 0, 0));
    }
    #[test]
    fn a_chance_match_is_not_a_frame() {
        // Something that looks like the beginning of a frame, and then the real frames
        for (codec, chance, frame, want) in [
            (
                "ac3",
                &[0x0B, 0x77, 0, 0, 0x5E, 0x40, 0x21, 0][..],
                &[0x0B, 0x77, 0, 0, 0x1E, 0x40, 0xE1, 0][..],
                (6, 48_000),
            ),
            (
                "aac",
                &[0xFF, 0xF1, 0x50, 0x40],
                &[0xFF, 0xF1, 0x4C, 0x80],
                (2, 48_000),
            ),
            (
                "mp2",
                &[0xFF, 0xFB, 0x92, 0xC0],
                &[0xFF, 0xFD, 0x94, 0x00],
                (2, 48_000),
            ),
        ] {
            let real = [frame, &[0; 40]].concat();
            let es = [chance, &[0; 40], &real, &real].concat();
            let t = of(codec, &es);
            assert_eq!((t.channels, t.rate), want, "{codec}");
            // One alone says nothing
            let t = of(codec, &[chance, &[0; 40]].concat());
            assert_eq!((t.channels, t.rate), (0, 0), "{codec}");
        }
    }
    #[test]
    fn speeds_of_films() {
        assert_eq!(
            [23.974, 23.981, 24.0, 29.96, 59.92, 59.96, 25.0, 15.0].map(usual),
            [23.976, 23.976, 24.0, 29.97, 59.94, 59.94, 25.0, 15.0]
        );
    }
    #[test]
    fn damaged_streams_do_not_panic() {
        let examples = [
            full_hd(),
            vec![
                0, 0, 1, 0xB3, 0x5A, 0x04, 0x38, 0x33, 0, 0, 1, 0xB5, 0x14, 0x6A,
            ],
            vec![0x0B, 0x77, 0x01, 0x7F, 0x3F, 0x86, 0, 0],
        ];
        let codecs = [
            "h264",
            "hevc",
            "mpeg2video",
            "vc1",
            "ac3",
            "eac3",
            "aac",
            "mp2",
            "dts",
            "pcm_bluray",
        ];
        let mut seed = 7u32;
        let noise: Vec<u8> = (0..600)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 24) as u8
            })
            .collect();
        // Noise behind each kind of beginning
        let begins: [&[u8]; 6] = [
            &[0, 0, 1, 0x67, 100],
            &[0, 0, 1, 0x42],
            &[0, 0, 1, 0x0F, 0xC0],
            &[0x0B, 0x77],
            &[0x7F, 0xFE, 0x80, 0x01],
            &[0xFF, 0xF1],
        ];
        for codec in codecs {
            for whole in &examples {
                for n in 0..whole.len() {
                    of(codec, &whole[..n]);
                    for x in [0, 1, 3, 0xFF] {
                        let mut b = whole.clone();
                        b[n] = x;
                        of(codec, &b);
                    }
                }
            }
            for start in begins {
                for n in 0..noise.len() {
                    of(codec, &[start, &noise[n..]].concat());
                }
            }
        }
    }
}
