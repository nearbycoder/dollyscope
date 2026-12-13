//! Animated GIF writing tuned for screen content: each frame stores only the rectangle that
//! changed, unchanged pixels inside it are mapped to a dedicated transparent index (zero palette
//! collision with dark pixels), and each frame gets its own 255-colour palette via an exact
//! fast-path for flat UI diffs or a fast 5-5-5 weighted median-cut quantizer with optional light
//! ordered dithering.

use std::borrow::Cow;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::{MediaError, Result};

const BINS: usize = 32 * 32 * 32;
const TRANSPARENT_IDX: u8 = 255;

#[derive(Clone, Copy, Default)]
struct HistBin {
    count: u32,
    r: u32,
    g: u32,
    b: u32,
}

#[derive(Clone, Copy)]
struct ColorBox {
    start: usize,
    len: usize,
    count: u64,
    r_min: u8,
    r_max: u8,
    g_min: u8,
    g_max: u8,
    b_min: u8,
    b_max: u8,
}

impl ColorBox {
    fn from_slice(used: &[u16], start: usize, len: usize, bins: &[HistBin]) -> Self {
        let (mut r_min, mut g_min, mut b_min) = (31u8, 31u8, 31u8);
        let (mut r_max, mut g_max, mut b_max) = (0u8, 0u8, 0u8);
        let mut count = 0u64;
        for &idx in &used[start..start + len] {
            let r = (idx >> 10) as u8;
            let g = ((idx >> 5) & 31) as u8;
            let b = (idx & 31) as u8;
            r_min = r_min.min(r);
            r_max = r_max.max(r);
            g_min = g_min.min(g);
            g_max = g_max.max(g);
            b_min = b_min.min(b);
            b_max = b_max.max(b);
            count += bins[idx as usize].count as u64;
        }
        Self { start, len, count, r_min, r_max, g_min, g_max, b_min, b_max }
    }

    fn score(&self) -> u64 {
        if self.len <= 1 {
            return 0;
        }
        let dr = (self.r_max - self.r_min) as u64 * 2;
        let dg = (self.g_max - self.g_min) as u64 * 4;
        let db = (self.b_max - self.b_min) as u64 * 3;
        let span = dr.max(dg).max(db);
        if span == 0 { 0 } else { self.count.saturating_mul(span) }
    }

    fn longest_axis(&self) -> u8 {
        let dr = (self.r_max - self.r_min) as u32 * 2;
        let dg = (self.g_max - self.g_min) as u32 * 4;
        let db = (self.b_max - self.b_min) as u32 * 3;
        if dg >= dr && dg >= db {
            1
        } else if dr >= db {
            0
        } else {
            2
        }
    }
}

pub struct GifWriter {
    encoder: gif::Encoder<BufWriter<File>>,
    width: u16,
    height: u16,
    /// What viewers currently show (RGBA), to diff the next frame against.
    shown: Vec<u8>,
    /// Reusable 5-5-5 RGB histogram bins (only touched entries cleared via `used_bins`).
    bins: Vec<HistBin>,
    used_bins: Vec<u16>,
    /// Generation-tagged 5-5-5 -> palette index LUT (O(1) reset between frames).
    lut_gen: Vec<u16>,
    lut_val: Vec<u8>,
    lut_epoch: u16,
    /// Recycled index buffer recovered from flushed frames to avoid per-frame allocations.
    spare_buf: Vec<u8>,
    first: bool,
    delay_carry: f64,
    fps: f64,
    tol: u8,
    dither: bool,
    /// Pending frame (written once its duration is known, so identical frames merge).
    pending: Option<gif::Frame<'static>>,
    pending_delay: u16,
}

impl GifWriter {
    pub fn create(path: &Path, width: u32, height: u32, fps: f64) -> Result<Self> {
        Self::create_with_quality(path, width, height, fps, 0.75)
    }

