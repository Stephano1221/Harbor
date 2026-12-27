//! Render the small two-sail mark at build time. The executable, taskbar and
//! tray share the same original icon, with no runtime image files to locate.
use std::{env, fs, path::PathBuf};

fn rgba(n: usize) -> Vec<u8> {
    let mut pixels = Vec::with_capacity(n * n * 4);
    for y in 0..n {
        for x in 0..n {
            let mut total = [0u32; 4];
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = (4 * x + sx) as f32 * 8. / n as f32;
                    let y = (4 * y + sy) as f32 * 8. / n as f32;
                    let edge = |(a, b): (f32, f32)| ((a - 16.).abs() - b).max(0.);
                    if edge((x, 8.)).hypot(edge((y, 8.))) > 8. {
                        continue;
                    }
                    let main = (5.0..=15.0).contains(&x) && y >= 27. - 1.5 * x && y <= 20.;
                    let small = (17.0..=27.0).contains(&x) && y >= 1.1 * x - 9.5 && y <= 20.;
                    let hull = (5.0..=27.0).contains(&x)
                        && (22.0..=26.0).contains(&y)
                        && x >= y - 17.
                        && x <= 49. - y;
                    let color = if main || hull {
                        [245, 255, 255, 255]
                    } else if small {
                        [62, 219, 188, 255]
                    } else {
                        [12, 56, 74, 255]
                    };
                    for i in 0..4 {
                        total[i] += color[i];
                    }
                }
            }
            let samples = total[3] / 255;
            for v in &total[..3] {
                pixels.push((v / samples.max(1)) as u8);
            }
            pixels.push((total[3] / 16) as u8);
        }
    }
    pixels
}

fn icon(n: usize, pixels: &[u8]) -> Vec<u8> {
    let mut data = vec![0, 0, 1, 0, 1, 0, n as u8, n as u8, 0, 0, 1, 0, 32, 0];
    let mask = n * n / 8;
    for d in [
        (40 + pixels.len() + mask) as u32,
        22,
        40,
        n as u32,
        2 * n as u32,
        0x0020_0001,
        0,
        pixels.len() as u32,
        0,
        0,
        0,
        0,
    ] {
        data.extend(d.to_le_bytes());
    }
    for row in pixels.chunks(n * 4).rev() {
        for p in row.chunks(4) {
            data.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    data.resize(data.len() + mask, 0);
    data
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let pixels = rgba(64);
    fs::write(out.join("mark.rgba"), &pixels).unwrap();
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        let ico = out.join("mark.ico");
        fs::write(&ico, icon(64, &pixels)).unwrap();
        winresource::WindowsResource::new()
            .set_icon(ico.to_str().unwrap())
            .set("FileDescription", "Harbor Backup")
            .set("ProductName", "Harbor")
            .set("OriginalFilename", "Harbor.exe")
            .compile()
            .unwrap();
    }
}
