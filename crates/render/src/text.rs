//! Text for keystroke chips and captions: Inter (OFL, bundled), rasterized with
//! fontdue into the atlas, laid out left to right with greedy wrapping.

use std::collections::HashMap;
use std::sync::Arc;

use fontdue::{Font, FontSettings};

use crate::atlas::{Atlas, Slot};

static INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");

const MAX_LAYOUT_CACHE: usize = 64;

pub struct Text {
    font: Font,
    atlas_gen: u64,
    glyphs: HashMap<(char, u32), (fontdue::Metrics, Option<Slot>)>,
    layouts: HashMap<(u32, u32), HashMap<String, Arc<Laid>>>,
    layout_count: usize,
}

/// A positioned glyph quad in output pixels.
#[derive(Debug, Clone, Copy)]
pub struct GlyphQuad {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub slot: Slot,
    pub line: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Laid {
    pub quads: Vec<GlyphQuad>,
    pub width: f32,
    pub height: f32,
    pub lines: usize,
}

impl Default for Text {
    fn default() -> Self {
        Self::new()
    }
}

impl Text {
    pub fn new() -> Self {
        let font = Font::from_bytes(INTER_SEMIBOLD, FontSettings { scale: 64.0, ..FontSettings::default() }).expect("bundled font");
        Self { font, atlas_gen: 0, glyphs: HashMap::new(), layouts: HashMap::new(), layout_count: 0 }
    }

    fn sync_atlas(&mut self, atlas: &Atlas) {
        let g = atlas.generation();
        if self.atlas_gen != g {
            self.atlas_gen = g;
            self.glyphs.clear();
            self.layouts.clear();
            self.layout_count = 0;
        }
    }

    fn glyph(&mut self, atlas: &mut Atlas, ch: char, size: f32, size_u: u32) -> (fontdue::Metrics, Option<Slot>) {
        if let Some(&cached) = self.glyphs.get(&(ch, size_u)) {
            return cached;
        }
        let metrics = self.font.metrics(ch, size);
        let entry = if metrics.width == 0 || metrics.height == 0 {
            (metrics, None)
        } else {
            let key = format!("g{}:{}", ch as u32, size_u);
            if let Some(slot) = atlas.get(&key) {
                (metrics, Some(slot))
            } else {
                let (m, coverage) = self.font.rasterize(ch, size);
                let mut rgba = vec![0u8; coverage.len() * 4];
                for (dst, &c) in rgba.chunks_exact_mut(4).zip(coverage.iter()) {
                    dst[0] = c;
                    dst[1] = c;
                    dst[2] = c;
                    dst[3] = c;
                }
                let slot = atlas.insert(&key, m.width as u32, m.height as u32, rgba);
                (m, slot)
            }
        };
        // Only cache when the glyph succeeded or has zero area (so a transient atlas-full miss can retry after clear).
        if entry.1.is_some() || entry.0.width == 0 || entry.0.height == 0 {
            self.glyphs.insert((ch, size_u), entry);
        }
        entry
    }

    fn advance(&mut self, ch: char, size: f32, size_u: u32) -> f32 {
        if let Some(&(m, _)) = self.glyphs.get(&(ch, size_u)) {
            return m.advance_width;
        }
        self.font.metrics(ch, size).advance_width
    }

    /// Lays out `s` at `px` size, wrapping at `max_width` (0 = no wrapping). Glyph positions are
    /// relative to the text block's top-left. Repeated calls with the same arguments hit an
    /// in-memory cache (captions and keystroke chips typically hold steady for dozens of frames).
    pub fn layout(&mut self, atlas: &mut Atlas, s: &str, px: f32, max_width: f32) -> Arc<Laid> {
        self.sync_atlas(atlas);
        let size = px.round().max(4.0);
        let size_u = size as u32;
        let max_w_u = if max_width > 0.0 { max_width.round() as u32 } else { 0 };
        if let Some(cached) = self.layouts.get(&(size_u, max_w_u)).and_then(|m| m.get(s)) {
            return Arc::clone(cached);
        }

        let line_h = (size * 1.25).round();
        let ascent = self.font.horizontal_line_metrics(size).map_or(size * 0.95, |m| m.ascent);
        // Greedy word wrap on advance widths. Collect slices into `s` when no wrapping is needed
        // or build wrapped line spans cleanly.
        let mut lines: Vec<&str> = Vec::new();
        if max_width <= 0.0 {
            lines.extend(s.split('\n'));
        } else {
            let sw = self.advance(' ', size, size_u);
            for para in s.split('\n') {
                let mut line_start = 0usize;
                let mut line_end = 0usize;
                let mut lw = 0.0f32;
                let mut offset = 0usize;
                for word in para.split(' ') {
                    let word_start = offset;
                    let word_end = word_start + word.len();
                    offset = word_end + 1;
                    let mut ww = 0.0f32;
                    for c in word.chars() {
                        ww += self.advance(c, size, size_u);
                    }
                    let line_non_empty = line_end > line_start;
                    if line_non_empty && lw + sw + ww > max_width {
                        lines.push(&para[line_start..line_end]);
                        line_start = word_start;
                        line_end = word_end;
                        lw = ww;
                    } else if line_non_empty {
                        line_end = word_end;
                        lw += sw + ww;
                    } else {
                        line_start = word_start;
                        line_end = word_end;
                        lw = ww;
                    }
                }
                lines.push(&para[line_start..line_end]);
            }
        }

        let mut out = Laid { quads: Vec::with_capacity(s.len()), width: 0.0, height: lines.len() as f32 * line_h, lines: lines.len() };
        let mut by_line: Vec<f32> = Vec::with_capacity(lines.len());
        for (i, line) in lines.iter().enumerate() {
            let mut x = 0.0f32;
            let baseline = i as f32 * line_h + ascent;
            for ch in line.chars() {
                let (m, slot) = self.glyph(atlas, ch, size, size_u);
                if let Some(slot) = slot {
                    out.quads.push(GlyphQuad {
                        x: (x + m.xmin as f32).round(),
                        y: (baseline - m.ymin as f32 - m.height as f32).round(),
                        w: m.width as f32,
                        h: m.height as f32,
                        slot,
                        line: i,
                    });
                }
                x += m.advance_width;
            }
            by_line.push(x);
            out.width = out.width.max(x);
        }
        // Centre each line within the block (captions and chips are centred).
        if lines.len() > 1 {
            for q in &mut out.quads {
                q.x += ((out.width - by_line[q.line]) * 0.5).round();
            }
        }

        let laid = Arc::new(out);
        if self.layout_count >= MAX_LAYOUT_CACHE {
            self.layouts.clear();
            self.layout_count = 0;
        }
        self.layouts.entry((size_u, max_w_u)).or_default().insert(s.to_string(), Arc::clone(&laid));
        self.layout_count += 1;
        laid
    }
}
