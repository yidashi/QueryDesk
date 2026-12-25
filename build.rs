use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut rgba = Vec::new();
    for y in 0..64i32 {
        for x in 0..64i32 {
            let dx = (2 * x - 63).abs();
            let dy = (2 * y - 63).abs();
            let mut pixel = if (dx - 36).max(0).pow(2) + (dy - 36).max(0).pow(2) < 28 * 28 {
                [24, 99 + (63 - y) as u8 / 3, 188, 255]
            } else {
                [0, 0, 0, 0]
            };
            if dx <= 39 {
                let arc = (1. - (dx as f64 / 39.).powi(2)).sqrt() * 6.;
                let v = y as f64;
                if (v - 17.).abs() <= arc
                    || [17., 30.]
                        .iter()
                        .any(|start| v > *start + arc + 2. && v <= *start + arc + 13.)
                {
                    pixel = [255, 255, 255, 255]
                }
            }
            rgba.extend(pixel);
        }
    }
    fs::write(out.join("logo.rgba"), &rgba).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").unwrap() != "windows" {
        return;
    }
    // ICO directory, one 64px BGRA DIB and its 1-bit AND mask.
    let mut ico = vec![0, 0, 1, 0, 1, 0, 64, 64, 0, 0, 1, 0, 32, 0];
    for n in [
        40 + 64 * 64 * 4 + 512u32,
        22,
        40,
        64,
        128,
        0x200001,
        0,
        64 * 64 * 4,
        0,
        0,
        0,
        0,
    ] {
        ico.extend(n.to_le_bytes());
    }
    for row in rgba.chunks_exact(64 * 4).rev() {
        for px in row.chunks_exact(4) {
            ico.extend([px[2], px[1], px[0], px[3]]);
        }
    }
    ico.extend([0; 512]);
    let path = out.join("querydesk.ico");
    fs::write(&path, ico).unwrap();
    let mut res = winresource::WindowsResource::new();
    if env::var("HOST").unwrap().contains("linux")
        && env::var("TARGET").unwrap() == "x86_64-pc-windows-gnu"
    {
        res.set_windres_path("x86_64-w64-mingw32-windres")
            .set_ar_path("x86_64-w64-mingw32-ar");
    }
    res.set_icon(path.to_str().unwrap())
        .set("FileDescription", "QueryDesk")
        .set("ProductName", "QueryDesk")
        .compile()
        .unwrap();
}
