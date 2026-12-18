//! Shapes with smooth edges for the app's window, drawn into 32-bit pixels (`0x00RRGGBB`, the
//! layout of a Windows bitmap). Windows' own drawing has no smooth edges, so the window draws
//! its cards, buttons and switches here, then puts text on top with Windows.
//!
//! Nothing here uses Windows, so it can be tested on its own.

/// A colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// From `0xRRGGBB`.
    pub const fn hex(value: u32) -> Self {
        Self((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }

    fn packed(self) -> u32 {
        (u32::from(self.0) << 16) | (u32::from(self.1) << 8) | u32::from(self.2)
    }

    fn unpacked(value: u32) -> Self {
        Self::hex(value & 0xFF_FFFF)
    }

    /// This colour laid over `under`, covering `cover` of it (0 to 1).
    pub fn over(self, under: Rgb, cover: f32) -> Rgb {
        let cover = cover.clamp(0.0, 1.0);
        let mix =
            |a: u8, b: u8| (f32::from(b) + (f32::from(a) - f32::from(b)) * cover).round() as u8;
        Rgb(
            mix(self.0, under.0),
            mix(self.1, under.1),
            mix(self.2, under.2),
        )
    }

    /// As Windows' text colours want it: `0x00BBGGRR`.
    pub fn colorref(self) -> u32 {
        (u32::from(self.2) << 16) | (u32::from(self.1) << 8) | u32::from(self.0)
    }
}

/// A rectangle in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Smaller by `by` on every side.
    pub fn inset(self, by: f32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            self.w - 2.0 * by,
            self.h - 2.0 * by,
        )
    }
}

/// How much of the pixel centred at (`px`, `py`) a rounded rectangle covers, from 0 to 1.
fn rounded_cover(area: Area, radius: f32, px: f32, py: f32) -> f32 {
    if area.w <= 0.0 || area.h <= 0.0 {
        return 0.0;
    }
    let (half_w, half_h) = (area.w / 2.0, area.h / 2.0);
    let radius = radius.clamp(0.0, half_w.min(half_h));
    let qx = (px - (area.x + half_w)).abs() - (half_w - radius);
    let qy = (py - (area.y + half_h)).abs() - (half_h - radius);
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let distance = outside + qx.max(qy).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
}

/// Pixels to draw on, with the window position of the top-left one.
pub struct Canvas<'a> {
    pixels: &'a mut [u32],
    width: i32,
    height: i32,
    origin: (i32, i32),
}

impl<'a> Canvas<'a> {
    /// `pixels` holds `width` × `height` pixels, rows from the top; the first one is at
    /// `origin` in the window. Shapes are placed in window pixels. With too few pixels the
    /// canvas has only the rows they fill.
    pub fn new(pixels: &'a mut [u32], width: i32, height: i32, origin: (i32, i32)) -> Self {
        let width = width.max(0);
        let rows = match width {
            0 => 0,
            w => i32::try_from(pixels.len() / w as usize).unwrap_or(i32::MAX),
        };
        let height = height.clamp(0, rows);
        Self {
            pixels,
            width,
            height,
            origin,
        }
    }

    /// The colour at a window pixel, if it is on the canvas.
    pub fn get(&self, x: i32, y: i32) -> Option<Rgb> {
        let (cx, cy) = (x - self.origin.0, y - self.origin.1);
        let inside = (0..self.width).contains(&cx) && (0..self.height).contains(&cy);
        inside.then(|| Rgb::unpacked(self.pixels[(cy * self.width + cx) as usize]))
    }

    pub fn fill(&mut self, colour: Rgb) {
        let count = (self.width * self.height) as usize;
        self.pixels[..count].fill(colour.packed());
    }

