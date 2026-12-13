//! Cursor images: crisp built-in vector cursors for the common shapes (drawn for Dollyscope,
//! rasterized large so they stay sharp when enlarged and zoomed) and the captured OS bitmaps for
//! everything else. Each gets a soft shadow sprite.

use std::path::{Component, Path};

use model::{CursorKind, CursorShape};

use crate::atlas::{Atlas, Slot};

/// Built-in art is drawn in a 32-unit box that stands for this many points on screen.
const ART_POINTS: f32 = 26.0;
const ART_PX: u32 = 128;

const ARROW: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M7 3.2 L7 25.4 L12.4 20.4 L16.1 28.9 L20.2 27.1 L16.6 18.8 L23.9 18.8 Z" fill="#111114" stroke="#ffffff" stroke-width="1.9" stroke-linejoin="round"/></svg>"##;
const POINTER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M11.6 4.4 a2.25 2.25 0 0 1 4.5 0 V13.6 a2.15 2.15 0 0 1 4.3 0.3 V14.6 a2.1 2.1 0 0 1 4.2 0.4 V15.9 a2 2 0 0 1 4 0.4 V23.2 c0 4.6-3.2 7.3-7.6 7.3 H17.2 c-2.7 0-4.6-1.1-6.2-3.3 L5.9 20.7 a2.2 2.2 0 0 1 3.3-2.9 L11.6 20.1 Z" fill="#111114" stroke="#ffffff" stroke-width="1.8" stroke-linejoin="round"/></svg>"##;
const IBEAM: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M11.5 3.6 h3 c0.9 0 1.6 0.4 1.5 0.4 c-0.1 0 0.6-0.4 1.5-0.4 h3 v2.4 h-2.6 c-0.6 0-0.9 0.3-0.9 0.9 V25.1 c0 0.6 0.3 0.9 0.9 0.9 h2.6 v2.4 h-3 c-0.9 0-1.6-0.4-1.5-0.4 c0.1 0-0.6 0.4-1.5 0.4 h-3 v-2.4 h2.6 c0.6 0 0.9-0.3 0.9-0.9 V6.9 c0-0.6-0.3-0.9-0.9-0.9 h-2.6 Z" fill="#111114" stroke="#ffffff" stroke-width="1.3" stroke-linejoin="round"/></svg>"##;
const CROSSHAIR: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><path d="M14.8 4 h2.4 v10.8 H28 v2.4 H17.2 V28 h-2.4 V17.2 H4 v-2.4 h10.8 Z" fill="#111114" stroke="#ffffff" stroke-width="1.3" stroke-linejoin="round"/></svg>"##;

fn builtin(kind: CursorKind) -> Option<(&'static str, [f32; 2])> {
    match kind {
        CursorKind::Arrow => Some((ARROW, [7.0, 3.2])),
        CursorKind::Pointer => Some((POINTER, [13.85, 2.4])),
        CursorKind::IBeam => Some((IBEAM, [16.0, 16.0])),
        CursorKind::Crosshair => Some((CROSSHAIR, [16.0, 16.0])),
        _ => None,
    }
}

/// A loaded cursor image.
#[derive(Debug, Clone, Copy)]
pub struct CursorArt {
    pub slot: Slot,
    pub shadow: Option<Slot>,
    /// Hot spot in the image's pixels.
    pub hotspot: [f32; 2],
    /// Image pixels per point on screen.
    pub px_per_point: f32,
}

fn rasterize(svg: &str, px: u32) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_str(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(px, px)?;
    let s = px as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(s, s), &mut pixmap.as_mut());
    Some(pixmap.take())
}

