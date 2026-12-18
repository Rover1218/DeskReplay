//! A small picture from a clip, for the badge that says it was saved. Nothing here uses
//! Windows, so it can be tested on its own.

use crate::paint::Rgb;

/// Pixels as `0x00RRGGBB`, rows from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    width: usize,
    height: usize,
    pixels: Vec<u32>,
}

/// A decoded video picture in NV12: brightness for every pixel, then colour for every four.
pub struct Nv12<'a> {
    pub data: &'a [u8],
    /// Bytes from one row to the next.
    pub stride: usize,
    /// Rows of brightness in `data`; decoders round them up, so there can be more than shown.
    pub rows: usize,
    /// The part that is shown.
    pub size: (usize, usize),
}

impl Nv12<'_> {
    fn is_whole(&self) -> bool {
        let (width, height) = self.size;
        // Colour comes in pairs of bytes, so a row always has an even number of them.
        let shown = self.stride.is_multiple_of(2)
            && (2..=self.stride).contains(&width)
            && (2..=self.rows).contains(&height);
        let needed = self
            .stride
            .checked_mul(self.rows)
            .and_then(|y| y.checked_add(self.stride * self.rows.div_ceil(2)));
        shown && needed.is_some_and(|n| n <= self.data.len())
    }

    /// The average of a block of pixels, never empty: columns and rows from and up to.
    fn average(&self, (left, right): (usize, usize), (top, bottom): (usize, usize)) -> Rgb {
        let (mut y, mut count) = (0u64, 0u64);
        for row in top..bottom {
            let line = &self.data[row * self.stride..][left..right];
            y += line.iter().map(|v| u64::from(*v)).sum::<u64>();
            count += line.len() as u64;
        }
        let colour = self.stride * self.rows;
        let (mut u, mut v, mut pairs) = (0u64, 0u64, 0u64);
        for row in top / 2..bottom.div_ceil(2) {
            let line = &self.data[colour + row * self.stride..];
            for pair in line[left / 2 * 2..right.div_ceil(2) * 2].as_chunks::<2>().0 {
                u += u64::from(pair[0]);
                v += u64::from(pair[1]);
                pairs += 1;
            }
        }
        let mean = |sum: u64, n: u64| sum as f32 / n.max(1) as f32;
        to_rgb(mean(y, count), mean(u, pairs), mean(v, pairs))
    }
}

/// BT.709 with video levels, as the app records.
fn to_rgb(y: f32, u: f32, v: f32) -> Rgb {
    let (y, u, v) = (1.1644 * (y - 16.0), u - 128.0, v - 128.0);
    let byte = |value: f32| value.round().clamp(0.0, 255.0) as u8;
    Rgb(
        byte(y + 1.7927 * v),
        byte(y - 0.2132 * u - 0.5329 * v),
        byte(y + 2.1124 * u),
    )
}

/// Part `i` of `count` equal parts of `whole`, at least one wide.
fn part(i: usize, count: usize, whole: usize) -> (usize, usize) {
    let from = i * whole / count;
    (from, ((i + 1) * whole / count).max(from + 1))
}

