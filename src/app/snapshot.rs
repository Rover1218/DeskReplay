//! For checking the window's look while building it: `--snapshot DIR` saves a picture of each
//! page of DeskReplay's own window, then quits. It draws only this window, never the screen.

use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};

use deskreplay::library::ClipFile;
use deskreplay::picture::Picture;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, PW_RENDERFULLCONTENT};

use super::badge::{self, Face, Message};

pub const STEP_MS: u32 = 2500;
/// The pages after the first. That one comes again at the end, because it shows how much RAM
/// the app uses, and that settles only some seconds after the start.
const NEXT: [usize; 7] = [1, 2, 3, 4, 5, 6, 0];

thread_local! {
    static PLAN: RefCell<Option<(PathBuf, usize)>> = const { RefCell::new(None) };
}

pub fn begin(dir: PathBuf) {
    PLAN.with(|p| *p.borrow_mut() = Some((dir, 0)));
}

/// Saves the page now shown; returns the next page to show, or `None` when all are saved.
pub fn step(window: HWND, page: usize) -> Option<usize> {
    let (dir, taken) = PLAN.with(|p| p.borrow().clone())?;
    if let Err(e) = save_one(window, &dir, &format!("page-{page}")) {
        super::system::log(&format!("snapshot failed: {e}"));
    }
    PLAN.with(|p| *p.borrow_mut() = Some((dir, taken + 1)));
    NEXT.get(taken).copied()
}

/// Saves a picture of each kind of badge, with made-up words and a made-up clip; then one for
/// each of `clips`.
pub fn save_badges(clips: &[ClipFile]) {
    let Some((dir, _)) = PLAN.with(|p| p.borrow().clone()) else {
        return;
    };
    let name = "Night Race 2026-12-18 21-04-11";
    let problem = "The disk with the clips folder is full. Free some space, then save again.";
    let badges = [
        Message::saved(Some(Picture::sample()), name, 120.0, 290 << 20),
        Message::saved(None, name, 120.0, 290 << 20),
        Message::new(
            Face::Symbol(badge::PAUSE),
            "Recording paused",
            "Nothing is recorded for now.",
        ),
        Message::new(
            Face::Symbol(badge::MIC_OFF),
            "Microphone muted",
            "Clips do not get your voice now.",
        ),
        Message::new(Face::Problem, "Clip not saved", problem),
        Message::saving(name),
    ];
    let of_clips = clips.iter().map(|c| {
        let seconds = c.seconds.unwrap_or_default();
        Message::saved(Some(Picture::sample()), &c.name, seconds, c.bytes)
    });
    for (i, message) in badges.into_iter().chain(of_clips).enumerate() {
        let saved = badge::show_off_screen(message)
            .map(|window| save_one(window, &dir, &format!("badge-{i}")));
        if let Some(Err(e)) = saved {
            super::system::log(&format!("snapshot failed: {e}"));
        }
    }
    badge::close();
}

/// Saves a picture of `window` in `dir`, as `name`.bmp.
pub fn save_one(window: HWND, dir: &Path, name: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    save(window, &dir.join(format!("{name}.bmp")))
}

fn save(window: HWND, path: &Path) -> std::io::Result<()> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect) }?;
    let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        ..Default::default()
    };
    let info = BITMAPINFO {
        bmiHeader: header,
        ..Default::default()
    };
    let pixels = unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let result = bitmap.map(|bitmap| {
            let old = SelectObject(dc, bitmap.into());
            // An off-screen window draws itself only when its picture is asked for, and that
            // first picture can be copied before the drawing arrives. The second has it all.
            for _ in 0..2 {
                let _ = PrintWindow(window, dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT));
                let _ = DwmFlush();
            }
            let _ = GdiFlush();
            // SAFETY: the section holds width × height 32-bit pixels until DeleteObject below.
            let copy = std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize)
                .to_vec();
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            copy
        });
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        result?
    };
    write_bmp(path, width, height, pixels)
}

fn write_bmp(path: &Path, width: i32, height: i32, mut pixels: Vec<u8>) -> std::io::Result<()> {
    // Windows leaves the alpha bytes at zero; make every pixel solid.
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let data = pixels.len() as u32;
    file.write_all(b"BM")?;
    file.write_all(&(54 + data).to_le_bytes())?;
    file.write_all(&0u32.to_le_bytes())?;
    file.write_all(&54u32.to_le_bytes())?;
    file.write_all(&40u32.to_le_bytes())?;
    file.write_all(&width.to_le_bytes())?;
    file.write_all(&(-height).to_le_bytes())?;
    file.write_all(&1u16.to_le_bytes())?;
    file.write_all(&32u16.to_le_bytes())?;
    file.write_all(&[0; 24])?;
    file.write_all(&pixels)?;
    file.flush()
}
