//! Finds where the picture changes: a coarse luma grid per sampled frame, diffed against the
//! previous one. Auto zoom uses the changed regions to aim at the text caret while typing and to
//! infer clicks where the desktop hides them (Wayland).

use model::ActivityRegion;

/// Grid resolution (cells across the longer side).
const GRID: usize = 96;
/// Mean luma change (0–255) for a cell to count as changed.
const THRESHOLD: f32 = 6.0;

pub struct ActivityAnalyzer {
    cols: usize,
    rows: usize,
    prev: Vec<f32>,
    cur: Vec<f32>,
    width: u32,
    height: u32,
    last_t: f64,
    interval: f64,
    pub regions: Vec<ActivityRegion>,
}

impl ActivityAnalyzer {
    /// `interval`: seconds between analysed frames.
    pub fn new(width: u32, height: u32, interval: f64) -> Self {
        let (cols, rows) = if width >= height {
            (GRID, ((GRID as f64 * height as f64 / width as f64).round() as usize).max(1))
        } else {
            (((GRID as f64 * width as f64 / height as f64).round() as usize).max(1), GRID)
        };
        Self { cols, rows, prev: Vec::new(), cur: vec![0.0; cols * rows], width, height, last_t: f64::NEG_INFINITY, interval, regions: Vec::new() }
    }

    /// Whether a frame at `t` should be analysed (keeps the cost to a few frames a second).
    pub fn wants(&self, t: f64) -> bool {
        t - self.last_t >= self.interval
    }

    /// Feeds a luma plane (or any 1-byte-per-pixel brightness plane) captured at `t` (seconds on
    /// the recording's clock).
    pub fn feed_luma(&mut self, t: f64, luma: &[u8], stride: usize) {
        self.feed_with(t, |x, y| luma.get(y * stride + x).copied().unwrap_or(0) as f32);
    }

    /// Feeds a BGRA frame.
    pub fn feed_bgra(&mut self, t: f64, bgra: &[u8], stride: usize) {
        self.feed_with(t, |x, y| {
            let i = y * stride + x * 4;
            match bgra.get(i..i + 3) {
                Some(p) => 0.114 * p[0] as f32 + 0.587 * p[1] as f32 + 0.299 * p[2] as f32,
                None => 0.0,
            }
        });
    }

    fn feed_with(&mut self, t: f64, sample: impl Fn(usize, usize) -> f32) {
        self.last_t = t;
        let (w, h) = (self.width as usize, self.height as usize);
        let (cw, ch) = (w as f32 / self.cols as f32, h as f32 / self.rows as f32);
        // 3×3 samples per cell is plenty for a change detector.
        for r in 0..self.rows {
            for c in 0..self.cols {
                let mut acc = 0.0;
                for j in 0..3 {
                    for i in 0..3 {
                        let x = ((c as f32 + (i as f32 + 0.5) / 3.0) * cw) as usize;
                        let y = ((r as f32 + (j as f32 + 0.5) / 3.0) * ch) as usize;
                        acc += sample(x.min(w - 1), y.min(h - 1));
                    }
                }
                self.cur[r * self.cols + c] = acc / 9.0;
            }
        }
        if self.prev.len() == self.cur.len() {
            let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
            let mut changed = 0usize;
            for r in 0..self.rows {
                for c in 0..self.cols {
                    let i = r * self.cols + c;
                    if (self.cur[i] - self.prev[i]).abs() > THRESHOLD {
                        changed += 1;
                        x0 = x0.min(c);
                        y0 = y0.min(r);
                        x1 = x1.max(c);
                        y1 = y1.max(r);
                    }
                }
            }
            if changed > 0 {
                self.regions.push(ActivityRegion {
                    t,
                    x: x0 as f32 * cw,
                    y: y0 as f32 * ch,
                    w: (x1 - x0 + 1) as f32 * cw,
                    h: (y1 - y0 + 1) as f32 * ch,
                    amount: changed as f32 / (self.cols * self.rows) as f32,
                });
            }
        }
        std::mem::swap(&mut self.prev, &mut self.cur);
        if self.cur.len() != self.prev.len() {
            self.cur = vec![0.0; self.prev.len()];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_the_region_that_changed() {
        let (w, h) = (960usize, 540usize);
        let mut a = ActivityAnalyzer::new(w as u32, h as u32, 0.1);
        let mut luma = vec![200u8; w * h];
        a.feed_luma(0.0, &luma, w);
        assert!(a.regions.is_empty());
        for y in 300..330 {
            for x in 600..700 {
                luma[y * w + x] = 20;
            }
        }
        assert!(a.wants(0.2));
        a.feed_luma(0.2, &luma, w);
        assert_eq!(a.regions.len(), 1);
        let r = a.regions[0];
        assert!(r.x <= 600.0 && r.x + r.w >= 700.0, "{r:?}");
        assert!(r.y <= 300.0 && r.y + r.h >= 330.0, "{r:?}");
        assert!(r.amount < 0.05);
        // No change, no region.
        a.feed_luma(0.4, &luma, w);
        assert_eq!(a.regions.len(), 1);
    }
}
