//! The virtual camera: which part of the canvas the output shows at each moment.
//!
//! Two stages:
//! 1. [`auto_segments`] reads the input log (clicks, typing, on-screen activity) and proposes zoom
//!    segments. They're stored in the project so the user can edit or delete them.
//! 2. [`CameraTrack::simulate`] walks output time at a fixed rate and drives zoom (in log space)
//!    and the view centre with critically damped springs toward each moment's target. The track is
//!    deterministic, so a scrub and an export see identical frames.

use model::{ActivityRegion, EditMap, InputLog, ZoomFocus, ZoomOrigin, ZoomSegment, ZoomSettings};

use crate::cursor::CursorTrack;
use crate::geometry::{Canvas, Rect};
use crate::spring::{FixedStepSpring, Spring, SpringState, smoothstep};

/// Rate the camera is simulated and sampled at (output time).
pub const CAMERA_RATE: f64 = 120.0;
/// Maximum simulated duration (24 hours) so corrupt durations cannot OOM.
const MAX_SIM_DURATION: f64 = 24.0 * 3600.0;

/// Tunables for auto zoom.
#[derive(Debug, Clone, Copy)]
pub struct AutoZoomParams {
    /// Activity closer together than this (seconds) stays in one zoom.
    pub join_gap: f64,
    /// Activity farther than this fraction of the screen diagonal from the zoom's anchor starts a
    /// new zoom (the camera pans there).
    pub reach: f64,
    /// Segments separated by less than this merge (the camera pans instead of zooming out and in).
    pub merge_gap: f64,
    /// How long a zoom holds after the last activity.
    pub hold: f64,
    /// Ignore activity this close to the start or end of the recording.
    pub edge_guard: f64,
}