    pub fn create_with_quality(path: &Path, width: u32, height: u32, fps: f64, quality: f32) -> Result<Self> {
        if width == 0 || height == 0 || width > 65535 || height > 65535 {
            return Err(MediaError::Other("GIF size out of range".into()));
        }
        let q = quality.clamp(0.0, 1.0);
        let tol = ((1.0 - q) * 6.0 + 3.0).round() as u8;
        let file = BufWriter::with_capacity(64 * 1024, File::create(path)?);
        let mut encoder = gif::Encoder::new(file, width as u16, height as u16, &[]).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        encoder.set_repeat(gif::Repeat::Infinite).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        Ok(Self {
            encoder,
            width: width as u16,
            height: height as u16,
            shown: vec![0; (width * height * 4) as usize],
            bins: vec![HistBin::default(); BINS],
            used_bins: Vec::with_capacity(2048),
            lut_gen: vec![0; BINS],
            lut_val: vec![0; BINS],
            lut_epoch: 0,
            spare_buf: Vec::new(),
            first: true,
            delay_carry: 0.0,
            fps: fps.clamp(1.0, 50.0),
            tol,
            dither: q >= 0.45,
            pending: None,
            pending_delay: 0,
        })
    }

    /// Adds one RGBA frame (`width × height × 4` bytes, opaque).
    pub fn push(&mut self, rgba: &[u8]) -> Result<()> {
        let (w, h) = (self.width as usize, self.height as usize);
        if rgba.len() < w * h * 4 {
            return Err(MediaError::Other("GIF frame too small".into()));
        }
        // Delay for this frame in centiseconds, carrying the rounding error forward.
        let exact = 100.0 / self.fps + self.delay_carry;
        let delay = exact.round().max(2.0);
        self.delay_carry = exact - delay;

        let changed = if self.first { Some((0, 0, w, h)) } else { self.changed_rect(rgba) };
        let Some((x0, y0, cw, ch)) = changed else {
            self.pending_delay = self.pending_delay.saturating_add(delay as u16);
            return Ok(());
        };

        let frame = self.encode_crop(rgba, x0, y0, cw, ch);
        self.flush_pending()?;
        self.pending = Some(frame);
        self.pending_delay = delay as u16;
        self.first = false;
        Ok(())
    }

    fn encode_crop(&mut self, rgba: &[u8], x0: usize, y0: usize, cw: usize, ch: usize) -> gif::Frame<'static> {
        let w = self.width as usize;
        let row_bytes = w * 4;
        let crop_row_bytes = cw * 4;
        let x0_bytes = x0 * 4;
        let is_first = self.first;
        let tol = self.tol;
        let max_colors: usize = if is_first { 256 } else { 255 };

        // Fast exact-palette probe: if the changed region contains <= max_colors unique RGB colours
        // (common for cursor moves, UI chrome, typing), emit an exact lossless palette in O(N).
        let mut exact_keys = [0u32; 512];
        let mut exact_vals = [0u8; 512];
        let mut exact_pal: Vec<[u8; 3]> = Vec::with_capacity(max_colors);
        let mut exact_ok = true;
        let mut has_transparent = false;

