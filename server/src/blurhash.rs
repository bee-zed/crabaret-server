//! BlurHash: a picture's rough colours in some twenty to thirty characters, which apps paint while
//! the picture itself loads. The method is described at <https://github.com/woltapp/blurhash>.
use std::f64::consts::PI;

const DIGITS: &[u8; 83] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";

/// How many waves across and down, chosen from the picture's shape as Jellyfin does it
/// (`ImageProcessor.GetImageBlurHash`): about 16 tiles, each close to a square
pub fn components(width: u32, height: u32) -> (usize, usize) {
    // In the same order and as `f32`, as there: 16:9 lands next to a whole number
    let x = (16.0f32 * width as f32 / height as f32).sqrt();
    let y = x * height as f32 / width as f32;
    ((x as usize + 1).min(9), (y as usize + 1).min(9))
}

fn linear(c: u8) -> f64 {
    let v = f64::from(c) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb(v: f64) -> u32 {
    let v = v.clamp(0.0, 1.0);
    let v = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (v * 255.0 + 0.5) as u32
}

fn base83(out: &mut String, value: u32, length: u32) {
    for place in (0..length).rev() {
        out.push(DIGITS[(value / 83u32.pow(place) % 83) as usize] as char);
    }
}

/// `rgb` holds `width` times `height` dots of three bytes. `across` and `down` are 1 to 9.
pub fn encode(rgb: &[u8], width: usize, height: usize, across: usize, down: usize) -> String {
    let light: Vec<[f64; 3]> = rgb
        .chunks_exact(3)
        .map(|p| [linear(p[0]), linear(p[1]), linear(p[2])])
        .collect();
    let mut waves = Vec::with_capacity(across * down);
    for j in 0..down {
        for i in 0..across {
            let weight = if i == 0 && j == 0 { 1.0 } else { 2.0 };
            let mut sum = [0.0; 3];
            for (y, row) in light.chunks_exact(width).take(height).enumerate() {
                let v = (PI * (j * y) as f64 / height as f64).cos();
                for (x, p) in row.iter().enumerate() {
                    let basis = weight * v * (PI * (i * x) as f64 / width as f64).cos();
                    for (s, c) in sum.iter_mut().zip(p) {
                        *s += basis * c;
                    }
                }
            }
            waves.push(sum.map(|s| s / (width * height) as f64));
        }
    }
    let mut out = String::with_capacity(4 + 2 * across * down);
    base83(&mut out, ((across - 1) + (down - 1) * 9) as u32, 1);
    let largest = waves[1..]
        .iter()
        .flatten()
        .fold(0.0f64, |m, v| m.max(v.abs()));
    // How large the largest wave is, in 83 steps, so that the others can be told more exactly
    let step = (largest * 166.0 - 0.5).floor().clamp(0.0, 82.0);
    let scale = if waves.len() > 1 {
        (step + 1.0) / 166.0
    } else {
        1.0
    };
    base83(&mut out, if waves.len() > 1 { step as u32 } else { 0 }, 1);
    // The average colour
    let [r, g, b] = waves[0].map(srgb);
    base83(&mut out, (r << 16) + (g << 8) + b, 4);
    for wave in &waves[1..] {
        let [r, g, b] = wave.map(|v| {
            let v = v / scale;
            (v.abs().sqrt().copysign(v) * 9.0 + 9.5)
                .floor()
                .clamp(0.0, 18.0) as u32
        });
        base83(&mut out, r * 19 * 19 + g * 19 + b, 2);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(w: usize, h: usize, f: impl Fn(usize, usize) -> [usize; 3]) -> Vec<u8> {
        (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .flat_map(|(x, y)| f(x, y).map(|c| c as u8))
            .collect()
    }

    /// The expected strings are what `encode` of the npm package "blurhash" 2 (which the web app
    /// decodes with) says for the same dots, with one change to it: the largest wave is taken by
    /// its size whatever its sign, as the C and Swift encoders of the same authors do. As published
    /// the npm one takes the largest positive value.
    #[test]
    fn says_what_the_reference_encoder_says() {
        let of = |w, h, across, down, f: &dyn Fn(usize, usize) -> [usize; 3]| {
            encode(&made(w, h, f), w, h, across, down)
        };
        assert_eq!(
            of(32, 32, 4, 5, &|_, _| [200, 100, 50]),
            "d5M|T9}XfQ}X}XoKfQoKfQfQfQfQ}XoKfQoKfQfQfQfQ"
        );
        assert_eq!(
            of(32, 18, 6, 4, &|x, _| if x < 16 {
                [255, 0, 0]
            } else {
                [0, 0, 255]
            }),
            "W~LjfL|TsRJrfQ$1sXn~jsa}fQjsfQfQfQfQfQfQsXn~jsa}fQjs"
        );
        assert_eq!(
            of(21, 32, 4, 5, &|x, y| [x * 12, y * 8, 128]),
            "dxGlY32?wxbul}WDjte;gJfjfQfjnmWpjtfQf7fQfQfQ"
        );
        assert_eq!(of(8, 8, 1, 1, &|_, _| [10, 250, 90]), "001La6");
        assert_eq!(
            of(32, 32, 9, 9, &|x, y| [
                (x * 37 + y * 11) % 256,
                (x * y) % 256,
                (x + y * 53) % 256
            ]),
            "|DHK-NuwQZvWQ?w6RRtQKfuxVZotXhk+Xjo_V{rIL~XKPRTENdR8IXOXGSmqo}O=m:IbsoK]t35UiIk-\
             ngm:k+l4m@q|tPw4XheFW@X|VIRUX}S4iuTGm@l1m?VwpoigoJxseoSzboZpY1Z,bbW.T8Z.cCZ;b@jY\
             fioJV]"
        );
    }

    #[test]
    fn picks_as_many_waves_as_jellyfin() {
        assert_eq!(components(2000, 3000), (4, 5));
        assert_eq!(components(1920, 1080), (6, 4));
        assert_eq!(components(500, 500), (5, 5));
        assert_eq!(components(800, 100), (9, 2));
        assert_eq!(components(100, 2000), (1, 9));
    }
}
