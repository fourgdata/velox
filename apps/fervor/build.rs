//! The launcher's icon on Windows (Explorer, the taskbar, shortcuts) and
//! its file details. The icon is made here from the Fervor logo
//! (`packaging/discord/fervor.png`, 1024 px) in the sizes Windows shows, each
//! a PNG inside the `.ico` file.

use std::path::PathBuf;

const LOGO: &str = "../../packaging/discord/fervor.png";
/// The icon's sizes in pixels, largest first.
const SIZES: [u32; 6] = [256, 64, 48, 32, 24, 16];

fn main() {
    println!("cargo:rerun-if-changed={LOGO}");
    println!("cargo:rerun-if-changed=build.rs");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let ico = out.join("fervor.ico");
    let logo = std::fs::read(LOGO).expect("the logo is part of the repository");
    std::fs::write(&ico, icon(&logo)).expect("OUT_DIR is writable");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon(&ico.to_string_lossy());
    res.set("FileDescription", "Fervor launcher");
    res.set("ProductName", "Fervor");
    if let Err(e) = res.compile() {
        // A check of the Windows build from another system has no resource
        // compiler; the launcher builds without its icon there.
        println!("cargo:warning=fervor: no icon in the launcher, the resource compiler failed: {e}");
    }
}

/// The `.ico` file for a PNG: an icon directory and one PNG for each of
/// [`SIZES`].
fn icon(png_bytes: &[u8]) -> Vec<u8> {
    let (width, height, rgba) = decode(png_bytes);
    let images: Vec<(u32, Vec<u8>)> = SIZES
        .iter()
        .map(|&size| (size, encode(size, &shrink(&rgba, width, height, size))))
        .collect();
    let count = images.len() as u16;
    let mut out = Vec::new();
    out.extend(0u16.to_le_bytes());
    out.extend(1u16.to_le_bytes()); // an icon
    out.extend(count.to_le_bytes());
    let mut offset = 6 + 16 * u32::from(count);
    for (size, data) in &images {
        // 0 stands for 256 in a directory entry's width and height.
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend([side, side, 0, 0]);
        out.extend(1u16.to_le_bytes()); // planes
        out.extend(32u16.to_le_bytes()); // bits a pixel
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in images {
        out.extend(data);
    }
    out
}

/// The PNG's pixels as RGBA, 8 bits each.
fn decode(png_bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().expect("the logo is a PNG");
    let mut buf = vec![0; reader.output_buffer_size().expect("the logo's size fits")];
    let info = reader.next_frame(&mut buf).expect("the logo decodes");
    let pixels = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..pixels * 4].to_vec(),
        png::ColorType::Rgb => buf[..pixels * 3]
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        other => panic!("the logo is RGB or RGBA, not {other:?}"),
    };
    (info.width, info.height, rgba)
}

/// `rgba` (`width` x `height`) made `size` x `size`, each pixel the mean of
/// the source pixels it covers.
fn shrink(rgba: &[u8], width: u32, height: u32, size: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for ty in 0..size {
        let (y0, y1) = (
            ty * height / size,
            ((ty + 1) * height / size).max(ty * height / size + 1),
        );
        for tx in 0..size {
            let (x0, x1) = (
                tx * width / size,
                ((tx + 1) * width / size).max(tx * width / size + 1),
            );
            let mut sum = [0u64; 4];
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * width + x) * 4) as usize;
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += u64::from(rgba[i + c]);
                    }
                }
            }
            let n = u64::from((y1 - y0) * (x1 - x0));
            out.extend(sum.map(|s| ((s + n / 2) / n) as u8));
        }
    }
    out
}

fn encode(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let mut encoder = png::Encoder::new(&mut data, size, size);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("a PNG header for the icon");
    writer.write_image_data(rgba).expect("the icon's pixels");
    writer.finish().expect("the icon's PNG");
    data
}