    /// Lays `colour` over every pixel near `area`, by how much `cover` says it covers.
    fn shade(&mut self, area: Area, colour: Rgb, cover: impl Fn(f32, f32) -> f32) {
        let left = (area.x.floor() as i32 - 1 - self.origin.0).max(0);
        let top = (area.y.floor() as i32 - 1 - self.origin.1).max(0);
        let right = ((area.x + area.w).ceil() as i32 + 1 - self.origin.0).min(self.width);
        let bottom = ((area.y + area.h).ceil() as i32 + 1 - self.origin.1).min(self.height);
        for y in top..bottom {
            let py = (y + self.origin.1) as f32 + 0.5;
            for x in left..right {
                let amount = cover((x + self.origin.0) as f32 + 0.5, py);
                if amount <= 0.0 {
                    continue;
                }
                let pixel = &mut self.pixels[(y * self.width + x) as usize];
                *pixel = if amount >= 1.0 {
                    colour.packed()
                } else {
                    colour.over(Rgb::unpacked(*pixel), amount).packed()
                };
            }
        }
    }

    /// A filled rectangle with rounded corners.
    pub fn rounded(&mut self, area: Area, radius: f32, colour: Rgb) {
        self.shade(area, colour, |x, y| rounded_cover(area, radius, x, y));
    }

    /// The outline of a rounded rectangle, `width` thick, inside `area`.
    pub fn outline(&mut self, area: Area, radius: f32, width: f32, colour: Rgb) {
        let inner = area.inset(width);
        let inner_radius = (radius - width).max(0.0);
        self.shade(area, colour, |x, y| {
            rounded_cover(area, radius, x, y) - rounded_cover(inner, inner_radius, x, y)
        });
    }

    /// A rounded rectangle with a one-pixel border.
    pub fn framed(&mut self, area: Area, radius: f32, fill: Rgb, border: Rgb) {
        self.rounded(area, radius, border);
        self.rounded(area.inset(1.0), (radius - 1.0).max(0.0), fill);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, colour: Rgb) {
        let area = Area::new(cx - radius, cy - radius, radius * 2.0, radius * 2.0);
        self.rounded(area, radius, colour);
    }

    /// A square picture of `size` pixels in `0xAARRGGBB`, colours not multiplied by alpha.
    pub fn picture(&mut self, x: i32, y: i32, size: u32, pixels: &[u32]) {
        let size = size as i32;
        for row in 0..size {
            for column in 0..size {
                let source = pixels[(row * size + column) as usize];
                let alpha = (source >> 24) as f32 / 255.0;
                let (cx, cy) = (x + column - self.origin.0, y + row - self.origin.1);
                let inside = (0..self.width).contains(&cx) && (0..self.height).contains(&cy);
                if alpha <= 0.0 || !inside {
                    continue;
                }
                let pixel = &mut self.pixels[(cy * self.width + cx) as usize];
                *pixel = Rgb::unpacked(source)
                    .over(Rgb::unpacked(*pixel), alpha)
                    .packed();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgb = Rgb(255, 255, 255);
    const RED: Rgb = Rgb(200, 40, 30);

    fn canvas(pixels: &mut Vec<u32>, size: i32) -> Canvas<'_> {
        pixels.resize((size * size) as usize, 0);
        let mut canvas = Canvas::new(pixels, size, size, (0, 0));
        canvas.fill(WHITE);
        canvas
    }

    #[test]
    fn colours_mix_and_turn_into_windows_order() {
        assert_eq!(Rgb::hex(0xC42B1C), Rgb(0xC4, 0x2B, 0x1C));
        assert_eq!(Rgb(0, 0, 0).over(WHITE, 0.5), Rgb(128, 128, 128));
        assert_eq!(RED.over(WHITE, 1.0), RED);
        assert_eq!(RED.over(WHITE, 0.0), WHITE);
        assert_eq!(Rgb(1, 2, 3).colorref(), 0x0003_0201);
    }

    #[test]
    fn a_rounded_rectangle_fills_its_middle_and_spares_its_corners() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 40);
        c.rounded(Area::new(4.0, 4.0, 32.0, 32.0), 8.0, RED);
        assert_eq!(c.get(20, 20), Some(RED));
        assert_eq!(c.get(4, 20), Some(RED), "straight edge, inside");
        assert_eq!(c.get(3, 20), Some(WHITE), "straight edge, outside");
        assert_eq!(c.get(4, 4), Some(WHITE), "the corner is cut off");
    }

