//! The drawn cursor: a spring-smoothed path, idle fade, press squash and click ripples. Everything
//! here is in source time and source pixels; the camera maps it onto the canvas.

use model::{CursorSettings, InputLog};

use crate::spring::{FixedStepSpring, Spring, SpringState, ease_out_cubic, smoothstep};

/// Rate the smoothed path is sampled at.
pub const CURSOR_RATE: f64 = 240.0;
/// Maximum simulated span (24 hours) so corrupt timestamps in `input.json` cannot OOM.
const MAX_SIM_SPAN: f64 = 24.0 * 3600.0;
/// How long a click ripple lasts.
pub const RIPPLE_SECS: f64 = 0.55;

#[derive(Debug, Clone, Default)]
enum TrackData {
    #[default]
    Empty,
    /// Smoothing = 0: interpolate raw cursor samples directly without 240 Hz resampling.
    Raw(Vec<(f64, [f32; 2])>),
    /// Interleaved `(x, y)` pairs sampled at [`CURSOR_RATE`] starting at `t0` (single cache line).
    Sampled { t0: f64, points: Vec<[f32; 2]> },
}

#[derive(Debug, Clone, Default)]
pub struct CursorTrack {
    data: TrackData,
    /// Times when the pointer moved or clicked, for the idle fade (thinned to ≥ 50 ms apart).
    activity: Vec<f64>,
}

/// The cursor as drawn at one instant.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorDraw {
    /// Position of the hot spot, in source pixels.
    pub x: f32,
    pub y: f32,
    pub opacity: f32,
    /// Press squash multiplier (1 at rest).
    pub press: f32,
    pub shape: u16,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ripple {
    pub x: f32,
    pub y: f32,
    /// 0 at the click, 1 when the ripple has faded.
    pub progress: f32,
}

impl Ripple {
    /// Radius as a fraction of the ripple's full size.
    pub fn radius(&self) -> f32 {
        ease_out_cubic(self.progress as f64) as f32
    }
    pub fn alpha(&self) -> f32 {
        let p = self.progress.clamp(0.0, 1.0);
        (1.0 - p) * (1.0 - p)
    }
}

/// Spring response for a smoothing amount (0 = raw pointer).
pub fn smoothing_response(smoothing: f32) -> f64 {
    0.32 * (smoothing.clamp(0.0, 1.0) as f64).powf(1.4)
}

impl CursorTrack {
    pub fn build(input: &InputLog, smoothing: f32) -> Self {
        let samples = &input.cursor;
        let Some(first) = samples.first() else { return Self::default() };
        let last = samples.last().unwrap();
        let t0 = first.t;
        let response = smoothing_response(smoothing);
        let data = if response <= 1e-6 {
            TrackData::Raw(samples.iter().map(|s| (s.t, [s.x, s.y])).collect())
        } else {
            let span = (last.t - t0).clamp(0.0, MAX_SIM_SPAN);
            let n = (span * CURSOR_RATE).ceil() as usize + 1;
            let dt = 1.0 / CURSOR_RATE;
            let mut points = Vec::with_capacity(n);
            let mut cursor_hint = 0usize;
            let fixed = FixedStepSpring::new(Spring::new(response, 1.0), dt);
            // A critically damped spring trails a steadily moving target by response/π; aim that far
            // ahead (the whole recording is known) so the glide doesn't lag the clicks.
            let lead = response / std::f64::consts::PI;
            let (mut sx, mut sy) = (SpringState::at(first.x as f64), SpringState::at(first.y as f64));
            for i in 0..n {
                let t = t0 + i as f64 * dt;
                let (tx, ty) = input.cursor_at_hint(t + lead, &mut cursor_hint).unwrap_or((first.x, first.y));
                if i == 0 {
                    sx = SpringState::at(tx as f64);
                    sy = SpringState::at(ty as f64);
                } else {
                    fixed.step_state(&mut sx, tx as f64);
                    fixed.step_state(&mut sy, ty as f64);
                }
                points.push([sx.x as f32, sy.x as f32]);
            }
            TrackData::Sampled { t0, points }
        };

        let mut activity = vec![t0];
        let mut prev = (first.x, first.y);
        for s in samples.iter().skip(1) {
            let moved = (s.x - prev.0).abs() + (s.y - prev.1).abs() > 1.5;
            if moved {
                prev = (s.x, s.y);
                if s.t - activity.last().copied().unwrap_or(f64::NEG_INFINITY) >= 0.05 {
                    activity.push(s.t);
                }
            }
        }
        if !input.clicks.is_empty() {
            activity.extend(input.clicks.iter().map(|c| c.t));
            activity.sort_by(f64::total_cmp);
            activity.dedup();
        }
        Self { data, activity }
    }