impl Picture {
    /// A smaller copy of a video picture, at most `width` wide, in the same shape. None if
    /// the data is not what it says.
    pub fn from_video(video: &Nv12, width: usize) -> Option<Self> {
        if !video.is_whole() {
            return None;
        }
        let (full_w, full_h) = video.size;
        let width = width.clamp(1, full_w);
        let height = (full_h * width / full_w).max(1);
        let pixels = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| {
                let (columns, rows) = (part(x, width, full_w), part(y, height, full_h));
                video.average(columns, rows).packed()
            })
            .collect();
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    /// A made-up evening sky over hills, to show how a picture looks without using anybody's.
    pub fn sample() -> Self {
        let (width, height) = (320, 180);
        let (night, dusk, hill) = (Rgb(38, 30, 84), Rgb(255, 140, 92), Rgb(24, 20, 48));
        let pixels = (0..width * height)
            .map(|i| {
                let (x, y) = ((i % width) as f32, (i / width) as f32);
                let ridge = 128.0 + 18.0 * (x / 47.0).sin() + 7.0 * (x / 17.0).cos();
                let sun = (x - 210.0).hypot(y - 104.0);
                let colour = match () {
                    () if y > ridge => hill,
                    () if sun < 20.0 => Rgb(255, 226, 168),
                    () => dusk.over(night, (y / 130.0).powf(1.4)),
                };
                colour.packed()
            })
            .collect();
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// The colour of pixel (`x`, `y`) of a `width` × `height` copy that shows as much of the
    /// middle of this picture as fits its shape.
    pub fn fitted(&self, (x, y): (usize, usize), (width, height): (usize, usize)) -> Rgb {
        let (width, height) = (width.max(1), height.max(1));
        // The widest or highest middle part with the copy's shape.
        let wide = (self.height * width / height).clamp(1, self.width);
        let high = (self.width * height / width).clamp(1, self.height);
        let (left, top) = ((self.width - wide) / 2, (self.height - high) / 2);
        let (from_x, to_x) = part(x.min(width - 1), width, wide);
        let (from_y, to_y) = part(y.min(height - 1), height, high);
        let (mut sums, mut count) = ([0u32; 3], 0u32);
        for row in from_y..to_y {
            for column in from_x..to_x {
                let pixel = self.pixels[(top + row) * self.width + left + column];
                let Rgb(r, g, b) = Rgb::hex(pixel);
                for (sum, value) in sums.iter_mut().zip([r, g, b]) {
                    *sum += u32::from(value);
                }
                count += 1;
            }
        }
        let [r, g, b] = sums.map(|sum| (sum / count.max(1)) as u8);
        Rgb(r, g, b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A video picture in two halves: `left` and `right`, each (brightness, u, v).
    fn halves(
        (width, height): (usize, usize),
        (stride, rows): (usize, usize),
        left: [u8; 3],
        right: [u8; 3],
    ) -> Vec<u8> {
        let side = |x: usize| if x < width / 2 { left } else { right };
        let mut data = vec![0; stride * rows * 3 / 2];
        for y in 0..height {
            for x in 0..width {
                data[y * stride + x] = side(x)[0];
                let colour = stride * rows + y / 2 * stride + x / 2 * 2;
                data[colour] = side(x)[1];
                data[colour + 1] = side(x)[2];
            }
        }
        data
    }

    const WHITE: [u8; 3] = [235, 128, 128];
    const RED: [u8; 3] = [63, 102, 240];

    fn close(a: Rgb, b: Rgb) -> bool {
        let near = |a: u8, b: u8| a.abs_diff(b) <= 3;
        near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2)
    }

    #[test]
    fn a_video_picture_becomes_small_in_the_same_shape_and_colours() {
        // As a decoder gives 1080p: 1088 rows, wider lines.
        let data = halves((1920, 1080), (2048, 1088), WHITE, RED);
        let video = Nv12 {
            data: &data,
            stride: 2048,
            rows: 1088,
            size: (1920, 1080),
        };
        let small = Picture::from_video(&video, 320).unwrap();
        assert_eq!(small.size(), (320, 180));
        let at = |x, y| small.fitted((x, y), (320, 180));
        assert!(close(at(10, 170), Rgb(255, 255, 255)), "{:?}", at(10, 170));
        assert!(close(at(310, 179), Rgb(255, 0, 0)), "{:?}", at(310, 179));
    }

    #[test]
    fn a_picture_smaller_than_asked_keeps_its_size() {
        let data = halves((64, 36), (64, 36), WHITE, RED);
        let video = Nv12 {
            data: &data,
            stride: 64,
            rows: 36,
            size: (64, 36),
        };
        assert_eq!(Picture::from_video(&video, 320).unwrap().size(), (64, 36));
    }

    #[test]
    fn data_that_is_too_short_gives_no_picture() {
        let data = vec![0; 1000];
        for (stride, rows, size) in [
            (1920, 1080, (1920, 1080)),
            (10, 10, (20, 10)),
            (10, 10, (0, 0)),
            (usize::MAX, 2, (2, 2)),
        ] {
            let video = Nv12 {
                data: &data,
                stride,
                rows,
                size,
            };
            assert_eq!(Picture::from_video(&video, 320), None);
        }
    }

    #[test]
    fn rows_with_half_a_colour_give_no_picture() {
        // As long as 11 x 2 pixels need, but the last pair of colour bytes is cut in half.
        let data = vec![128; 11 * 3];
        let video = Nv12 {
            data: &data,
            stride: 11,
            rows: 2,
            size: (11, 2),
        };
        assert_eq!(Picture::from_video(&video, 320), None);
    }

    #[test]
    fn another_shape_shows_the_middle() {
        // Wide, with a red stripe at each side.
        let (width, height) = (300, 100);
        let side = |x: usize| !(100..200).contains(&x);
        let pixels = (0..width * height)
            .map(|i| if side(i % width) { 0xFF0000 } else { 0x00FF00 })
            .collect();
        let wide = Picture {
            width,
            height,
            pixels,
        };
        for x in [0, 25, 49] {
            assert_eq!(wide.fitted((x, 20), (50, 50)), Rgb(0, 255, 0), "at {x}");
        }
        // The whole of it in its own shape, also when made bigger.
        assert_eq!(wide.fitted((0, 0), (600, 200)), Rgb(255, 0, 0));
        assert_eq!(wide.fitted((300, 199), (600, 200)), Rgb(0, 255, 0));
    }
}