        'probe: for y in y0..y0 + ch {
            let base = y * row_bytes + x0_bytes;
            let src = &rgba[base..base + crop_row_bytes];
            if is_first {
                for px in src.chunks_exact(4) {
                    let key = 0xFF00_0000 | ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32;
                    if !insert_exact(&mut exact_keys, &mut exact_vals, &mut exact_pal, max_colors, key, [px[0], px[1], px[2]]) {
                        exact_ok = false;
                        break 'probe;
                    }
                }
            } else {
                let prev = &self.shown[base..base + crop_row_bytes];
                for (px, sh) in src.chunks_exact(4).zip(prev.chunks_exact(4)) {
                    if same(px, sh, tol) {
                        has_transparent = true;
                        continue;
                    }
                    let key = 0xFF00_0000 | ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32;
                    if !insert_exact(&mut exact_keys, &mut exact_vals, &mut exact_pal, max_colors, key, [px[0], px[1], px[2]]) {
                        exact_ok = false;
                        break 'probe;
                    }
                }
            }
        }

        let mut indices = std::mem::take(&mut self.spare_buf);
        indices.clear();
        indices.resize(cw * ch, TRANSPARENT_IDX);

        let (palette, transparent) = if exact_ok {
            let transparent = (!is_first && has_transparent).then_some(TRANSPARENT_IDX);
            let mut pal_bytes = Vec::with_capacity(if transparent.is_some() { 256 * 3 } else { exact_pal.len().max(2) * 3 });
            for c in &exact_pal {
                pal_bytes.extend_from_slice(c);
            }
            if transparent.is_some() {
                pal_bytes.resize(256 * 3, 0);
            } else if pal_bytes.len() < 6 {
                pal_bytes.resize(6, 0);
            }
            for dy in 0..ch {
                let base = (y0 + dy) * row_bytes + x0_bytes;
                let src = &rgba[base..base + crop_row_bytes];
                let shown = &mut self.shown[base..base + crop_row_bytes];
                let out_row = &mut indices[dy * cw..(dy + 1) * cw];
                if is_first {
                    for ((dst, px), sh) in out_row.iter_mut().zip(src.chunks_exact(4)).zip(shown.chunks_exact_mut(4)) {
                        let key = 0xFF00_0000 | ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32;
                        let idx = lookup_exact(&exact_keys, &exact_vals, key);
                        *dst = idx;
                        let c = exact_pal[idx as usize];
                        sh.copy_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                } else {
                    for ((dst, px), sh) in out_row.iter_mut().zip(src.chunks_exact(4)).zip(shown.chunks_exact_mut(4)) {
                        if same(px, sh, tol) {
                            *dst = TRANSPARENT_IDX;
                            continue;
                        }
                        let key = 0xFF00_0000 | ((px[0] as u32) << 16) | ((px[1] as u32) << 8) | px[2] as u32;
                        let idx = lookup_exact(&exact_keys, &exact_vals, key);
                        *dst = idx;
                        let c = exact_pal[idx as usize];
                        sh.copy_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                }
            }
            (pal_bytes, transparent)
        } else {
            // 5-5-5 weighted median-cut over opaque changed pixels only (transparent pixels are
            // never fed into the quantizer and always map directly to index 255).
            for &idx in &self.used_bins {
                self.bins[idx as usize] = HistBin::default();
            }
            self.used_bins.clear();
            has_transparent = false;
            for y in y0..y0 + ch {
                let base = y * row_bytes + x0_bytes;
                let src = &rgba[base..base + crop_row_bytes];
                if is_first {
                    for px in src.chunks_exact(4) {
                        let k = rgb555(px[0], px[1], px[2]);
                        let bin = &mut self.bins[k];
                        if bin.count == 0 {
                            self.used_bins.push(k as u16);
                        }
                        bin.count = bin.count.saturating_add(1);
                        bin.r = bin.r.saturating_add(px[0] as u32);
                        bin.g = bin.g.saturating_add(px[1] as u32);
                        bin.b = bin.b.saturating_add(px[2] as u32);
                    }
                } else {
                    let prev = &self.shown[base..base + crop_row_bytes];
                    for (px, sh) in src.chunks_exact(4).zip(prev.chunks_exact(4)) {
                        if same(px, sh, tol) {
                            has_transparent = true;
                            continue;
                        }
                        let k = rgb555(px[0], px[1], px[2]);
                        let bin = &mut self.bins[k];
                        if bin.count == 0 {
                            self.used_bins.push(k as u16);
                        }
                        bin.count = bin.count.saturating_add(1);
                        bin.r = bin.r.saturating_add(px[0] as u32);
                        bin.g = bin.g.saturating_add(px[1] as u32);
                        bin.b = bin.b.saturating_add(px[2] as u32);
                    }
                }
            }

            let centroids = median_cut(&mut self.used_bins, &self.bins, max_colors);
            let transparent = (!is_first && has_transparent).then_some(TRANSPARENT_IDX);
            let mut pal_bytes = Vec::with_capacity(if transparent.is_some() { 256 * 3 } else { centroids.len().max(2) * 3 });
            for c in &centroids {
                pal_bytes.extend_from_slice(c);
            }
            if transparent.is_some() {
                pal_bytes.resize(256 * 3, 0);
            } else if pal_bytes.len() < 6 {
                pal_bytes.resize(6, 0);
            }

            // Advance LUT epoch so lookups reset in O(1).
            self.lut_epoch = self.lut_epoch.wrapping_add(1);
            if self.lut_epoch == 0 {
                self.lut_gen.fill(0);
                self.lut_epoch = 1;
            }
            let epoch = self.lut_epoch;
            let dither = self.dither;
            // Subtle 2x2 Bayer matrix keeps gradients smooth without temporal flicker.
            const BAYER: [[i16; 2]; 2] = [[-3, 3], [1, -1]];

            for dy in 0..ch {
                let base = (y0 + dy) * row_bytes + x0_bytes;
                let src = &rgba[base..base + crop_row_bytes];
                let shown = &mut self.shown[base..base + crop_row_bytes];
                let out_row = &mut indices[dy * cw..(dy + 1) * cw];
                let b_row = BAYER[(y0 + dy) & 1];
                for (dx, ((dst, px), sh)) in out_row.iter_mut().zip(src.chunks_exact(4)).zip(shown.chunks_exact_mut(4)).enumerate() {
                    if !is_first && same(px, sh, tol) {
                        *dst = TRANSPARENT_IDX;
                        continue;
                    }
                    let (r, g, b) = if dither {
                        let d = b_row[(x0 + dx) & 1];
                        ((px[0] as i16 + d).clamp(0, 255) as u8, (px[1] as i16 + d).clamp(0, 255) as u8, (px[2] as i16 + d).clamp(0, 255) as u8)
                    } else {
                        (px[0], px[1], px[2])
                    };
                    let k = rgb555(r, g, b);
                    let idx = if self.lut_gen[k] == epoch {
                        self.lut_val[k]
                    } else {
                        let best = nearest_color(&centroids, r, g, b);
                        self.lut_gen[k] = epoch;
                        self.lut_val[k] = best;
                        best
                    };
                    *dst = idx;
                    let c = centroids[idx as usize];
                    sh.copy_from_slice(&[c[0], c[1], c[2], 255]);
                }
            }
            (pal_bytes, transparent)
        };

        gif::Frame {
            delay: 0,
            dispose: gif::DisposalMethod::Keep,
            transparent,
            needs_user_input: false,
            top: y0 as u16,
            left: x0 as u16,
            width: cw as u16,
            height: ch as u16,
            interlaced: false,
            palette: Some(palette),
            buffer: Cow::Owned(indices),
        }
    }

    fn flush_pending(&mut self) -> Result<()> {
        if let Some(mut f) = self.pending.take() {
            f.delay = self.pending_delay.max(2);
            self.encoder.write_frame(&f).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
            if let Cow::Owned(buf) = f.buffer {
                self.spare_buf = buf;
            }
        }
        Ok(())
    }

    fn changed_rect(&self, rgba: &[u8]) -> Option<(usize, usize, usize, usize)> {
        let (w, h) = (self.width as usize, self.height as usize);
        let row_bytes = w * 4;
        let tol = self.tol;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for y in 0..h {
            let start = y * row_bytes;
            let r_row = &rgba[start..start + row_bytes];
            let s_row = &self.shown[start..start + row_bytes];
            if r_row == s_row {
                continue;
            }
            let Some(first_x) = r_row.chunks_exact(4).zip(s_row.chunks_exact(4)).position(|(a, b)| !same(a, b, tol)) else {
                continue;
            };
            y0 = y0.min(y);
            y1 = y;
            x0 = x0.min(first_x);
            x1 = x1.max(first_x);
            for x in (x1 + 1..w).rev() {
                let i = x * 4;
                if !same(&r_row[i..i + 4], &s_row[i..i + 4], tol) {
                    x1 = x;
                    break;
                }
            }
        }
        if x0 == usize::MAX { None } else { Some((x0, y0, x1 - x0 + 1, y1 - y0 + 1)) }
    }

    pub fn finish(mut self) -> Result<()> {
        self.flush_pending()?;
        let mut file = self.encoder.into_inner().map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        file.flush()?;
        Ok(())
    }
}

