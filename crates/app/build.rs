#[path = "src/glyph.rs"]
mod glyph;

use std::path::{Path, PathBuf};

fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let style = if os == "macos" { "cupertino" } else { "fluent" };
    let cfg = slint_build::CompilerConfiguration::new().with_style(style.into());
    slint_build::compile_with_config("ui/app.slint", cfg).expect("slint build");
    println!("cargo:rerun-if-changed=src/glyph.rs");

    // Embed Info.plist so CoreBluetooth allows the bare binary too (it needs NSBluetoothAlwaysUsageDescription).
    if os == "macos" {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{dir}/macos/Info.plist");
        println!("cargo:rerun-if-changed=macos/Info.plist");
    }

    // Windows: exe icon and version info (Task Manager shows FileDescription).
    if os == "windows" {
        let ico = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("infinite.ico");
        write_ico(&ico, &[16, 24, 32, 48, 64]);
        let mut res = winresource::WindowsResource::new();
        res.set_icon(ico.to_str().unwrap()).set("FileDescription", "JBL Infinite").set("ProductName", "JBL Infinite");
        // Needs rc.exe (Windows SDK) or windres; build without the icon rather than fail.
        if let Err(e) = res.compile() {
            println!("cargo:warning=exe icon skipped: {e}");
        }
    }
}

/// .ico with 32-bit BMP images (no 256 px PNG: it would add ~260 KB).
fn write_ico(path: &Path, sizes: &[u32]) {
    let images: Vec<Vec<u8>> = sizes.iter().map(|&n| bmp(n)).collect();
    let mut out = vec![0, 0, 1, 0];
    out.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (&n, img) in sizes.iter().zip(&images) {
        out.extend([n as u8, n as u8, 0, 0]);
        out.extend(1u16.to_le_bytes()); // planes
        out.extend(32u16.to_le_bytes()); // bits per pixel
        out.extend((img.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += img.len() as u32;
    }
    images.iter().for_each(|i| out.extend(i));
    std::fs::write(path, out).expect("write ico");
}

/// BITMAPINFOHEADER + bottom-up BGRA + empty AND mask.
fn bmp(n: u32) -> Vec<u8> {
    let rgba = glyph::app_icon(n);
    let mask_row = n.div_ceil(32) * 4;
    let mut out = Vec::new();
    for v in [40, n, 2 * n] {
        out.extend(v.to_le_bytes());
    }
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend([0u8; 24]); // compression, size, resolution, colours
    for row in (0..n).rev() {
        for px in rgba[(row * n * 4) as usize..((row + 1) * n * 4) as usize].chunks(4) {
            out.extend([px[2], px[1], px[0], px[3]]);
        }
    }
    out.resize(out.len() + (mask_row * n) as usize, 0);
    out
}
