//! Text for keystroke chips, captions and the watermark: Inter (OFL, bundled), rasterized with
//! fontdue into the atlas, laid out left to right with greedy wrapping.

use fontdue::{Font, FontSettings};

use crate::atlas::{Atlas, Slot};

static INTER_SEMIBOLD: &[u8] = include_bytes!("../../../assets/fonts/Inter-SemiBold.ttf");

pub struct Text {
    font: Font,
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
        Self { font }
    }

    fn glyph(&self, atlas: &mut Atlas, ch: char, px: f32) -> Option<(fontdue::Metrics, Option<Slot>)> {
        // Rasterize at whole pixel sizes so glyphs are reused across frames.
        let size = px.round().max(4.0);
        let key = format!("g{}:{}", ch as u32, size as u32);
        let metrics = self.font.metrics(ch, size);
        if metrics.width == 0 || metrics.height == 0 {
            return Some((metrics, None));
        }
        if let Some(slot) = atlas.get(&key) {
            return Some((metrics, Some(slot)));
        }
        let (m, coverage) = self.font.rasterize(ch, size);
        let mut rgba = Vec::with_capacity(coverage.len() * 4);
        for c in coverage {
            rgba.extend_from_slice(&[c, c, c, c]);
        }
        let slot = atlas.insert(&key, m.width as u32, m.height as u32, rgba);
        Some((m, slot))
    }

    /// Lays out `s` at `px` size, wrapping at `max_width` (0 = no wrapping). Glyph positions are
    /// relative to the text block's top-left.
    pub fn layout(&self, atlas: &mut Atlas, s: &str, px: f32, max_width: f32) -> Laid {
        let size = px.round().max(4.0);
        let line_h = (size * 1.25).round();
        let ascent = self.font.horizontal_line_metrics(size).map_or(size * 0.95, |m| m.ascent);
        // Greedy word wrap on advance widths.
        let advance = |c: char| self.font.metrics(c, size).advance_width;
        let mut lines: Vec<String> = Vec::new();
        for para in s.split('\n') {
            let mut line = String::new();
            let mut lw = 0.0;
            for word in para.split(' ') {
                let ww: f32 = word.chars().map(advance).sum();
                let sw = advance(' ');
                if max_width > 0.0 && !line.is_empty() && lw + sw + ww > max_width {
                    lines.push(std::mem::take(&mut line));
                    lw = 0.0;
                }
                if !line.is_empty() {
                    line.push(' ');
                    lw += sw;
                }
                line.push_str(word);
                lw += ww;
            }
            lines.push(line);
        }
        let mut out = Laid { lines: lines.len(), ..Laid::default() };
        for (i, line) in lines.iter().enumerate() {
            let mut x = 0.0f32;
            let baseline = i as f32 * line_h + ascent;
            for ch in line.chars() {
                let Some((m, slot)) = self.glyph(atlas, ch, size) else { continue };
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
            out.width = out.width.max(x);
        }
        out.height = lines.len() as f32 * line_h;
        // Centre each line within the block (captions and chips are centred).
        let mut by_line: Vec<f32> = Vec::with_capacity(lines.len());
        for line in &lines {
            by_line.push(line.chars().map(advance).sum());
        }
        for q in &mut out.quads {
            q.x += ((out.width - by_line[q.line]) * 0.5).round();
        }
        out
    }
}
