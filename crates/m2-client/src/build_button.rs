//! The picture of Build mode's button on the taskbar (`docs/specs/ui.md`,
//! "Build mode"): a hammer in relief in a bevelled frame. openm2's own,
//! drawn by this code from its shape, its light and its tones; nothing of
//! a client's art is read for it. No GPU.

use anyhow::{Context, Result};
use glam::{Vec2, Vec3};
use m2_formats::RgbaImage;

/// The button's looks, one under the other in the picture, by how bright
/// each is: as it is, under the pointer, pressed.
const LOOKS: [f32; 3] = [1.0, 1.22, 0.55];
/// How many looks there are.
pub(crate) const COUNT: usize = LOOKS.len();
/// Samples along a pixel's side, for smooth edges.
const SAMPLES: u32 = 4;
/// Everything is drawn on this many units, wide and tall.
const UNITS: f32 = 32.0;
/// Towards the light, from the top left.
const LIGHT: Vec3 = Vec3::new(-0.50, -0.62, 0.60);

/// What is seen at a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    Ground,
    Wood,
    Iron,
}

/// The button's picture: its looks one under the other, each `side` pixels
/// wide and tall. Drawn for the screen's own pixels, so that it is sharp
/// at any scale.
pub(crate) fn picture(side: u32) -> Result<RgbaImage> {
    let unit = UNITS / side.max(1) as f32;
    // Each pixel's colour as it is, and how much of it the button covers.
    let mut drawn = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let (mut colour, mut covered) = (Vec3::ZERO, 0.0);
            for n in 0..SAMPLES * SAMPLES {
                let sample = Vec2::new((n % SAMPLES) as f32, (n / SAMPLES) as f32);
                let within = (sample + 0.5) / SAMPLES as f32;
                let at = (Vec2::new(x as f32, y as f32) + within) * unit;
                if let Some(seen) = shade(at) {
                    colour += seen;
                    covered += 1.0;
                }
            }
            drawn.push((colour / f32::max(covered, 1.0), covered));
        }
    }
    let mut pixels = Vec::new();
    for bright in LOOKS {
        for (colour, covered) in &drawn {
            let shown = (*colour * bright).clamp(Vec3::ZERO, Vec3::ONE) * 255.0;
            pixels.extend(shown.to_array().map(|channel| channel.round() as u8));
            let alpha = covered / (SAMPLES * SAMPLES) as f32;
            pixels.push((alpha * 255.0).round() as u8);
        }
    }
    RgbaImage::from_pixels(side, side * COUNT as u32, pixels)
        .context("the button's picture has no size")
}

/// The colour at a point of the button; `None` outside its frame.
fn shade(at: Vec2) -> Option<Vec3> {
    let away = (at - UNITS / 2.0).abs();
    // How far out the point is, in the frame's shape: a square with its
    // corners cut, 16 at its edge.
    let out = away
        .max_element()
        .max(16.0 + (away.x + away.y - 25.0) * std::f32::consts::FRAC_1_SQRT_2);
    let rough = noise(at / 1.4, 7);
    // The frame: a rim, a bevel the light catches, most at the bottom, and
    // a dark line inside.
    let worn = 1.0 + 0.2 * rough;
    let below = at.y - UNITS / 2.0;
    match out {
        16.0.. => return None,
        15.0.. => return Some(tone(0.40 * worn)),
        14.0.. if below > away.x => return Some(tone(worn)),
        14.0.. if -below > away.x => return Some(tone(0.66 * worn)),
        14.0.. => return Some(tone(0.58 * worn)),
        13.0.. => return Some(tone(0.05)),
        _ => {}
    }
    let blotched = noise(at / 4.5, 11);
    let (_, seen) = relief(at);
    let value = match seen {
        Seen::Ground => {
            // The hammer's shadow, fainter further from it.
            let shadow = [1.0, 1.8, 2.6]
                .into_iter()
                .find(|by| relief(at - *by).1 != Seen::Ground)
                .map_or(0.0, |by| 1.0 - 0.18 * by);
            (0.23 + 0.15 * rough + 0.17 * blotched) * (1.0 - 0.8 * shadow)
        }
        Seen::Wood => {
            let (along, across) = placed(at);
            let grain = noise(Vec2::new(along * 0.35, across * 2.2), 3);
            0.80 * lit(at) + 0.24 * grain + 0.12 * rough
        }
        Seen::Iron => {
            let lit = lit(at);
            let shine = smooth(0.9, 1.0, lit);
            0.02 + 0.98 * lit + 0.20 * rough + 0.12 * blotched + 0.25 * shine
        }
    };
    // Darker towards the frame.
    Some(tone(value * (1.0 - 0.7 * smooth(11.4, 13.3, out))))
}

