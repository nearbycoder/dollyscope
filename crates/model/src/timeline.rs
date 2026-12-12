//! Maps output time (what the exported video shows) to source time (what was recorded), through
//! the trim, the cuts and the speed changes.

use crate::project::{Range, Timeline};

/// A stretch of source time that plays at one speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub src_start: f64,
    pub src_end: f64,
    pub speed: f64,
    pub out_start: f64,
}

impl Piece {
    pub fn out_len(&self) -> f64 {
        (self.src_end - self.src_start) / self.speed
    }
    pub fn out_end(&self) -> f64 {
        self.out_start + self.out_len()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditMap {
    pieces: Vec<Piece>,
    source_duration: f64,
}

impl EditMap {
    pub fn new(timeline: &Timeline, source_duration: f64) -> Self {
        let dur = if source_duration.is_finite() { source_duration.max(0.0) } else { 0.0 };
        let start = if timeline.trim_start.is_finite() { timeline.trim_start.clamp(0.0, dur) } else { 0.0 };
        let end = timeline.trim_end.filter(|t| t.is_finite()).unwrap_or(dur).clamp(start, dur);

        // Kept spans: [start, end] minus the union of cuts.
        let mut cuts: Vec<Range> = timeline.cuts.iter().copied().filter(|c| c.start.is_finite() && c.end.is_finite() && !c.is_empty()).collect();
        cuts.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut kept = Vec::with_capacity(cuts.len() + 1);
        let mut cursor = start;
        for c in cuts {
            if c.end <= cursor {
                continue;
            }
            if c.start >= end {
                break;
            }
            if c.start > cursor {
                kept.push((cursor, c.start.min(end)));
            }
            cursor = cursor.max(c.end);
        }
        if cursor < end {
            kept.push((cursor, end));
        }

        // Split each kept span at speed boundaries.
        let mut bounds: Vec<f64> =
            timeline.speed.iter().filter(|s| s.start.is_finite() && s.end.is_finite() && s.factor.is_finite()).flat_map(|s| [s.start, s.end]).collect();
        bounds.sort_by(f64::total_cmp);
        bounds.dedup();
        let speed_at =
            |t: f64| timeline.speed.iter().rev().find(|s| s.factor.is_finite() && t >= s.start && t < s.end).map(|s| s.factor.clamp(0.25, 16.0)).unwrap_or(1.0);
        let mut pieces: Vec<Piece> = Vec::with_capacity(kept.len() + bounds.len());
        let mut edges: Vec<f64> = Vec::with_capacity(bounds.len() + 2);
        let mut out = 0.0;
        for (a, b) in kept {
            edges.clear();
            edges.push(a);
            let lo = bounds.partition_point(|&t| t <= a);
            for &t in &bounds[lo..] {
                if t >= b {
                    break;
                }
                edges.push(t);
            }
            edges.push(b);
            for w in edges.windows(2) {
                let (s, e) = (w[0], w[1]);
                if e - s < 1e-9 {
                    continue;
                }
                let speed = speed_at((s + e) * 0.5);
                // Merge with the previous piece when it is contiguous at the same speed.
                if let Some(last) = pieces.last_mut()
                    && (last.src_end - s).abs() < 1e-9
                    && (last.speed - speed).abs() < 1e-12
                {
                    last.src_end = e;
                    out = last.out_end();
                    continue;
                }
                let p = Piece { src_start: s, src_end: e, speed, out_start: out };
                out = p.out_end();
                pieces.push(p);
            }
        }
        Self { pieces, source_duration: dur }
    }

    /// An identity map for a recording with no edits.
    pub fn identity(source_duration: f64) -> Self {
        Self::new(&Timeline::default(), source_duration)
    }

    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    pub fn source_duration(&self) -> f64 {
        self.source_duration
    }

    /// Length of the edited output in seconds.
    pub fn out_duration(&self) -> f64 {
        self.pieces.last().map_or(0.0, Piece::out_end)
    }

    fn piece_index_at_out(&self, t: f64) -> Option<usize> {
        if self.pieces.is_empty() {
            return None;
        }
        let i = self.pieces.partition_point(|p| p.out_start <= t);
        Some(i.saturating_sub(1))
    }

    /// The piece playing at output time `t` (clamped to the ends).
    pub fn piece_at_out(&self, t: f64) -> Option<&Piece> {
        self.piece_index_at_out(t).map(|i| &self.pieces[i])
    }

    /// Source time and playback speed at output time `t`, in a single lookup.
    pub fn out_to_src_and_speed(&self, t: f64) -> (f64, f64) {
        match self.piece_index_at_out(t) {
            None => (0.0, 1.0),
            Some(i) => {
                let p = &self.pieces[i];
                let local = (t - p.out_start).clamp(0.0, p.out_len());
                ((p.src_start + local * p.speed).min(p.src_end), p.speed)
            }
        }
    }

    /// Source time shown at output time `t`, clamped into the output's range.
    pub fn out_to_src(&self, t: f64) -> f64 {
        self.out_to_src_and_speed(t).0
    }

    /// Output time at which source time `t` plays, or None if it was cut or trimmed away.
    pub fn src_to_out(&self, t: f64) -> Option<f64> {
        let i = self.pieces.partition_point(|p| p.src_start <= t);
        let p = self.pieces.get(i.checked_sub(1)?)?;
        if t > p.src_end {
            return None;
        }
        Some(p.out_start + (t - p.src_start) / p.speed)
    }

    /// Output time for source time `t`, snapping cut or trimmed times to the nearest kept time.
    pub fn src_to_out_nearest(&self, t: f64) -> f64 {
        if self.pieces.is_empty() {
            return 0.0;
        }
        let i = self.pieces.partition_point(|p| p.src_start <= t);
        if i == 0 {
            return self.pieces[0].out_start;
        }
        let prev = &self.pieces[i - 1];
        if t <= prev.src_end {
            return prev.out_start + (t - prev.src_start) / prev.speed;
        }
        // `t` falls in a cut gap after `prev` (and possibly before `pieces[i]`).
        let d_prev = (t - prev.src_end).abs();
        if let Some(next) = self.pieces.get(i) {
            let d_next = (next.src_start - t).abs();
            if d_next < d_prev {
                return next.out_start;
            }
        }
        prev.out_end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::SpeedRange;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn identity_maps_one_to_one() {
        let m = EditMap::identity(10.0);
        assert!(close(m.out_duration(), 10.0));
        assert!(close(m.out_to_src(3.25), 3.25));
        assert_eq!(m.src_to_out(7.0), Some(7.0));
        assert!(close(m.out_to_src(99.0), 10.0), "clamped at the end");
    }

    #[test]
    fn trim_and_cuts_remove_time() {
        let tl = Timeline { trim_start: 1.0, trim_end: Some(9.0), cuts: vec![Range::new(3.0, 5.0)], speed: vec![] };
        let m = EditMap::new(&tl, 10.0);
        assert!(close(m.out_duration(), 6.0));
        assert!(close(m.out_to_src(0.0), 1.0));
        assert!(close(m.out_to_src(2.0), 3.0) || close(m.out_to_src(2.0), 5.0));
        assert!(close(m.out_to_src(2.5), 5.5));
        assert_eq!(m.src_to_out(4.0), None, "cut away");
        assert_eq!(m.src_to_out(0.5), None, "trimmed away");
        assert!(close(m.src_to_out(6.0).unwrap(), 3.0));
        assert!(close(m.src_to_out_nearest(4.9), 2.0));
    }

    #[test]
    fn speed_ranges_compress_output_time() {
        let tl = Timeline { speed: vec![SpeedRange { start: 2.0, end: 6.0, factor: 4.0 }], ..Default::default() };
        let m = EditMap::new(&tl, 10.0);
        // 2 s normal + 4 s at 4x (1 s) + 4 s normal.
        assert!(close(m.out_duration(), 7.0));
        assert!(close(m.out_to_src(2.5), 4.0));
        assert!(close(m.src_to_out(6.0).unwrap(), 3.0));
        assert_eq!(m.pieces().len(), 3);
        assert_eq!(m.piece_at_out(2.5).unwrap().speed, 4.0);
        assert_eq!(m.out_to_src_and_speed(2.5), (4.0, 4.0));
        assert!(close(m.src_to_out_nearest(-1.0), 0.0));
        assert!(close(m.src_to_out_nearest(99.0), 7.0));
    }

    #[test]
    fn overlapping_cuts_and_a_fully_cut_timeline() {
        let tl = Timeline { cuts: vec![Range::new(0.0, 6.0), Range::new(5.0, 10.0)], ..Default::default() };
        let m = EditMap::new(&tl, 10.0);
        assert!(close(m.out_duration(), 0.0));
        assert!(m.pieces().is_empty());
        assert_eq!(m.out_to_src(1.0), 0.0);
    }

    #[test]
    fn round_trips_every_kept_time() {
        let tl = Timeline {
            trim_start: 0.5,
            trim_end: Some(19.0),
            cuts: vec![Range::new(3.0, 4.0), Range::new(10.0, 12.5)],
            speed: vec![SpeedRange { start: 5.0, end: 9.0, factor: 2.0 }, SpeedRange { start: 13.0, end: 14.0, factor: 0.5 }],
        };
        let m = EditMap::new(&tl, 20.0);
        let mut t = 0.0;
        while t < m.out_duration() {
            let s = m.out_to_src(t);
            let back = m.src_to_out(s).expect("kept");
            assert!((back - t).abs() < 1e-6, "{t} -> {s} -> {back}");
            t += 0.037;
        }
    }
}
