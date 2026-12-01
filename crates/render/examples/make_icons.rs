//! Renders the app icons for every platform from the brand SVGs into `packaging/icons/`:
//!
//! - `macos/AppIcon.iconset/*.png` (the tile on Apple's 824/1024 grid, for `iconutil`)
//! - `windows/dollyscope.ico` (16–256 px, PNG-compressed entries)
//! - `linux/hicolor/<n>x<n>/apps/com.dollyscope.app.png` and the scalable SVG
//! - `tray/tray-template@2x.png` and `tray/tray-color@2x.png` (menu bar / system tray)
//!
//! Run from the repo root: `cargo run -p dollyscope-render --example make_icons`.

use std::path::{Path, PathBuf};

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mark = std::fs::read_to_string(root.join("assets/brand/mark.svg")).expect("assets/brand/mark.svg");
    let mono = std::fs::read_to_string(root.join("assets/brand/mark-mono.svg")).expect("assets/brand/mark-mono.svg");
    let out = root.join("packaging/icons");

    // macOS: Big Sur-style icons sit on an 824/1024 grid with room for the system shadow.
    let mac_svg = mac_tile(&mark);
    let iconset = out.join("macos/AppIcon.iconset");
    std::fs::create_dir_all(&iconset).unwrap();
    for (pt, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
        let px = pt * scale;
        let name = if scale == 1 { format!("icon_{pt}x{pt}.png") } else { format!("icon_{pt}x{pt}@2x.png") };
        write_png(&iconset.join(name), &render(&mac_svg, px, px), px, px);
    }

    // Windows: one .ico with PNG-compressed entries.
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut entries = Vec::new();
    for &s in &sizes {
        entries.push((s, encode_png(&render(&mark, s, s), s, s)));
    }
    std::fs::create_dir_all(out.join("windows")).unwrap();
    std::fs::write(out.join("windows/dollyscope.ico"), ico(&entries)).unwrap();

    // Linux: hicolor theme sizes plus the SVG itself.
    for s in [16u32, 24, 32, 48, 64, 128, 256, 512] {
        let dir = out.join(format!("linux/hicolor/{s}x{s}/apps"));
        std::fs::create_dir_all(&dir).unwrap();
        write_png(&dir.join("com.dollyscope.app.png"), &render(&mark, s, s), s, s);
    }
    let scalable = out.join("linux/hicolor/scalable/apps");
    std::fs::create_dir_all(&scalable).unwrap();
    std::fs::write(scalable.join("com.dollyscope.app.svg"), &mark).unwrap();

    // Tray: a template (black on transparent; macOS tints it) and a full-colour mark.
    let tray = out.join("tray");
    std::fs::create_dir_all(&tray).unwrap();
    write_png(&tray.join("tray-template@2x.png"), &render(&mono, 36, 36), 36, 36);
    write_png(&tray.join("tray-color@2x.png"), &render(&mark, 64, 64), 64, 64);

    println!("icons written to {}", out.display());
}

/// Wraps the full-bleed tile in Apple's icon grid: 824 px tile centred on a 1024 canvas, with a
/// soft drop shadow underneath.
fn mac_tile(mark: &str) -> String {
    let inner = mark.split_once('>').map(|(_, rest)| rest).unwrap_or(mark); // drop the outer <svg ...>
    let inner = inner.rsplit_once("</svg>").map(|(body, _)| body).unwrap_or(inner);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">
  <defs>
    <filter id="mac-shadow" x="-20%" y="-20%" width="140%" height="150%">
      <feGaussianBlur in="SourceAlpha" stdDeviation="14"/>
      <feOffset dy="12"/>
      <feComponentTransfer><feFuncA type="linear" slope="0.35"/></feComponentTransfer>
      <feMerge><feMergeNode/><feMergeNode in="SourceGraphic"/></feMerge>
    </filter>
  </defs>
  <g filter="url(#mac-shadow)">
    <svg x="100" y="100" width="824" height="824" viewBox="0 0 1024 1024">{inner}</svg>
  </g>
</svg>"##
    )
}

fn render(svg: &str, w: u32, h: u32) -> Vec<u8> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).expect("valid SVG");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).unwrap();
    let size = tree.size();
    let t = resvg::tiny_skia::Transform::from_scale(w as f32 / size.width(), h as f32 / size.height());
    resvg::render(&tree, t, &mut pixmap.as_mut());
    // tiny-skia stores premultiplied RGBA; PNG wants straight alpha.
    let mut px = pixmap.take();
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    px
}

fn encode_png(rgba: &[u8], w: u32, h: u32) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut buf, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::High);
        enc.write_header().unwrap().write_image_data(rgba).unwrap();
    }
    buf
}

fn write_png(path: &Path, rgba: &[u8], w: u32, h: u32) {
    std::fs::write(path, encode_png(rgba, w, h)).unwrap();
}

/// An ICO file whose entries are PNG images (supported since Windows Vista).
fn ico(entries: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len() as u32;
    for (size, data) in entries {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 }; // 0 means 256
        out.extend_from_slice(&[dim, dim, 0, 0]); // width, height, palette, reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // colour planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in entries {
        out.extend_from_slice(data);
    }
    out
}