#[inline(always)]
fn same(a: &[u8], b: &[u8], tol: u8) -> bool {
    a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])).max(a[2].abs_diff(b[2])) < tol
}

#[inline(always)]
fn rgb555(r: u8, g: u8, b: u8) -> usize {
    (((r as usize) >> 3) << 10) | (((g as usize) >> 3) << 5) | ((b as usize) >> 3)
}

#[inline(always)]
fn exact_slot(key: u32) -> usize {
    (key.wrapping_mul(2_654_435_761) >> 23) as usize & 511
}

#[inline]
fn insert_exact(keys: &mut [u32; 512], vals: &mut [u8; 512], pal: &mut Vec<[u8; 3]>, max_colors: usize, key: u32, rgb: [u8; 3]) -> bool {
    let mut slot = exact_slot(key);
    loop {
        let cur = keys[slot];
        if cur == key {
            return true;
        }
        if cur == 0 {
            if pal.len() >= max_colors {
                return false;
            }
            let idx = pal.len() as u8;
            keys[slot] = key;
            vals[slot] = idx;
            pal.push(rgb);
            return true;
        }
        slot = (slot + 1) & 511;
    }
}

#[inline(always)]
fn lookup_exact(keys: &[u32; 512], vals: &[u8; 512], key: u32) -> u8 {
    let mut slot = exact_slot(key);
    loop {
        if keys[slot] == key {
            return vals[slot];
        }
        slot = (slot + 1) & 511;
    }
}

