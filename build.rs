//! Link settings, and the app's icon put into the program file (for Explorer, Start and the
//! taskbar). The icon is drawn by `src/icon.rs` at each size Windows uses, so none is scaled.

#[allow(dead_code)]
#[path = "src/icon.rs"]
mod icon;

use std::path::PathBuf;

/// The sizes Windows shows a program's icon at, for text sizes from 100% to 200%: small
/// (16 to 32), taskbar (24 to 48), Start and Explorer (32 to 96), and extra large (256).
const SIZES: [u32; 14] = [16, 20, 24, 30, 32, 36, 40, 48, 60, 64, 72, 80, 96, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    // The NVIDIA driver only reads this flag if the program exports it.
    println!("cargo:rustc-link-arg-bins=/EXPORT:NvOptimusEnablement");
    // The app's window uses the modern look of Windows' standard controls (version 6).
    println!("cargo:rustc-link-arg-bin=deskreplay=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=deskreplay=/MANIFESTDEPENDENCY:type='win32' \
         name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' \
         publicKeyToken='6595b64144ccf1df' language='*'"
    );
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let images: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .map(|&size| (size, icon_image(size, &icon::pixels(size, icon::RED))))
        .collect();
    let res = out.join("deskreplay.res");
    std::fs::write(&res, resources(&images)).expect("the icon resource can be written");
    // Also as an .ico file, to look at.
    std::fs::write(out.join("deskreplay.ico"), ico_file(&images)).expect("the .ico");
    println!("cargo:rustc-link-arg-bin=deskreplay={}", res.display());
}

/// One icon image as Windows stores it: a bitmap header, the pixels from the bottom row up,
/// then a 1-bit mask (set where the icon is clear, for old programs).
fn icon_image(size: u32, pixels: &[u32]) -> Vec<u8> {
    let mut data = Vec::new();
    let header: [u32; 10] = [40, size, size * 2, 0x0020_0001, 0, 0, 0, 0, 0, 0];
    for value in header {
        data.extend(value.to_le_bytes());
    }
    for y in (0..size).rev() {
        for x in 0..size {
            data.extend(pixels[(y * size + x) as usize].to_le_bytes());
        }
    }
    let row_bytes = size.div_ceil(32) * 4;
    for y in (0..size).rev() {
        let mut row = vec![0u8; row_bytes as usize];
        for x in 0..size {
            if pixels[(y * size + x) as usize] >> 24 == 0 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        data.extend(row);
    }
    data
}

/// The size byte of an icon directory: 0 means 256.
fn size_byte(size: u32) -> u8 {
    if size >= 256 { 0 } else { size as u8 }
}

/// A compiled resource file (.res) with the images as icons 1..n and one icon group, which
/// Windows shows for the program file.
fn resources(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    const ICON: u16 = 3;
    const GROUP_ICON: u16 = 14;
    // The empty entry every .res file starts with.
    let mut out = Vec::new();
    resource(&mut out, 0, 0, 0, &[]);
    for (n, (_, data)) in images.iter().enumerate() {
        resource(&mut out, ICON, n as u16 + 1, 0x1010, data);
    }
    let mut group = Vec::new();
    group.extend(
        [0u16, 1, images.len() as u16]
            .map(u16::to_le_bytes)
            .concat(),
    );
    for (n, (size, data)) in images.iter().enumerate() {
        group.extend([size_byte(*size), size_byte(*size), 0, 0]);
        group.extend([1u16, 32].map(u16::to_le_bytes).concat());
        group.extend((data.len() as u32).to_le_bytes());
        group.extend((n as u16 + 1).to_le_bytes());
    }
    resource(&mut out, GROUP_ICON, 1, 0x1030, &group);
    out
}

/// One resource with a numbered type and name, in the .res layout.
fn resource(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    out.extend(
        [0xFFFFu16, kind, 0xFFFF, name]
            .map(u16::to_le_bytes)
            .concat(),
    );
    out.extend(0u32.to_le_bytes());
    // Flags, then language: neutral.
    out.extend([flags, 0].map(u16::to_le_bytes).concat());
    out.extend([0u32, 0].map(u32::to_le_bytes).concat());
    out.extend(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

/// The same images as an .ico file.
fn ico_file(images: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(
        [0u16, 1, images.len() as u16]
            .map(u16::to_le_bytes)
            .concat(),
    );
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in images {
        out.extend([size_byte(*size), size_byte(*size), 0, 0]);
        out.extend([1u16, 32].map(u16::to_le_bytes).concat());
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend(data);
    }
    out
}