    pub fn is_empty(&self) -> bool {
        matches!(self.data, TrackData::Empty)
    }

    /// Smoothed hot-spot position at source time `t`.
    pub fn pos(&self, t: f64) -> Option<(f32, f32)> {
        match &self.data {
            TrackData::Empty => None,
            TrackData::Raw(pts) => {
                if pts.is_empty() {
                    return None;
                }
                let i = pts.partition_point(|&(pt, _)| pt <= t);
                if i == 0 {
                    let p = pts[0].1;
                    return Some((p[0], p[1]));
                }
                if i >= pts.len() {
                    let p = pts[pts.len() - 1].1;
                    return Some((p[0], p[1]));
                }
                let (t0, p0) = pts[i - 1];
                let (t1, p1) = pts[i];
                let dt = t1 - t0;
                if dt <= 1e-9 {
                    return Some((p1[0], p1[1]));
                }
                let k = ((t - t0) / dt).clamp(0.0, 1.0) as f32;
                Some((p0[0] + (p1[0] - p0[0]) * k, p0[1] + (p1[1] - p0[1]) * k))
            }
            TrackData::Sampled { t0, points } => {
                if points.is_empty() {
                    return None;
                }
                let f = ((t - *t0) * CURSOR_RATE).max(0.0);
                let i = (f.floor() as usize).min(points.len() - 1);
                let j = (i + 1).min(points.len() - 1);
                let k = (f - i as f64).clamp(0.0, 1.0) as f32;
                let (a, b) = (points[i], points[j]);
                Some((a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k))
            }
        }
    }

    /// Opacity from the idle fade: 1 while the pointer is in use, fading out after `idle` seconds
    /// of stillness and back in over 0.15 s when it moves again.
    pub fn idle_opacity(&self, t: f64, idle: f64) -> f32 {
        if self.activity.is_empty() {
            return 1.0;
        }
        let i = self.activity.partition_point(|&a| a <= t);
        if i == 0 {
            return 1.0;
        }
        let last = self.activity[i - 1];
        let elapsed = t - last;
        let mut o = 1.0 - smoothstep(idle, idle + 0.35, elapsed);
        let prev_gap = if i >= 2 { last - self.activity[i - 2] } else { 0.0 };
        if prev_gap > idle {
            o *= smoothstep(0.0, 0.15, elapsed);
        }
        o as f32
    }
}

/// Press squash for the primary button at `t`: dips to 0.84 while held.
pub fn press_scale(input: &InputLog, t: f64) -> f32 {
    let i = input.clicks.partition_point(|c| c.t <= t + 0.05);
    let mut env: f64 = 0.0;
    for c in input.clicks[..i].iter().rev().take(4) {
        if c.button != 0 {
            continue;
        }
        let up = c.up.unwrap_or(c.t + 0.12).max(c.t + 0.06);
        let e = smoothstep(c.t - 0.03, c.t + 0.05, t) * (1.0 - smoothstep(up, up + 0.2, t));
        env = env.max(e);
    }
    (1.0 - 0.16 * env) as f32
}

/// Ripples alive at `t`.
pub fn ripples(input: &InputLog, t: f64) -> impl Iterator<Item = Ripple> + '_ {
    let end = input.clicks.partition_point(|c| c.t <= t);
    let start = input.clicks[..end].partition_point(|c| c.t < t - RIPPLE_SECS);
    input.clicks[start..end].iter().map(move |c| Ripple { x: c.x, y: c.y, progress: ((t - c.t) / RIPPLE_SECS) as f32 })
}

