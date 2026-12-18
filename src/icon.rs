//! The app's icon, drawn in code at exactly the size Windows asks for, so it is sharp at every
//! size: a dark rounded tile with a white "go back" arrow around a coloured dot. The dot's
//! colour shows the state (red: recording). The build script uses the same drawing for the
//! icon inside the program file.
//!
//! Nothing here uses Windows, so the build script can include this file as it is.

/// Red: recording.
pub const RED: (u8, u8, u8) = (235, 64, 52);
/// Grey: paused or starting.
pub const GREY: (u8, u8, u8) = (150, 156, 166);
/// Amber: a problem.
pub const AMBER: (u8, u8, u8) = (245, 170, 20);

const TOP: (f32, f32, f32) = (52.0, 56.0, 68.0);
const BOTTOM: (f32, f32, f32) = (22.0, 23.0, 29.0);
const ARROW: (f32, f32, f32) = (246.0, 247.0, 250.0);

/// The shapes, in a square from 0 to 1 with y going down.
struct Shapes {
    /// The clear gap around the tile: whole pixels, so its straight edges are sharp.
    margin: f32,
    tile_corner: f32,
    ring_radius: f32,
    stroke: f32,
    dot_radius: f32,
    /// Where the arc starts and ends, in degrees counter-clockwise from the right.
    arc_from: f32,
    arc_to: f32,
    head: f32,
}

impl Shapes {
    /// Small icons get bolder lines, so they stay readable.
    fn for_size(size: u32) -> Self {
        let small = size <= 24;
        Self {
            margin: (0.03 * size as f32).round() / size as f32,
            tile_corner: 0.23,
            ring_radius: if small { 0.27 } else { 0.265 },
            stroke: if small { 0.095 } else { 0.075 },
            dot_radius: if small { 0.125 } else { 0.12 },
            arc_from: 150.0,
            arc_to: 95.0 + 360.0,
            head: if small { 0.21 } else { 0.19 },
        }
    }
}

/// The icon as `size`×`size` pixels, rows from the top, each `0xAARRGGBB` with the colour not
/// multiplied by its alpha, as Windows' icons want.
pub fn pixels(size: u32, dot: (u8, u8, u8)) -> Vec<u32> {
    let shapes = Shapes::for_size(size);
    // More samples per pixel where pixels are few.
    let samples: u32 = if size <= 48 { 8 } else { 4 };
    let mut out = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0f32; 4];
            for sy in 0..samples {
                for sx in 0..samples {
                    let u = (x as f32 + (sx as f32 + 0.5) / samples as f32) / size as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / samples as f32) / size as f32;
                    if let Some((r, g, b)) = colour_at(&shapes, u, v, dot) {
                        sum[0] += r;
                        sum[1] += g;
                        sum[2] += b;
                        sum[3] += 1.0;
                    }
                }
            }
            let n = (samples * samples) as f32;
            let covered = sum[3].max(1.0);
            let channel = |c: f32| (c / covered).round().clamp(0.0, 255.0) as u32;
            let alpha = (sum[3] / n * 255.0).round() as u32;
            let colour = (channel(sum[0]) << 16) | (channel(sum[1]) << 8) | channel(sum[2]);
            out.push((alpha << 24) | if alpha == 0 { 0 } else { colour });
        }
    }
    out
}

/// The colour at one point, or `None` outside the tile.
fn colour_at(s: &Shapes, u: f32, v: f32, dot: (u8, u8, u8)) -> Option<(f32, f32, f32)> {
    if !in_rounded_square(u, v, s.margin, s.tile_corner) {
        return None;
    }
    let (dx, dy) = (u - 0.5, v - 0.5);
    let distance = (dx * dx + dy * dy).sqrt();
    if distance <= s.dot_radius {
        return Some((f32::from(dot.0), f32::from(dot.1), f32::from(dot.2)));
    }
    if on_arc(s, dx, dy, distance) || in_head(s, u, v) {
        return Some(ARROW);
    }
    // Lighter at the top, like light falling on it.
    let t = v.clamp(0.0, 1.0);
    let mix = |a: f32, b: f32| a + (b - a) * t;
    Some((
        mix(TOP.0, BOTTOM.0),
        mix(TOP.1, BOTTOM.1),
        mix(TOP.2, BOTTOM.2),
    ))
}

fn in_rounded_square(u: f32, v: f32, margin: f32, corner: f32) -> bool {
    let half = 0.5 - margin;
    let qx = ((u - 0.5).abs() - (half - corner)).max(0.0);
    let qy = ((v - 0.5).abs() - (half - corner)).max(0.0);
    (u - 0.5).abs() <= half && (v - 0.5).abs() <= half && qx * qx + qy * qy <= corner * corner
}