impl Default for AutoZoomParams {
    fn default() -> Self {
        Self { join_gap: 2.4, reach: 0.42, merge_gap: 1.0, hold: 1.6, edge_guard: 0.25 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ActKind {
    Click,
    Key,
    Inferred,
}

/// One piece of activity the camera may want to look at, in source time and source pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Act {
    t: f64,
    x: f32,
    y: f32,
    kind: ActKind,
}

/// Collects activity: clicks, key presses (focused where the screen changed while typing, else
/// the last click, else the pointer) and, without click data, clicks inferred from a resting
/// pointer over a changing screen.
fn activity(input: &InputLog, source_w: f32, source_h: f32) -> Vec<Act> {
    let mut acts: Vec<Act> = Vec::with_capacity(input.clicks.len() + input.keys.len());
    acts.extend(input.clicks.iter().map(|c| Act { t: c.t, x: c.x, y: c.y, kind: ActKind::Click }));

    let inside = |x: f32, y: f32| x >= 0.0 && y >= 0.0 && x <= source_w && y <= source_h;
    let diag_sq = source_w * source_w + source_h * source_h;
    let mut key_cursor_hint = 0usize;
    let mut act_ptr = 0usize;
    let mut click_ptr = 0usize;

    for k in &input.keys {
        // Pure modifier taps and shortcuts don't move the camera; typing does.
        if k.mods.any_command() {
            continue;
        }
        let near_change = nearest_activity_hint(&input.activity, k.t, 0.6, &mut act_ptr).filter(|a| a.amount < 0.25);
        let (x, y) = if let Some(a) = near_change {
            a.center()
        } else if let Some(c) = last_click_hint(&input.clicks, k.t, 30.0, &mut click_ptr) {
            (c.x, c.y)
        } else if let Some(p) = input.cursor_at_hint(k.t, &mut key_cursor_hint) {
            p
        } else {
            continue;
        };
        acts.push(Act { t: k.t, x, y, kind: ActKind::Key });
    }

    if !input.has_clicks {
        // A pointer that rests (moves < 1% of the diagonal over 0.35 s) while the screen near it
        // changes is almost always a click on a desktop that won't report clicks.
        let still_sq = (0.01 * 0.01) * diag_sq;
        let near_sq = (0.2 * 0.2) * diag_sq;
        let mut last_inferred = f64::NEG_INFINITY;
        let mut hint_cur = 0usize;
        let mut hint_prev = 0usize;
        for a in &input.activity {
            if a.amount > 0.5 || a.t - last_inferred < 1.0 {
                continue;
            }
            let Some((px, py)) = input.cursor_at_hint(a.t, &mut hint_cur) else { continue };
            let Some((qx, qy)) = input.cursor_at_hint(a.t - 0.35, &mut hint_prev) else { continue };
            let (dx, dy) = (px - qx, py - qy);
            let still = dx * dx + dy * dy < still_sq;
            let (cx, cy) = a.center();
            let (ax, ay) = (px - cx, py - cy);
            let near = ax * ax + ay * ay < near_sq || (px >= a.x && px <= a.x + a.w && py >= a.y && py <= a.y + a.h);
            if still && near && inside(px, py) {
                acts.push(Act { t: a.t - 0.1, x: px, y: py, kind: ActKind::Inferred });
                last_inferred = a.t;
            }
        }
    }

    acts.retain(|a| inside(a.x, a.y) && a.t.is_finite());
    acts.sort_by(|a, b| a.t.total_cmp(&b.t));
    acts
}

fn nearest_activity_hint(regions: &[ActivityRegion], t: f64, window: f64, hint: &mut usize) -> Option<ActivityRegion> {
    let lo_t = t - window;
    let mut i = (*hint).min(regions.len());
    if i > 0 && regions[i - 1].t >= lo_t {
        i = regions.partition_point(|a| a.t < lo_t);
    } else {
        while i < regions.len() && regions[i].t < lo_t {
            i += 1;
        }
    }
    *hint = i;
    regions[i..].iter().take_while(|a| a.t <= t + window).filter(|a| a.amount > 0.0).min_by(|a, b| (a.t - t).abs().total_cmp(&(b.t - t).abs())).copied()
}

fn last_click_hint<'a>(clicks: &'a [model::Click], t: f64, max_age: f64, hint: &mut usize) -> Option<&'a model::Click> {
    let mut i = (*hint).min(clicks.len());
    if i > 0 && clicks[i - 1].t > t {
        i = clicks.partition_point(|c| c.t <= t);
    } else {
        while i < clicks.len() && clicks[i].t <= t {
            i += 1;
        }
    }
    *hint = i;
    i.checked_sub(1).map(|idx| &clicks[idx]).filter(|c| t - c.t < max_age)
}

/// Proposes zoom segments from the input log. Each covers a burst of nearby activity and holds for
/// `params.hold` seconds after it. Segments come back with `origin: Auto` and ids from 0; add them
/// with [`ZoomSettings::add`].
pub fn auto_segments(input: &InputLog, source_w: u32, source_h: u32, duration: f64, level: f32, params: &AutoZoomParams) -> Vec<ZoomSegment> {
    let (sw, sh) = (source_w as f32, source_h as f32);
    let max_dist_sq = (params.reach * params.reach) * (sw as f64 * sw as f64 + sh as f64 * sh as f64);
    let acts = activity(input, sw, sh);

    struct Burst {
        first: f64,
        last: f64,
        ax: f32,
        ay: f32,
    }
    let mut bursts: Vec<Burst> = Vec::new();
    for a in &acts {
        if a.t < params.edge_guard || a.t > duration - params.edge_guard {
            continue;
        }
        if let Some(b) = bursts.last_mut() {
            let (dx, dy) = ((a.x - b.ax) as f64, (a.y - b.ay) as f64);
            if a.t - b.last <= params.join_gap && dx * dx + dy * dy <= max_dist_sq {
                b.last = a.t;
                if a.kind == ActKind::Click {
                    b.ax = a.x;
                    b.ay = a.y;
                }
                continue;
            }
        }
        bursts.push(Burst { first: a.t, last: a.t, ax: a.x, ay: a.y });
    }

    // Merge segments with small gaps: the camera pans between them instead of bouncing out and in.
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(bursts.len());
    for b in &bursts {
        let (s, e) = (b.first, (b.last + params.hold).min(duration));
        if let Some(last) = merged.last_mut()
            && s - last.1 < params.merge_gap
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }
    merged
        .into_iter()
        .filter(|(s, e)| e - s >= 0.4)
        .map(|(start, end)| ZoomSegment { id: 0, start, end, level, focus: ZoomFocus::Follow, origin: ZoomOrigin::Auto, enabled: true })
        .collect()
}

