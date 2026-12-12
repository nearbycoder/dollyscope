//! Animated GIF writing tuned for screen content: each frame stores only the rectangle that
//! changed, unchanged pixels inside it are transparent, and every frame gets its own 255-colour
//! palette (flat UI colours survive; gradients band less than with one global palette).

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use crate::{MediaError, Result};

pub struct GifWriter {
    encoder: gif::Encoder<BufWriter<File>>,
    width: u16,
    height: u16,
    /// What viewers currently show (RGBA), to diff the next frame against.
    shown: Vec<u8>,
    /// Reusable cropped RGBA buffer for quantization.
    crop: Vec<u8>,
    first: bool,
    /// Frame delay in hundredths of a second, with the remainder carried so the average matches
    /// the requested fps.
    delay_carry: f64,
    fps: f64,
    /// Pending frame (written once its duration is known, so identical frames merge).
    pending: Option<gif::Frame<'static>>,
    pending_delay: u16,
    speed: i32,
}

/// Per-channel difference below which a pixel counts as unchanged.
const SAME: i16 = 6;

impl GifWriter {
    pub fn create(path: &Path, width: u32, height: u32, fps: f64) -> Result<Self> {
        if width == 0 || height == 0 || width > 65535 || height > 65535 {
            return Err(MediaError::Other("GIF size out of range".into()));
        }
        let file = BufWriter::with_capacity(64 * 1024, File::create(path)?);
        let mut encoder = gif::Encoder::new(file, width as u16, height as u16, &[]).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        encoder.set_repeat(gif::Repeat::Infinite).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        Ok(Self {
            encoder,
            width: width as u16,
            height: height as u16,
            shown: vec![0; (width * height * 4) as usize],
            crop: Vec::new(),
            first: true,
            delay_carry: 0.0,
            fps: fps.clamp(1.0, 50.0),
            pending: None,
            pending_delay: 0,
            speed: 10,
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
            // Nothing changed: extend the previous frame's duration.
            self.pending_delay = self.pending_delay.saturating_add(delay as u16);
            return Ok(());
        };
        let crop_bytes = cw * ch * 4;
        self.crop.clear();
        self.crop.reserve(crop_bytes);
        let row_bytes = w * 4;
        let crop_row_bytes = cw * 4;
        let x0_bytes = x0 * 4;
        if self.first {
            for y in y0..y0 + ch {
                let src = &rgba[y * row_bytes + x0_bytes..y * row_bytes + x0_bytes + crop_row_bytes];
                for px in src.chunks_exact(4) {
                    self.crop.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        } else {
            for y in y0..y0 + ch {
                let base = y * row_bytes + x0_bytes;
                let src = &rgba[base..base + crop_row_bytes];
                let prev = &self.shown[base..base + crop_row_bytes];
                for (px, sh) in src.chunks_exact(4).zip(prev.chunks_exact(4)) {
                    if same(px, sh) {
                        self.crop.extend_from_slice(&[0, 0, 0, 0]);
                    } else {
                        self.crop.extend_from_slice(&[px[0], px[1], px[2], 255]);
                    }
                }
            }
        }
        let mut frame = gif::Frame::from_rgba_speed(cw as u16, ch as u16, &mut self.crop, self.speed);
        frame.left = x0 as u16;
        frame.top = y0 as u16;
        frame.dispose = gif::DisposalMethod::Keep;
        // What will be shown: the quantized frame, so diffs don't drift.
        let palette = frame.palette.as_deref().unwrap_or(&[]);
        let transparent = frame.transparent;
        for (dy, row_buf) in frame.buffer.chunks_exact(cw).enumerate() {
            let dst_row = &mut self.shown[(y0 + dy) * row_bytes + x0_bytes..];
            for (dx, &idx) in row_buf.iter().enumerate() {
                if Some(idx) == transparent {
                    continue;
                }
                let p = idx as usize * 3;
                if p + 2 < palette.len() {
                    let i = dx * 4;
                    dst_row[i..i + 4].copy_from_slice(&[palette[p], palette[p + 1], palette[p + 2], 255]);
                }
            }
        }
        self.flush_pending()?;
        self.pending = Some(frame);
        self.pending_delay = delay as u16;
        self.first = false;
        Ok(())
    }

    fn flush_pending(&mut self) -> Result<()> {
        if let Some(mut f) = self.pending.take() {
            f.delay = self.pending_delay.max(2);
            self.encoder.write_frame(&f).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        }
        Ok(())
    }

    fn changed_rect(&self, rgba: &[u8]) -> Option<(usize, usize, usize, usize)> {
        let (w, h) = (self.width as usize, self.height as usize);
        let row_bytes = w * 4;
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for y in 0..h {
            let start = y * row_bytes;
            let r_row = &rgba[start..start + row_bytes];
            let s_row = &self.shown[start..start + row_bytes];
            // SIMD memcmp fast-path skips completely unchanged rows immediately.
            if r_row == s_row {
                continue;
            }
            let Some(first_x) = r_row.chunks_exact(4).zip(s_row.chunks_exact(4)).position(|(a, b)| !same(a, b)) else {
                continue;
            };
            y0 = y0.min(y);
            y1 = y;
            x0 = x0.min(first_x);
            x1 = x1.max(first_x);
            // Scan from the right only past the current rightmost bound.
            for x in (x1 + 1..w).rev() {
                let i = x * 4;
                if !same(&r_row[i..i + 4], &s_row[i..i + 4]) {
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
        use std::io::Write;
        file.flush()?;
        Ok(())
    }
}

#[inline(always)]
fn same(a: &[u8], b: &[u8]) -> bool {
    (a[0] as i16 - b[0] as i16).abs() < SAME && (a[1] as i16 - b[1] as i16).abs() < SAME && (a[2] as i16 - b[2] as i16).abs() < SAME
}