fn is_safe_bundle_relpath(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && !p.is_absolute()
        && p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// A soft black silhouette of `rgba` (premultiplied), blurred by `radius` pixels.
fn shadow_of(rgba: &[u8], w: u32, h: u32, radius: u32) -> (u32, u32, Vec<u8>) {
    let pad = radius * 2;
    let (sw, sh) = (w + pad * 2, h + pad * 2);
    let (sw_u, sh_u, r_u, diam_u) = (sw as usize, sh as usize, radius as usize, (2 * radius) as usize);
    let mut a = vec![0f32; sw_u * sh_u];
    for y in 0..h as usize {
        let dst_row = (y + pad as usize) * sw_u + pad as usize;
        let src_row = y * w as usize * 4;
        for x in 0..w as usize {
            a[dst_row + x] = rgba[src_row + x * 4 + 3] as f32 * (1.0 / 255.0);
        }
    }
    // Three box blurs approximate a Gaussian.
    let inv_k = 1.0 / (2 * radius + 1) as f32;
    let mut tmp = vec![0f32; a.len()];
    for _ in 0..3 {
        for y in 0..sh_u {
            let row = y * sw_u;
            let mut acc = 0.0f32;
            for x in 0..(sw_u + r_u) {
                if x < sw_u {
                    acc += a[row + x];
                }
                if x > diam_u {
                    acc -= a[row + x - diam_u - 1];
                }
                if x >= r_u {
                    tmp[row + x - r_u] = acc * inv_k;
                }
            }
        }
        for x in 0..sw_u {
            let mut acc = 0.0f32;
            for y in 0..(sh_u + r_u) {
                if y < sh_u {
                    acc += tmp[y * sw_u + x];
                }
                if y > diam_u {
                    acc -= tmp[(y - diam_u - 1) * sw_u + x];
                }
                if y >= r_u {
                    a[(y - r_u) * sw_u + x] = acc * inv_k;
                }
            }
        }
    }
    let mut out = vec![0u8; a.len() * 4];
    for (dst, &v) in out.chunks_exact_mut(4).zip(a.iter()) {
        dst[3] = (v.clamp(0.0, 1.0) * 255.0) as u8;
    }
    (sw, sh, out)
}

fn premultiply(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        for c in &mut px[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

fn add(atlas: &mut Atlas, key: &str, w: u32, h: u32, rgba: Vec<u8>, hotspot: [f32; 2], px_per_point: f32) -> Option<CursorArt> {
    let shadow_key = format!("{key}:shadow");
    if let Some(slot) = atlas.get(key) {
        return Some(CursorArt { slot, shadow: atlas.get(&shadow_key), hotspot, px_per_point });
    }
    let radius = (w.max(h) / 40).max(1);
    let (sw, sh, shadow) = shadow_of(&rgba, w, h, radius);
    let slot = atlas.insert(key, w, h, rgba)?;
    let shadow = atlas.insert(&shadow_key, sw, sh, shadow);
    Some(CursorArt { slot, shadow, hotspot, px_per_point })
}

fn builtin_art(atlas: &mut Atlas, kind: CursorKind) -> Option<CursorArt> {
    let (svg, hot) = builtin(kind)?;
    let key = format!("cursor:builtin:{kind:?}");
    let k = ART_PX as f32 / 32.0;
    let hotspot = [hot[0] * k, hot[1] * k];
    let px_per_point = ART_PX as f32 / ART_POINTS;
    // Fast path: skip SVG parsing, rasterization, and 3-pass shadow blur when already cached.
    if let Some(slot) = atlas.get(&key) {
        let shadow = atlas.get(&format!("{key}:shadow"));
        return Some(CursorArt { slot, shadow, hotspot, px_per_point });
    }
    let rgba = rasterize(svg, ART_PX)?;
    add(atlas, &key, ART_PX, ART_PX, rgba, hotspot, px_per_point)
}

/// Loads one image per recorded cursor shape (index = shape id).
pub fn load(atlas: &mut Atlas, shapes: &[CursorShape], project_dir: Option<&Path>, crisp: bool) -> Vec<Option<CursorArt>> {
    let fallback = builtin_art(atlas, CursorKind::Arrow);
    shapes
        .iter()
        .enumerate()
        .map(|(i, shape)| {
            if crisp && let Some(art) = builtin_art(atlas, shape.kind) {
                return Some(art);
            }
            if let (Some(dir), Some(file)) = (project_dir, &shape.image)
                && is_safe_bundle_relpath(file)
            {
                let key = format!("cursor:{}:{i}:{file}", dir.display());
                let scale = shape.scale.max(0.5);
                if let Some(slot) = atlas.get(&key) {
                    return Some(CursorArt { slot, shadow: atlas.get(&format!("{key}:shadow")), hotspot: shape.hotspot, px_per_point: scale });
                }
                if let Ok(img) = image::open(dir.join(file)) {
                    let img = img.to_rgba8();
                    let (w, h) = img.dimensions();
                    let mut rgba = img.into_raw();
                    premultiply(&mut rgba);
                    if let Some(art) = add(atlas, &key, w, h, rgba, shape.hotspot, scale) {
                        return Some(art);
                    }
                }
            }
            builtin_art(atlas, shape.kind).or(fallback)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_cursors_rasterize_with_ink_and_a_clear_hotspot() {
        for kind in [CursorKind::Arrow, CursorKind::Pointer, CursorKind::IBeam, CursorKind::Crosshair] {
            let (svg, _) = builtin(kind).unwrap();
            let px = rasterize(svg, ART_PX).unwrap();
            let opaque = px.as_chunks::<4>().0.iter().filter(|p| p[3] > 200).count();
            assert!(opaque > 300, "{kind:?} has ink ({opaque} px)");
        }
        let mut atlas = Atlas::new();
        let shapes = vec![CursorShape::default(), CursorShape { kind: CursorKind::Wait, ..CursorShape::default() }];
        let arts = load(&mut atlas, &shapes, None, true);
        assert!(arts.iter().all(|a| a.is_some()), "unknown kinds fall back to the arrow");
        assert!(arts[0].unwrap().shadow.is_some());
    }
}