/// Replaces the project's auto segments with fresh ones, keeping manual ones.
pub fn regenerate_auto(zoom: &mut ZoomSettings, input: &InputLog, source_w: u32, source_h: u32, duration: f64) {
    zoom.segments.retain(|s| s.origin == ZoomOrigin::Manual);
    let manual_count = zoom.segments.len();
    let level = zoom.level;
    let params = AutoZoomParams { hold: zoom.idle_out, ..AutoZoomParams::default() };
    let proposed = auto_segments(input, source_w, source_h, duration, level, &params);
    if zoom.next_id == 0 || zoom.next_id.checked_add(proposed.len() as u32).is_none() {
        zoom.renumber_ids();
    }
    let mut added = false;
    for mut seg in proposed {
        // Don't stack an auto zoom on top of a manual one.
        if zoom.segments[..manual_count].iter().any(|m| m.start < seg.end && seg.start < m.end) {
            continue;
        }
        seg.id = zoom.next_id;
        zoom.next_id = zoom.next_id.saturating_add(1);
        zoom.segments.push(seg);
        added = true;
    }
    if added {
        zoom.segments.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
}

/// What the camera shows: zoom (1 = whole canvas) and the centre of the view in canvas units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub zoom: f64,
    pub cx: f64,
    pub cy: f64,
}

impl View {
    /// The visible canvas rectangle.
    pub fn rect(&self, canvas: &Canvas) -> Rect {
        let (w, h) = (canvas.width / self.zoom, 1.0 / self.zoom);
        Rect::new(self.cx - w * 0.5, self.cy - h * 0.5, w, h)
    }
}

/// Precomputed canvas clamping parameters shared across every tick of [`CameraTrack::simulate`].
#[derive(Clone, Copy)]
struct ClampBounds {
    canvas_w: f64,
    fit: f64,
    bounds: Rect,
    card: Rect,
}

impl ClampBounds {
    fn new(canvas: &Canvas) -> Self {
        let fit = (canvas.width / canvas.card.w).max(1.0 / canvas.card.h);
        // Stay a little inside the card so its rounded corners don't peek into a zoomed view.
        let inset = canvas.radius * 0.35;
        let card = Rect::new(canvas.card.x + inset, canvas.card.y + inset, canvas.card.w - 2.0 * inset, canvas.card.h - 2.0 * inset);
        Self { canvas_w: canvas.width, fit, bounds: canvas.bounds(), card }
    }

    #[inline]
    fn clamp(&self, zoom: f64, cx: f64, cy: f64) -> (f64, f64) {
        let s = if self.fit <= 1.0 + 1e-6 { 1.0 } else { smoothstep(1.0, self.fit, zoom) };
        let b = self.bounds.lerp(&self.card, s);
        let (w, h) = (self.canvas_w / zoom, 1.0 / zoom);
        let clamp_axis = |c: f64, lo: f64, len: f64, view: f64| {
            if view >= len { lo + len * 0.5 } else { c.clamp(lo + view * 0.5, lo + len - view * 0.5) }
        };
        (clamp_axis(cx, b.x, b.w, w), clamp_axis(cy, b.y, b.h, h))
    }
}

/// Clamps a view centre so the view stays inside the canvas / zoomed card.
pub fn clamp_center(canvas: &Canvas, zoom: f64, cx: f64, cy: f64) -> (f64, f64) {
    ClampBounds::new(canvas).clamp(zoom, cx, cy)
}