/// The cursor at source time `t`, or None when it shouldn't be drawn.
pub fn cursor_at(track: &CursorTrack, input: &InputLog, settings: &CursorSettings, t: f64) -> Option<CursorDraw> {
    if !settings.show {
        return None;
    }
    let (x, y) = track.pos(t)?;
    let opacity = if settings.hide_when_idle { track.idle_opacity(t, settings.idle_seconds as f64) } else { 1.0 };
    if opacity <= 0.001 {
        return None;
    }
    Some(CursorDraw { x, y, opacity, press: press_scale(input, t), shape: input.shape_at(t) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Click, CursorSample};

    fn line(n: usize, dt: f64, speed: f32) -> InputLog {
        let cursor = (0..n).map(|i| CursorSample { t: i as f64 * dt, x: i as f32 * speed, y: 100.0, shape: 0 }).collect();
        let mut log = InputLog { cursor, ..Default::default() };
        log.normalize();
        log
    }

    #[test]
    fn raw_mode_matches_the_pointer() {
        let log = line(120, 1.0 / 120.0, 4.0);
        let track = CursorTrack::build(&log, 0.0);
        let (x, _) = track.pos(0.5).unwrap();
        assert!((x - 240.0).abs() < 0.5, "{x}");
    }

    #[test]
    fn smoothing_does_not_lag_steady_motion() {
        let log = line(480, 1.0 / 120.0, 3.0);
        let track = CursorTrack::build(&log, 0.6);
        let (x, _) = track.pos(2.0).unwrap();
        let raw = log.cursor_at(2.0).unwrap().0;
        assert!((x - raw).abs() < 3.0, "smoothed {x} vs raw {raw}");
    }

    #[test]
    fn smoothing_removes_jitter() {
        let mut log = line(240, 1.0 / 120.0, 0.0);
        for (i, s) in log.cursor.iter_mut().enumerate() {
            s.x = 500.0 + if i % 2 == 0 { 6.0 } else { -6.0 };
        }
        let track = CursorTrack::build(&log, 0.6);
        let xs: Vec<f32> = (100..200).map(|i| track.pos(i as f64 / 120.0).unwrap().0).collect();
        let spread = xs.iter().cloned().fold(f32::MIN, f32::max) - xs.iter().cloned().fold(f32::MAX, f32::min);
        assert!(spread < 3.0, "jitter of 12 px reduced to {spread}");
    }

    #[test]
    fn idle_cursor_fades_out_and_back_in() {
        let mut log = line(60, 1.0 / 60.0, 5.0); // moves for 1 s
        log.cursor.push(CursorSample { t: 6.0, x: 400.0, y: 300.0, shape: 0 }); // moves again at 6 s
        log.normalize();
        let track = CursorTrack::build(&log, 0.5);
        assert_eq!(track.idle_opacity(1.5, 2.0), 1.0);
        assert!(track.idle_opacity(4.0, 2.0) < 0.01, "hidden after idling");
        assert!(track.idle_opacity(6.02, 2.0) < 0.5, "fading back in");
        assert!(track.idle_opacity(6.3, 2.0) > 0.99);
    }

    #[test]
    fn clicks_ripple_and_squash() {
        let mut log = line(240, 1.0 / 120.0, 1.0);
        log.clicks.push(Click { t: 1.0, x: 120.0, y: 100.0, button: 0, up: Some(1.1) });
        let r: Vec<Ripple> = ripples(&log, 1.2).collect();
        assert_eq!(r.len(), 1);
        assert!(r[0].progress > 0.3 && r[0].progress < 0.4);
        assert_eq!(ripples(&log, 0.9).count(), 0);
        assert_eq!(ripples(&log, 1.0 + RIPPLE_SECS + 0.01).count(), 0);
        assert!(press_scale(&log, 1.08) < 0.9);
        assert_eq!(press_scale(&log, 2.0), 1.0);
    }
}
