//! Writes the app's icon to standard output as raw pixels (red, green, blue, alpha), for the
//! scripts that make the Store's logos and the pictures: `draw_icon SIZE`.

use std::io::Write;

use deskreplay::icon::{RED, pixels};

fn main() -> std::io::Result<()> {
    let size = std::env::args().nth(1).and_then(|s| s.parse().ok());
    let Some(size) = size.filter(|s| (1..=2048).contains(s)) else {
        return Err(std::io::Error::other("usage: draw_icon SIZE (1 to 2048)"));
    };
    let raw: Vec<u8> = pixels(size, RED)
        .into_iter()
        .flat_map(|p| p.rotate_left(8).to_be_bytes())
        .collect();
    std::io::stdout().write_all(&raw)
}
