//! The input log: where the pointer was, what it clicked and which keys were pressed, all on the
//! recording's clock (seconds from the first screen frame). Positions are in the screen video's
//! pixel space, so `(0, 0)` is the top-left pixel of the captured area and a pointer outside the
//! captured area (possible with window or area capture) has coordinates outside the frame.

use serde::{Deserialize, Serialize};

/// One pointer sample. Serialized as a compact `[t, x, y, shape]` array: a ten-minute recording at
/// 120 Hz is 72,000 of these.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "(f64, f32, f32, u16)", into = "(f64, f32, f32, u16)")]
pub struct CursorSample {
    pub t: f64,
    pub x: f32,
    pub y: f32,
    /// Index into [`InputLog::shapes`].
    pub shape: u16,
}

impl From<(f64, f32, f32, u16)> for CursorSample {
    fn from((t, x, y, shape): (f64, f32, f32, u16)) -> Self {
        Self { t, x, y, shape }
    }
}
impl From<CursorSample> for (f64, f32, f32, u16) {
    fn from(s: CursorSample) -> Self {
        (s.t, s.x, s.y, s.shape)
    }
}

/// A mouse button press. `up` is when it was released (`None` if the recording ended first).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Click {
    pub t: f64,
    pub x: f32,
    pub y: f32,
    /// 0 primary, 1 secondary, 2 middle.
    #[serde(default)]
    pub button: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub up: Option<f64>,
}

/// Modifier keys held during a key press.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Mods {
    #[serde(default, skip_serializing_if = "is_false")]
    pub cmd: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ctrl: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub alt: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub shift: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Mods {
    pub fn any_command(&self) -> bool {
        self.cmd || self.ctrl || self.alt
    }
}

/// A key press. `key` is a display label ("A", "Enter", "Tab", "←") or `None` when only the
/// timing was recorded (see [`KeyDetail`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeyPress {
    pub t: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default)]
    pub mods: Mods,
}

/// How much of each key press was recorded. Typing can contain passwords, so the default keeps
/// only timing for plain typing and full labels only for shortcuts and special keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyDetail {
    /// No keyboard access (permission not granted or not supported on this desktop).
    None,
    /// Timing only for every key.
    TimingOnly,
    /// Labels for shortcuts (with ⌘/Ctrl/Alt) and special keys; timing only for plain typing.
    #[default]
    Shortcuts,
    /// Labels for every key, including plain typing.
    Full,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorKind {
    #[default]
    Arrow,
    Pointer,
    IBeam,
    Crosshair,
    Move,
    ResizeEw,
    ResizeNs,
    ResizeNwse,
    ResizeNesw,
    NotAllowed,
    Wait,
    Grab,
    Grabbing,
    /// Anything else: drawn from the captured image.
    Custom,
}

/// A cursor shape seen during the recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CursorShape {
    pub kind: CursorKind,
    /// PNG under `cursors/` in the project, as captured from the OS (None for built-in kinds when
    /// no image was available).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Hot spot in the image's pixels.
    #[serde(default)]
    pub hotspot: [f32; 2],
    /// Image size in pixels.
    #[serde(default)]
    pub size: [u32; 2],
    /// Device pixels per logical point of the captured image (2 on a Retina display).
    #[serde(default = "one")]
    pub scale: f32,
}

fn one() -> f32 {
    1.0
}

impl Default for CursorShape {
    fn default() -> Self {
        Self { kind: CursorKind::Arrow, image: None, hotspot: [0.0, 0.0], size: [0, 0], scale: 1.0 }
    }
}

/// Where the picture changed, sampled a few times a second during recording: the bounding box of
/// changed pixels and how much of the frame changed. Auto zoom uses it to find the text caret while
/// typing and, where clicks can't be observed (Wayland), to infer them from a pointer that rests
/// while the screen under it changes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "(f64, f32, f32, f32, f32, f32)", into = "(f64, f32, f32, f32, f32, f32)")]
pub struct ActivityRegion {
    pub t: f64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Fraction of the frame's area that changed (0–1).
    pub amount: f32,
}

impl From<(f64, f32, f32, f32, f32, f32)> for ActivityRegion {
    fn from((t, x, y, w, h, amount): (f64, f32, f32, f32, f32, f32)) -> Self {
        Self { t, x, y, w, h, amount }
    }
}
impl From<ActivityRegion> for (f64, f32, f32, f32, f32, f32) {
    fn from(a: ActivityRegion) -> Self {
        (a.t, a.x, a.y, a.w, a.h, a.amount)
    }
}