fn on_arc(s: &Shapes, dx: f32, dy: f32, distance: f32) -> bool {
    if (distance - s.ring_radius).abs() > s.stroke / 2.0 {
        return false;
    }
    // Counter-clockwise from the right, with y going up.
    let angle = (-dy).atan2(dx).to_degrees().rem_euclid(360.0);
    let shifted = if angle < s.arc_from {
        angle + 360.0
    } else {
        angle
    };
    shifted <= s.arc_to
}

/// The arrowhead at the arc's end, pointing the way the arc runs (to the left at the top).
fn in_head(s: &Shapes, u: f32, v: f32) -> bool {
    let end = s.arc_to.to_radians();
    let (cx, cy) = (
        0.5 + s.ring_radius * end.cos(),
        0.5 - s.ring_radius * end.sin(),
    );
    // Along the arc (counter-clockwise), and outward from the centre.
    let (ax, ay) = (-end.sin(), -end.cos());
    let (ox, oy) = (end.cos(), -end.sin());
    let (px, py) = (u - cx, v - cy);
    let along = px * ax + py * ay;
    let across = px * ox + py * oy;
    let length = s.head * 0.85;
    // A triangle: its base across the line at the arc's end, its tip `length` ahead.
    along >= 0.0 && along <= length && across.abs() <= (s.head / 2.0) * (1.0 - along / length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(pixels: &[u32], size: u32, x: u32, y: u32) -> u32 {
        pixels[(y * size + x) as usize]
    }

    #[test]
    fn the_corners_are_clear_and_the_middle_is_the_state_colour() {
        for size in [16, 20, 24, 32, 48, 256] {
            let p = pixels(size, RED);
            assert_eq!(p.len(), (size * size) as usize);
            assert_eq!(at(&p, size, 0, 0) >> 24, 0, "corner of {size}");
            let middle = at(&p, size, size / 2, size / 2);
            assert_eq!(middle >> 24, 255, "middle of {size}");
            let (r, g, b) = ((middle >> 16) & 255, (middle >> 8) & 255, middle & 255);
            assert_eq!((r, g, b), (235, 64, 52), "dot of {size}");
        }
    }

    #[test]
    fn the_dot_takes_the_colour_given() {
        let p = pixels(32, AMBER);
        assert_eq!(at(&p, 32, 16, 16) & 0xFF_FFFF, 0xF5_AA14);
    }

    #[test]
    fn curved_edges_are_smooth_not_jagged() {
        let size = 32;
        let p = pixels(size, RED);
        // The rounded corners blend into the background.
        let partly = p
            .iter()
            .filter(|px| (1..255).contains(&(**px >> 24)))
            .count();
        assert!(partly >= 8, "{partly} pixels partly covered");
        // The dot's edge blends into the tile.
        let edge = at(&p, size, size / 2 + 4, size / 2);
        let red = (edge >> 16) & 255;
        assert!(red > 30 && red < 235, "dot edge {edge:08X}");
    }

    #[test]
    fn the_straight_edges_land_on_whole_pixels_at_every_size() {
        for size in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
            let p = pixels(size, RED);
            // Down the middle column and along the middle row: no half-covered rim.
            for i in 0..size {
                for px in [at(&p, size, size / 2, i), at(&p, size, i, size / 2)] {
                    let alpha = px >> 24;
                    assert!(
                        alpha == 0 || alpha == 255,
                        "size {size}, step {i}: {px:08X}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_partly_covered_corner_keeps_the_tiles_own_colour() {
        let size = 32;
        let p = pixels(size, RED);
        let corner = p
            .iter()
            .find(|px| (1..200).contains(&(**px >> 24)))
            .expect("a partly covered pixel");
        // Not darkened toward black by its low coverage.
        assert!((corner >> 16) & 255 >= 20, "{corner:08X}");
    }

    #[test]
    fn the_arrow_is_white_and_leaves_a_gap_at_the_top_left() {
        let size = 64;
        let s = Shapes::for_size(size);
        let ring = |degrees: f32| {
            let a = degrees.to_radians();
            let x = (0.5 + s.ring_radius * a.cos()) * size as f32;
            let y = (0.5 - s.ring_radius * a.sin()) * size as f32;
            at(&pixels(size, RED), size, x as u32, y as u32)
        };
        assert_eq!(
            ring(270.0) & 0xFF_FFFF,
            0xF6_F7FA,
            "bottom of the ring is arrow"
        );
        assert_eq!(
            ring(60.0) & 0xFF_FFFF,
            0xF6_F7FA,
            "top right of the ring is arrow"
        );
        assert_ne!(
            ring(140.0) & 0xFF_FFFF,
            0xF6_F7FA,
            "the gap, behind the arrowhead"
        );
    }
}