fn median_cut(used: &mut [u16], bins: &[HistBin], max_colors: usize) -> Vec<[u8; 3]> {
    if used.is_empty() {
        return vec![[0, 0, 0]];
    }
    let mut boxes = Vec::with_capacity(max_colors);
    boxes.push(ColorBox::from_slice(used, 0, used.len(), bins));
    while boxes.len() < max_colors {
        let Some((best_i, _)) = boxes.iter().enumerate().filter(|(_, b)| b.score() > 0).max_by_key(|(_, b)| b.score()) else {
            break;
        };
        let b = boxes.swap_remove(best_i);
        let axis = b.longest_axis();
        let slice = &mut used[b.start..b.start + b.len];
        slice.sort_unstable_by_key(|&idx| match axis {
            0 => idx >> 10,
            1 => (idx >> 5) & 31,
            _ => idx & 31,
        });
        let half = b.count / 2;
        let mut acc = 0u64;
        let mut split = 1usize;
        for (i, &idx) in slice.iter().enumerate() {
            acc += bins[idx as usize].count as u64;
            if acc >= half {
                split = (i + 1).clamp(1, b.len - 1);
                break;
            }
        }
        boxes.push(ColorBox::from_slice(used, b.start, split, bins));
        boxes.push(ColorBox::from_slice(used, b.start + split, b.len - split, bins));
    }
    boxes
        .into_iter()
        .map(|b| {
            let (mut tr, mut tg, mut tb, mut cnt) = (0u64, 0u64, 0u64, 0u64);
            for &idx in &used[b.start..b.start + b.len] {
                let bin = bins[idx as usize];
                tr += bin.r as u64;
                tg += bin.g as u64;
                tb += bin.b as u64;
                cnt += bin.count as u64;
            }
            let half = cnt / 2;
            [
                (tr + half).checked_div(cnt).unwrap_or(0) as u8,
                (tg + half).checked_div(cnt).unwrap_or(0) as u8,
                (tb + half).checked_div(cnt).unwrap_or(0) as u8,
            ]
        })
        .collect()
}

#[inline]
fn nearest_color(pal: &[[u8; 3]], r: u8, g: u8, b: u8) -> u8 {
    let (ri, gi, bi) = (r as i32, g as i32, b as i32);
    let mut best = 0u8;
    let mut best_d = i32::MAX;
    for (i, c) in pal.iter().enumerate() {
        let dr = ri - c[0] as i32;
        let dg = gi - c[1] as i32;
        let db = bi - c[2] as i32;
        // Perceptually weighted RGB distance (green > blue > red sensitivity).
        let d = 2 * dr * dr + 4 * dg * dg + 3 * db * db;
        if d < best_d {
            best_d = d;
            best = i as u8;
            if d == 0 {
                break;
            }
        }
    }
    best
}