/// Black through brown to a warm white.
fn tone(value: f32) -> Vec3 {
    let value = value.clamp(0.0, 1.0);
    Vec3::new(value, value.powf(1.2), value.powf(1.42))
}

/// How far along the hammer's handle a point is, up and right, and how far
/// across it.
fn placed(at: Vec2) -> (f32, f32) {
    let from = (at - Vec2::new(15.2, 16.8)) * std::f32::consts::FRAC_1_SQRT_2;
    (from.x - from.y, from.x + from.y)
}

/// How high the hammer stands over the ground at a point, and what is seen
/// there.
fn relief(at: Vec2) -> (f32, Seen) {
    let (along, across) = placed(at);
    // The handle: round, a little thicker and thinner along its length.
    let thick = 2.2 + 0.3 * (along * 0.33).cos();
    let handle = if (-13.4..6.0).contains(&along) && across.abs() < thick {
        1.0 + (thick * thick - across * across).sqrt()
    } else {
        0.0
    };
    // The head: its face, the neck behind it, its body, and the end that
    // narrows; its edges bevelled.
    let half = match across {
        5.6.. => 5.0,
        4.2.. => 3.6,
        -3.2.. => 4.4,
        _ => 4.4 + (across + 3.2) * 0.56,
    };
    let edge = (half - (along - 5.6).abs()).min(9.6 - across.abs());
    if edge >= 0.0 {
        let head = 3.8 + edge.min(1.8) * 1.5;
        if head > handle {
            return (head, Seen::Iron);
        }
    }
    let seen = if handle > 0.0 {
        Seen::Wood
    } else {
        Seen::Ground
    };
    (handle, seen)
}

/// How much light a point of the hammer takes, 0 to 1, by the way its
/// surface faces.
fn lit(at: Vec2) -> f32 {
    const STEP: f32 = 0.3;
    let slope = |by: Vec2| {
        let rise = relief(at + by).0 - relief(at - by).0;
        (rise / (2.0 * STEP)).clamp(-2.0, 2.0)
    };
    let facing = Vec3::new(-slope(Vec2::X * STEP), -slope(Vec2::Y * STEP), 1.0);
    facing.normalize().dot(LIGHT).clamp(0.0, 1.0)
}

/// 0 up to `from`, 1 from `to`, smooth between.
fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smooth noise from −0.5 to 0.5, the same at every call.
fn noise(at: Vec2, seed: i32) -> f32 {
    let corner = |x: i32, y: i32| {
        let mixed = x
            .wrapping_mul(374_761_393)
            .wrapping_add(y.wrapping_mul(668_265_263))
            .wrapping_add(seed.wrapping_mul(69_069)) as u32;
        let mixed = (mixed ^ (mixed >> 13)).wrapping_mul(1_274_126_177);
        ((mixed ^ (mixed >> 16)) & 0xFFFF) as f32 / 65_535.0
    };
    let cell = at.floor();
    let (x, y) = (cell.x as i32, cell.y as i32);
    let t = at - cell;
    let t = t * t * (3.0 - 2.0 * t);
    let row = |y: i32| corner(x, y) + (corner(x + 1, y) - corner(x, y)) * t.x;
    row(y) + (row(y + 1) - row(y)) * t.y - 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_looks_are_one_picture_at_any_scale() {
        for side in [32, 40, 80] {
            let image = picture(side).unwrap();
            assert_eq!((image.width(), image.height()), (side, side * 3));
            // A pixel by its place on the 32 units, in one of the looks.
            let at = |look: u32, x: u32, y: u32| {
                let row = look * side + y * side / 32;
                let start = ((row * side + x * side / 32) * 4) as usize;
                let pixel = &image.pixels()[start..start + 4];
                let bright: u32 = pixel[..3].iter().map(|channel| u32::from(*channel)).sum();
                (bright, pixel[3])
            };
            for (x, y) in [(0, 0), (31, 0), (0, 31), (31, 31)] {
                assert_eq!(at(0, x, y).1, 0, "the corners are cut");
            }
            let (head, ground) = (at(0, 19, 12), at(0, 8, 11));
            assert_eq!((head.1, ground.1), (255, 255));
            assert!(head.0 > ground.0 * 2, "{head:?} stands out of {ground:?}");
            assert!(at(1, 19, 12).0 > head.0, "lit under the pointer");
            assert!(at(2, 19, 12).0 < head.0, "darker pressed");
        }
    }
}
