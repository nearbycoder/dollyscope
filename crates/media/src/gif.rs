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
        let file = BufWriter::new(File::create(path)?);
        let mut encoder = gif::Encoder::new(file, width as u16, height as u16, &[]).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        encoder.set_repeat(gif::Repeat::Infinite).map_err(|e| MediaError::Other(format!("gif: {e}")))?;
        Ok(Self {
            encoder,
            width: width as u16,
            height: height as u16,
            shown: vec![0; (width * height * 4) as usize],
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
        let mut crop = Vec::with_capacity(cw * ch * 4);
        for y in y0..y0 + ch {
            for x in x0..x0 + cw {
                let i = (y * w + x) * 4;
                let px = &rgba[i..i + 4];
                if !self.first && same(px, &self.shown[i..i + 4]) {
                    crop.extend_from_slice(&[0, 0, 0, 0]);
                } else {
                    crop.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        }
        let mut frame = gif::Frame::from_rgba_speed(cw as u16, ch as u16, &mut crop, self.speed);
        frame.left = x0 as u16;
        frame.top = y0 as u16;
        frame.dispose = gif::DisposalMethod::Keep;
        // What will be shown: the quantized frame, so diffs don't drift.
        let palette = frame.palette.clone().unwrap_or_default();
        let transparent = frame.transparent;
        for (k, &idx) in frame.buffer.iter().enumerate() {
            if Some(idx) == transparent {
                continue;
            }
            let (x, y) = (x0 + k % cw, y0 + k / cw);
            let i = (y * w + x) * 4;
            let p = idx as usize * 3;
            if p + 2 < palette.len() {
                self.shown[i..i + 4].copy_from_slice(&[palette[p], palette[p + 1], palette[p + 2], 255]);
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
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..h {
            let row = y * w * 4;
            for x in 0..w {
                let i = row + x * 4;
                if !same(&rgba[i..i + 4], &self.shown[i..i + 4]) {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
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

fn same(a: &[u8], b: &[u8]) -> bool {
    (a[0] as i16 - b[0] as i16).abs() < SAME && (a[1] as i16 - b[1] as i16).abs() < SAME && (a[2] as i16 - b[2] as i16).abs() < SAME
}