#[derive(Debug, Clone, Copy)]
struct CameraSample {
    zoom: f64,
    ln_zoom: f64,
    cx: f64,
    cy: f64,
}

#[derive(Debug, Clone)]
pub struct CameraTrack {
    samples: Vec<CameraSample>,
}

/// Fraction of the view kept as a calm zone: the pointer can move inside it without the camera
/// following.
const COMFORT: f64 = 0.62;

impl CameraTrack {
    /// A camera that never moves (auto zoom off and no segments).
    pub fn still(canvas: &Canvas) -> Self {
        Self { samples: vec![CameraSample { zoom: 1.0, ln_zoom: 0.0, cx: canvas.width * 0.5, cy: 0.5 }] }
    }

    pub fn simulate(canvas: &Canvas, zoom: &ZoomSettings, input: &InputLog, cursor: &CursorTrack, edit: &EditMap) -> Self {
        let mut segments: Vec<&ZoomSegment> = zoom.active().collect();
        let duration = edit.out_duration().min(MAX_SIM_DURATION);
        if segments.is_empty() || !duration.is_finite() || duration <= 0.0 {
            return Self::still(canvas);
        }
        if !segments.is_sorted_by(|a, b| a.start <= b.start) {
            segments.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
        let response = zoom.speed.response();
        let dt = 1.0 / CAMERA_RATE;
        let fixed_spring = FixedStepSpring::new(Spring::new(response, 1.0), dt);
        // The camera starts moving before a segment so it has mostly arrived when it begins.
        let lead = 0.45 * response;
        let (sw, sh) = (canvas.source_w as f32, canvas.source_h as f32);
        let acts = if segments.iter().any(|s| matches!(s.focus, ZoomFocus::Follow)) { activity(input, sw, sh) } else { Vec::new() };
        let clamp = ClampBounds::new(canvas);

        let home = (canvas.width * 0.5, 0.5);
        let n = (duration * CAMERA_RATE).ceil() as usize + 1;
        let mut samples = Vec::with_capacity(n);
        let mut lz = SpringState::at(0.0);
        let (mut cx, mut cy) = (SpringState::at(home.0), SpringState::at(home.1));
        // Where the camera is heading inside the current segment (dead-zone follow state), and the
        // time of the activity it was last aimed at.
        let mut follow: Option<(f64, f64, f64)> = None;
        let mut current_seg: Option<(u32, usize, f64)> = None; // (id, acts lo index, ln(level))
        let pieces = edit.pieces();
        let mut piece_idx = 0usize;
        let mut seg_idx = 0usize;
        let mut act_upto = 0usize;

        for i in 0..n {
            let t_out = i as f64 * dt;
            // Advance monotonic EditMap piece index in O(1) amortized time.
            while piece_idx + 1 < pieces.len() && pieces[piece_idx + 1].out_start <= t_out {
                piece_idx += 1;
            }
            let t_src = if pieces.is_empty() {
                0.0
            } else {
                let p = &pieces[piece_idx];
                let local = (t_out - p.out_start).clamp(0.0, p.out_len());
                (p.src_start + local * p.speed).min(p.src_end)
            };
            // Segments are sorted by `start`; skip any whose `end <= t_src` monotonically.
            while seg_idx < segments.len() && segments[seg_idx].end <= t_src {
                seg_idx += 1;
            }
            let seg = segments[seg_idx..].iter().take_while(|s| t_src >= s.start - lead).find(|s| t_src < s.end).copied();

            let (target_ln_zoom, target_c) = match seg {
                None => {
                    follow = None;
                    current_seg = None;
                    (0.0, home)
                }
                Some(s) => {
                    let level = (s.level as f64).max(1.0);
                    let (lo, ln_level) = match current_seg {
                        Some((id, lo, ln_l)) if id == s.id => (lo, ln_l),
                        _ => {
                            let lo = acts.partition_point(|a| a.t < s.start - lead - 0.5);
                            let ln_l = level.ln();
                            current_seg = Some((s.id, lo, ln_l));
                            follow = None;
                            act_upto = lo;
                            (lo, ln_l)
                        }
                    };
                    let focus = match s.focus {
                        ZoomFocus::Point { x, y } => canvas.source_to_canvas(x as f64 * canvas.source_w, y as f64 * canvas.source_h),
                        ZoomFocus::Follow => {
                            // The latest activity inside the segment (or the first one, during the
                            // lead-in), else the pointer.
                            let cutoff = t_src.max(s.start);
                            if act_upto < lo {
                                act_upto = lo;
                            }
                            while act_upto < acts.len() && acts[act_upto].t <= cutoff {
                                act_upto += 1;
                            }
                            let latest = acts[lo..act_upto].last().or_else(|| acts[lo..].first().filter(|a| a.t <= s.end));
                            let anchor_t = latest.map_or(f64::NEG_INFINITY, |a| a.t);
                            let cur_pos = cursor.pos(t_src);
                            let anchor = match latest {
                                Some(a) => canvas.source_to_canvas(a.x as f64, a.y as f64),
                                None => match cur_pos {
                                    Some((x, y)) => canvas.source_to_canvas(x as f64, y as f64),
                                    None => home,
                                },
                            };
                            // Re-aim at each new piece of activity; between them keep the
                            // (dead-zone adjusted) aim so the camera stays calm.
                            let mut f = match follow {
                                Some((fx, fy, t)) if anchor_t <= t => (fx, fy),
                                _ => anchor,
                            };
                            // Dead zone: if the pointer leaves the calm middle of the target view,
                            // shift just enough to bring it back.
                            if let Some((px, py)) = cur_pos {
                                let (px, py) = canvas.source_to_canvas(px as f64, py as f64);
                                let (vw, vh) = (canvas.width / level * COMFORT * 0.5, 1.0 / level * COMFORT * 0.5);
                                let (fx, fy) = clamp.clamp(level, f.0, f.1);
                                let dx = if px < fx - vw {
                                    px - (fx - vw)
                                } else if px > fx + vw {
                                    px - (fx + vw)
                                } else {
                                    0.0
                                };
                                let dy = if py < fy - vh {
                                    py - (fy - vh)
                                } else if py > fy + vh {
                                    py - (fy + vh)
                                } else {
                                    0.0
                                };
                                f = (fx + dx, fy + dy);
                            }
                            follow = Some((f.0, f.1, anchor_t));
                            f
                        }
                    };
                    (ln_level, clamp.clamp(level, focus.0, focus.1))
                }
            };

            if i == 0 {
                lz = SpringState::at(target_ln_zoom);
                cx = SpringState::at(target_c.0);
                cy = SpringState::at(target_c.1);
            } else {
                fixed_spring.step_state(&mut lz, target_ln_zoom);
                fixed_spring.step_state(&mut cx, target_c.0);
                fixed_spring.step_state(&mut cy, target_c.1);
            }
            let ln_z = lz.x.max(0.0);
            let z = if ln_z == 0.0 { 1.0 } else { ln_z.exp() };
            let (vx, vy) = clamp.clamp(z, cx.x, cy.x);
            samples.push(CameraSample { zoom: z, ln_zoom: ln_z, cx: vx, cy: vy });
        }
        Self { samples }
    }

    /// The view at output time `t`, interpolated between samples.
    pub fn at(&self, t: f64) -> View {
        if self.samples.len() == 1 {
            let s = self.samples[0];
            return View { zoom: s.zoom, cx: s.cx, cy: s.cy };
        }
        let f = (t * CAMERA_RATE).max(0.0);
        let i = (f.floor() as usize).min(self.samples.len() - 1);
        let j = (i + 1).min(self.samples.len() - 1);
        let k = (f - i as f64).clamp(0.0, 1.0);
        let (a, b) = (self.samples[i], self.samples[j]);
        let zoom = if (a.ln_zoom - b.ln_zoom).abs() <= 1e-12 { a.zoom } else { (a.ln_zoom + (b.ln_zoom - a.ln_zoom) * k).exp() };
        View { zoom, cx: a.cx + (b.cx - a.cx) * k, cy: a.cy + (b.cy - a.cy) * k }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Click, CursorSample, KeyPress, Layout, Mods};

    fn input_with_clicks(clicks: &[(f64, f32, f32)], duration: f64) -> InputLog {
        let mut cursor = Vec::new();
        let mut t = 0.0;
        while t <= duration {
            // The pointer sits at the most recent click.
            let p = clicks.iter().rev().find(|c| c.0 <= t).map(|c| (c.1, c.2)).unwrap_or((960.0, 540.0));
            cursor.push(CursorSample { t, x: p.0, y: p.1, shape: 0 });
            t += 1.0 / 60.0;
        }
        let mut log =
            InputLog { cursor, clicks: clicks.iter().map(|&(t, x, y)| Click { t, x, y, button: 0, up: Some(t + 0.08) }).collect(), ..Default::default() };
        log.normalize();
        log
    }

    #[test]
    fn nearby_clicks_form_one_zoom_and_distant_bursts_two() {
        let log = input_with_clicks(&[(2.0, 300.0, 300.0), (3.0, 350.0, 320.0), (4.2, 330.0, 310.0), (12.0, 1500.0, 900.0)], 20.0);
        let segs = auto_segments(&log, 1920, 1080, 20.0, 2.0, &AutoZoomParams::default());
        assert_eq!(segs.len(), 2, "{segs:?}");
        assert!((segs[0].start - 2.0).abs() < 1e-9);
        assert!((segs[0].end - 5.8).abs() < 1e-9, "holds 1.6 s after the last click");
        assert!((segs[1].start - 12.0).abs() < 1e-9);
    }

    #[test]
    fn close_segments_merge_into_a_pan() {
        let log = input_with_clicks(&[(2.0, 200.0, 200.0), (4.5, 1700.0, 900.0)], 10.0);
        let segs = auto_segments(&log, 1920, 1080, 10.0, 2.0, &AutoZoomParams::default());
        assert_eq!(segs.len(), 1, "{segs:?}");
    }

    #[test]
    fn typing_zooms_toward_the_changing_region() {
        let mut log = input_with_clicks(&[], 10.0);
        for i in 0..10 {
            let t = 3.0 + i as f64 * 0.15;
            log.keys.push(KeyPress { t, key: None, mods: Mods::default() });
            log.activity.push(ActivityRegion { t, x: 1200.0 + i as f32 * 8.0, y: 700.0, w: 10.0, h: 18.0, amount: 0.001 });
        }
        log.normalize();
        let segs = auto_segments(&log, 1920, 1080, 10.0, 2.0, &AutoZoomParams::default());
        assert_eq!(segs.len(), 1);
        let canvas = Canvas::new(1920, 1080, &Layout { padding: 0.0, ..Layout::default() });
        let mut z = ZoomSettings::default();
        z.add(segs[0].clone());
        let cursor = CursorTrack::build(&log, 0.5);
        let track = CameraTrack::simulate(&canvas, &z, &log, &cursor, &EditMap::identity(10.0));
        let v = track.at(4.4);
        let (tx, ty) = canvas.source_to_canvas(1240.0, 709.0);
        assert!(v.zoom > 1.8, "zoomed in: {}", v.zoom);
        assert!(v.rect(&canvas).contains(tx, ty), "the typing is in view");
    }

    #[test]
    fn shortcuts_alone_do_not_zoom() {
        let mut log = input_with_clicks(&[], 6.0);
        log.keys.push(KeyPress { t: 2.0, key: Some("C".into()), mods: Mods { cmd: true, ..Mods::default() } });
        assert!(auto_segments(&log, 1920, 1080, 6.0, 2.0, &AutoZoomParams::default()).is_empty());
    }

    #[test]
    fn inferred_clicks_when_the_desktop_hides_them() {
        let mut log = input_with_clicks(&[], 8.0);
        log.has_clicks = false;
        // Pointer rests at (960, 540) the whole time; the screen changes under it at 4 s.
        log.activity.push(ActivityRegion { t: 4.0, x: 900.0, y: 500.0, w: 120.0, h: 80.0, amount: 0.02 });
        let segs = auto_segments(&log, 1920, 1080, 8.0, 2.0, &AutoZoomParams::default());
        assert_eq!(segs.len(), 1, "{segs:?}");
    }

    #[test]
    fn camera_zooms_in_smoothly_and_returns_home() {
        let log = input_with_clicks(&[(3.0, 1500.0, 300.0)], 12.0);
        let canvas = Canvas::new(1920, 1080, &Layout::default());
        let mut z = ZoomSettings::default();
        for s in auto_segments(&log, 1920, 1080, 12.0, 2.0, &AutoZoomParams::default()) {
            z.add(s);
        }
        let cursor = CursorTrack::build(&log, 0.5);
        let track = CameraTrack::simulate(&canvas, &z, &log, &cursor, &EditMap::identity(12.0));
        assert_eq!(track.at(0.5).zoom, 1.0);
        let peak = track.at(4.0);
        assert!(peak.zoom > 1.9, "{peak:?}");
        let (tx, ty) = canvas.source_to_canvas(1500.0, 300.0);
        assert!(peak.rect(&canvas).contains(tx, ty));
        let end = track.at(11.9);
        assert!((end.zoom - 1.0).abs() < 0.01, "{end:?}");
        // No frame-to-frame jumps: zoom never changes by more than 5% between 60 fps frames.
        let mut prev = track.at(0.0);
        let mut t = 0.0;
        while t < 12.0 {
            t += 1.0 / 60.0;
            let v = track.at(t);
            assert!((v.zoom / prev.zoom - 1.0).abs() < 0.05, "jump at {t}: {prev:?} -> {v:?}");
            prev = v;
        }
    }

    #[test]
    fn zoomed_views_stay_inside_the_card() {
        let canvas = Canvas::new(1920, 1080, &Layout::default());
        for &(x, y) in &[(0.0, 0.0), (canvas.width, 1.0), (0.3, 0.9)] {
            let (cx, cy) = clamp_center(&canvas, 2.5, x, y);
            let r = View { zoom: 2.5, cx, cy }.rect(&canvas);
            let card = canvas.card;
            assert!(r.x >= card.x - 1e-9 && r.right() <= card.right() + 1e-9, "{r:?} vs {card:?}");
            assert!(r.y >= card.y - 1e-9 && r.bottom() <= card.bottom() + 1e-9);
        }
        let (cx, cy) = clamp_center(&canvas, 1.0, 0.0, 0.0);
        assert!((cx - canvas.width / 2.0).abs() < 1e-9 && (cy - 0.5).abs() < 1e-9, "zoom 1 shows everything");
    }

    #[test]
    fn manual_point_focus_holds_still() {
        let log = input_with_clicks(&[], 6.0);
        let canvas = Canvas::new(1920, 1080, &Layout::default());
        let mut z = ZoomSettings::default();
        z.add(ZoomSegment { id: 0, start: 1.0, end: 5.0, level: 2.0, focus: ZoomFocus::Point { x: 0.5, y: 0.5 }, origin: ZoomOrigin::Manual, enabled: true });
        let track = CameraTrack::simulate(&canvas, &z, &log, &CursorTrack::build(&log, 0.5), &EditMap::identity(6.0));
        let a = track.at(3.0);
        let b = track.at(4.0);
        assert!((a.cx - b.cx).abs() < 1e-3 && (a.cy - b.cy).abs() < 1e-3);
        assert!(a.zoom > 1.95);
    }
}