impl ActivityRegion {
    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputLog {
    #[serde(default)]
    pub cursor: Vec<CursorSample>,
    #[serde(default)]
    pub activity: Vec<ActivityRegion>,
    #[serde(default)]
    pub clicks: Vec<Click>,
    #[serde(default)]
    pub keys: Vec<KeyPress>,
    #[serde(default)]
    pub shapes: Vec<CursorShape>,
    #[serde(default)]
    pub key_detail: KeyDetail,
    /// Whether clicks could be observed on this desktop (Wayland compositors don't allow it).
    #[serde(default = "yes")]
    pub has_clicks: bool,
}

fn yes() -> bool {
    true
}

impl InputLog {
    /// Sorts every track by time and drops samples with non-finite values. Capture threads append
    /// in order already; this guards against hand-edited or merged logs.
    pub fn normalize(&mut self) {
        self.cursor.retain(|s| s.t.is_finite() && s.x.is_finite() && s.y.is_finite());
        if !self.cursor.is_sorted_by(|a, b| a.t <= b.t) {
            self.cursor.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
        self.clicks.retain(|c| c.t.is_finite() && c.x.is_finite() && c.y.is_finite());
        for c in &mut self.clicks {
            c.up = c.up.filter(|u| u.is_finite()).map(|u| u.max(c.t));
        }
        if !self.clicks.is_sorted_by(|a, b| a.t <= b.t) {
            self.clicks.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
        self.keys.retain(|k| k.t.is_finite());
        if !self.keys.is_sorted_by(|a, b| a.t <= b.t) {
            self.keys.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
        self.activity.retain(|a| a.t.is_finite() && a.x.is_finite() && a.y.is_finite() && a.w.is_finite() && a.h.is_finite() && a.amount.is_finite());
        if !self.activity.is_sorted_by(|a, b| a.t <= b.t) {
            self.activity.sort_by(|a, b| a.t.total_cmp(&b.t));
        }
        if self.shapes.is_empty() {
            self.shapes.push(CursorShape::default());
        }
        for sh in &mut self.shapes {
            if !sh.hotspot[0].is_finite() {
                sh.hotspot[0] = 0.0;
            }
            if !sh.hotspot[1].is_finite() {
                sh.hotspot[1] = 0.0;
            }
            if !sh.scale.is_finite() || sh.scale < 0.25 {
                sh.scale = 1.0;
            }
        }
        let max_shape = (self.shapes.len() - 1).min(u16::MAX as usize) as u16;
        for s in &mut self.cursor {
            s.shape = s.shape.min(max_shape);
        }
    }

    /// The pointer position at `t`, linearly interpolated between samples.
    pub fn cursor_at(&self, t: f64) -> Option<(f32, f32)> {
        let c = &self.cursor;
        if c.is_empty() {
            return None;
        }
        let i = c.partition_point(|s| s.t <= t);
        Some(interpolate_cursor(c, i, t))
    }

    /// Monotonic-scan variant of [`Self::cursor_at`]: advances `hint` in O(1) amortized time when
    /// queried with non-decreasing timestamps (falls back to binary search if `t` goes backwards).
    pub fn cursor_at_hint(&self, t: f64, hint: &mut usize) -> Option<(f32, f32)> {
        let c = &self.cursor;
        if c.is_empty() {
            return None;
        }
        let mut i = (*hint).min(c.len());
        if i > 0 && c[i - 1].t > t {
            i = c.partition_point(|s| s.t <= t);
        } else {
            while i < c.len() && c[i].t <= t {
                i += 1;
            }
        }
        *hint = i;
        Some(interpolate_cursor(c, i, t))
    }

    /// The cursor shape index in effect at `t`.
    pub fn shape_at(&self, t: f64) -> u16 {
        let i = self.cursor.partition_point(|s| s.t <= t);
        if i == 0 { self.cursor.first().map_or(0, |s| s.shape) } else { self.cursor[i - 1].shape }
    }
}

#[inline]
fn interpolate_cursor(c: &[CursorSample], i: usize, t: f64) -> (f32, f32) {
    if i == 0 {
        return (c[0].x, c[0].y);
    }
    if i >= c.len() {
        let l = c[c.len() - 1];
        return (l.x, l.y);
    }
    let (a, b) = (c[i - 1], c[i]);
    let span = (b.t - a.t).max(1e-9);
    let f = ((t - a.t) / span).clamp(0.0, 1.0) as f32;
    (a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_samples_round_trip_as_compact_arrays() {
        let log = InputLog { cursor: vec![CursorSample { t: 0.5, x: 10.0, y: 20.0, shape: 1 }], ..Default::default() };
        let json = serde_json::to_string(&log).unwrap();
        assert!(json.contains("[0.5,10.0,20.0,1]"), "{json}");
        let back: InputLog = serde_json::from_str(&json).unwrap();
        assert_eq!(back.cursor, log.cursor);
    }

    #[test]
    fn interpolates_cursor_between_samples_and_clamps_at_ends() {
        let log = InputLog {
            cursor: vec![CursorSample { t: 1.0, x: 0.0, y: 0.0, shape: 0 }, CursorSample { t: 2.0, x: 100.0, y: 50.0, shape: 0 }],
            ..Default::default()
        };
        assert_eq!(log.cursor_at(0.0), Some((0.0, 0.0)));
        assert_eq!(log.cursor_at(1.5), Some((50.0, 25.0)));
        assert_eq!(log.cursor_at(9.0), Some((100.0, 50.0)));
    }

    #[test]
    fn normalize_sorts_filters_and_clamps_shape_indices() {
        let mut log = InputLog {
            cursor: vec![
                CursorSample { t: 2.0, x: 1.0, y: 1.0, shape: 9 },
                CursorSample { t: 1.0, x: f32::NAN, y: 1.0, shape: 0 },
                CursorSample { t: 0.5, x: 1.0, y: 1.0, shape: 0 },
            ],
            ..Default::default()
        };
        log.normalize();
        assert_eq!(log.cursor.len(), 2);
        assert!(log.cursor[0].t < log.cursor[1].t);
        assert_eq!(log.cursor[1].shape, 0, "only the default shape exists");
    }
}