    #[test]
    fn rounded_corners_blend_into_what_is_under_them() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 40);
        c.rounded(Area::new(4.0, 4.0, 32.0, 32.0), 8.0, RED);
        let blended = (0..40)
            .flat_map(|y| (0..40).map(move |x| (x, y)))
            .filter_map(|(x, y)| c.get(x, y))
            .filter(|p| *p != RED && *p != WHITE)
            .count();
        assert!(blended >= 8, "{blended} blended pixels");
    }

    #[test]
    fn shapes_past_the_edge_are_cut_off_without_harm() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 10);
        c.rounded(Area::new(-20.0, -20.0, 25.0, 100.0), 4.0, RED);
        c.circle(50.0, 50.0, 5.0, RED);
        assert_eq!(c.get(0, 0), Some(RED));
        assert_eq!(c.get(9, 9), Some(WHITE));
        assert_eq!(c.get(10, 0), None);
    }

    #[test]
    fn the_origin_places_the_canvas_in_the_window() {
        let mut pixels = vec![0; 100];
        let mut c = Canvas::new(&mut pixels, 10, 10, (100, 50));
        c.fill(WHITE);
        c.rounded(Area::new(104.0, 54.0, 2.0, 2.0), 0.0, RED);
        assert_eq!(c.get(104, 54), Some(RED));
        assert_eq!(c.get(103, 54), Some(WHITE));
        assert_eq!(c.get(4, 4), None);
    }

    #[test]
    fn a_framed_shape_has_a_border_and_a_fill() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 20);
        let border = Rgb(100, 100, 100);
        c.framed(Area::new(2.0, 2.0, 16.0, 16.0), 2.0, RED, border);
        assert_eq!(c.get(2, 10), Some(border));
        assert_eq!(c.get(3, 10), Some(RED));
        assert_eq!(c.get(10, 10), Some(RED));
    }

    #[test]
    fn an_outline_leaves_the_inside_alone() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 20);
        c.outline(Area::new(2.0, 2.0, 16.0, 16.0), 3.0, 2.0, RED);
        assert_eq!(c.get(2, 10), Some(RED));
        assert_eq!(c.get(3, 10), Some(RED));
        assert_eq!(c.get(4, 10), Some(WHITE));
        assert_eq!(c.get(10, 10), Some(WHITE));
    }

    #[test]
    fn a_picture_blends_by_its_own_alpha() {
        let mut pixels = Vec::new();
        let mut c = canvas(&mut pixels, 4);
        let picture = [0xFF_000000, 0x80_000000, 0x00_000000, 0xFF_C8281E];
        c.picture(1, 1, 2, &picture);
        assert_eq!(c.get(1, 1), Some(Rgb(0, 0, 0)));
        assert_eq!(c.get(2, 1), Some(Rgb(127, 127, 127)));
        assert_eq!(c.get(1, 2), Some(WHITE));
        assert_eq!(c.get(2, 2), Some(RED));
        c.picture(3, 3, 2, &picture);
        assert_eq!(c.get(3, 3), Some(Rgb(0, 0, 0)), "partly off the canvas");
    }

    #[test]
    fn too_few_pixels_shorten_the_canvas_instead_of_failing() {
        let mut pixels = vec![0u32; 10 * 3];
        let mut c = Canvas::new(&mut pixels, 10, 8, (0, 0));
        c.fill(RED);
        assert_eq!(c.get(9, 2), Some(RED));
        assert_eq!(c.get(0, 3), None, "rows past the pixels are not there");
        let mut none: Vec<u32> = Vec::new();
        assert_eq!(Canvas::new(&mut none, 0, 8, (0, 0)).get(0, 0), None);
    }
}
