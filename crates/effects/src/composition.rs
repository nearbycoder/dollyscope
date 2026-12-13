//! Everything the renderer needs for one output frame, computed from the project. The preview and
//! the exporter both ask this for each frame, so what you scrub is exactly what you export.

use std::sync::Arc;

use model::{CameraShape, EditMap, InputLog, KeystrokeMode, OverlayPosition, Project, RecordingMeta};

use crate::camera::{CameraTrack, View};
use crate::cursor::{self, CursorTrack};
use crate::geometry::Canvas;
use crate::keys::{self, Chip, Platform};

/// Ripple size at full extent, in canvas units (fraction of the canvas height).
pub const RIPPLE_RADIUS: f64 = 0.032;
/// How much of the camera zoom the cursor follows: 1 would scale it fully with the zoom.
const CURSOR_ZOOM_FOLLOW: f64 = 0.6;

#[derive(Debug, Clone, PartialEq)]
pub struct CursorFrame {
    /// Hot spot in canvas units.
    pub x: f64,
    pub y: f64,
    /// Canvas units per source pixel of the cursor image (includes size, press and zoom
    /// compensation).
    pub scale: f64,
    pub opacity: f32,
    pub shape: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RippleFrame {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub alpha: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WebcamFrame {
    /// Centre and height in output-normalized units (0–1 of the output height; x is scaled by
    /// the output's aspect so the bubble stays round).
    pub cx: f32,
    pub cy: f32,
    pub size: f32,
    pub shape: CameraShape,
    pub mirror: bool,
    /// Time in the camera track.
    pub t: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameState {
    pub t_out: f64,
    pub t_src: f64,
    pub speed: f64,
    pub view: View,
    pub cursor: Option<CursorFrame>,
    pub ripples: Vec<RippleFrame>,
    pub chips: Vec<(Arc<str>, f32)>,
    pub chip_position: OverlayPosition,
    pub caption: Option<String>,
    pub webcam: Option<WebcamFrame>,
}

/// A project prepared for rendering: tracks simulated, chips laid out.
#[derive(Debug, Clone)]
pub struct Composition {
    pub canvas: Canvas,
    pub edit: EditMap,
    pub camera: Arc<CameraTrack>,
    pub cursor: Arc<CursorTrack>,
    pub chips: Arc<Vec<Chip>>,
    pub input: Arc<InputLog>,
    pub project: Project,
    pub platform: Platform,
    /// Device pixels per point of the captured display.
    pub source_scale: f64,
    /// Seconds the camera track starts after the screen track (None: no camera track).
    pub webcam_offset: Option<f64>,
    chips_mode: Option<KeystrokeMode>,
    captions_sorted: bool,
    caption_max_end: Vec<f64>,
}

fn build_caption_index(project: &Project) -> (bool, Vec<f64>) {
    let segs = &project.captions.segments;
    if !project.captions.show || segs.is_empty() {
        return (true, Vec::new());
    }
    let sorted = segs.is_sorted_by(|a, b| a.start <= b.start);
    if !sorted {
        return (false, Vec::new());
    }
    let mut max_end = Vec::with_capacity(segs.len());
    let mut cur = f64::NEG_INFINITY;
    for s in segs {
        cur = cur.max(s.end);
        max_end.push(cur);
    }
    (true, max_end)
}

impl Composition {
    pub fn new(project: &Project, meta: &RecordingMeta, input: InputLog) -> Self {
        Self::with_shared_input(project, meta, Arc::new(input))
    }

    /// Like [`Self::new`], sharing an immutable `Arc<InputLog>` so editor rebuilds never clone the
    /// full cursor/click/key history.
    pub fn with_shared_input(project: &Project, meta: &RecordingMeta, input: Arc<InputLog>) -> Self {
        let canvas = Canvas::new(meta.screen.width, meta.screen.height, &project.layout);
        let edit = EditMap::new(&project.timeline, meta.duration);
        let cursor = Arc::new(CursorTrack::build(&input, project.cursor.smoothing));
        let camera = Arc::new(CameraTrack::simulate(&canvas, &project.zoom, &input, &cursor, &edit));
        let platform = Platform::from_name(&meta.platform);
        let (chips, chips_mode) = if project.keystrokes.show {
            (Arc::new(keys::chips(&input.keys, project.keystrokes.mode, platform)), Some(project.keystrokes.mode))
        } else {
            (Arc::new(Vec::new()), None)
        };
        let (captions_sorted, caption_max_end) = build_caption_index(project);
        Self {
            canvas,
            edit,
            camera,
            cursor,
            chips,
            input,
            project: project.clone(),
            platform,
            source_scale: meta.screen.scale.max(0.5),
            webcam_offset: meta.camera.as_ref().map(|c| c.start_offset - meta.screen.start_offset),
            chips_mode,
            captions_sorted,
            caption_max_end,
        }
    }

    /// Rebuilds the composition for an edited `project`, reusing simulated cursor/camera tracks,
    /// edit map, and keystroke chips whenever their governing settings did not change.
    pub fn rebuild_from(&self, project: &Project, meta: &RecordingMeta) -> Self {
        let canvas = Canvas::new(meta.screen.width, meta.screen.height, &project.layout);
        let edit_changed = project.timeline != self.project.timeline;
        let edit = if edit_changed { EditMap::new(&project.timeline, meta.duration) } else { self.edit.clone() };
        let smoothing_changed = project.cursor.smoothing.to_bits() != self.project.cursor.smoothing.to_bits();
        let cursor = if smoothing_changed { Arc::new(CursorTrack::build(&self.input, project.cursor.smoothing)) } else { Arc::clone(&self.cursor) };
        let camera_changed = canvas != self.canvas || edit_changed || smoothing_changed || project.zoom != self.project.zoom;
        let camera =
            if camera_changed { Arc::new(CameraTrack::simulate(&canvas, &project.zoom, &self.input, &cursor, &edit)) } else { Arc::clone(&self.camera) };
        let (chips, chips_mode) = if !project.keystrokes.show || self.chips_mode == Some(project.keystrokes.mode) {
            (Arc::clone(&self.chips), self.chips_mode)
        } else {
            (Arc::new(keys::chips(&self.input.keys, project.keystrokes.mode, self.platform)), Some(project.keystrokes.mode))
        };
        let (captions_sorted, caption_max_end) = build_caption_index(project);
        Self {
            canvas,
            edit,
            camera,
            cursor,
            chips,
            input: Arc::clone(&self.input),
            project: project.clone(),
            platform: self.platform,
            source_scale: self.source_scale,
            webcam_offset: self.webcam_offset,
            chips_mode,
            captions_sorted,
            caption_max_end,
        }
    }

    pub fn duration(&self) -> f64 {
        self.edit.out_duration()
    }

    pub fn frame(&self, t_out: f64) -> FrameState {
        let t_out = t_out.clamp(0.0, self.duration().max(0.0));
        let (t_src, speed) = self.edit.out_to_src_and_speed(t_out);
        let view = self.camera.at(t_out);
        let p = &self.project;
        let px_to_canvas = self.canvas.card.h / self.canvas.source_crop.h;
        let zoom_comp = view.zoom.powf(CURSOR_ZOOM_FOLLOW - 1.0);

        let cursor = cursor::cursor_at(&self.cursor, &self.input, &p.cursor, t_src).map(|c| {
            let (x, y) = self.canvas.source_to_canvas(c.x as f64, c.y as f64);
            CursorFrame { x, y, scale: px_to_canvas * p.cursor.size as f64 * c.press as f64 * zoom_comp, opacity: c.opacity, shape: c.shape }
        });

        let ripples = if p.cursor.show && p.cursor.click_ripples {
            cursor::ripples(&self.input, t_src)
                .map(|r| {
                    let (x, y) = self.canvas.source_to_canvas(r.x as f64, r.y as f64);
                    RippleFrame { x, y, radius: RIPPLE_RADIUS * r.radius() as f64 * (p.cursor.size as f64 / 1.6).sqrt() * zoom_comp, alpha: r.alpha() }
                })
                .collect()
        } else {
            Vec::new()
        };

        let chips = if p.keystrokes.show { keys::visible(&self.chips, t_src).into_iter().map(|(c, a)| (Arc::clone(&c.text), a)).collect() } else { Vec::new() };

        let caption = if p.captions.show && !p.captions.segments.is_empty() {
            let segs = &p.captions.segments;
            if self.captions_sorted && self.caption_max_end.len() == segs.len() {
                // Binary search the last segment starting at or before `t_src`, then walk back
                // using prefix-max `end` so nested/overlapping captions are never missed and
                // earliest-match order matches linear scan.
                let hi = segs.partition_point(|s| s.start <= t_src);
                let mut found = None;
                let mut idx = hi;
                while idx > 0 {
                    idx -= 1;
                    if self.caption_max_end[idx] <= t_src {
                        break;
                    }
                    if segs[idx].end > t_src {
                        found = Some(segs[idx].text.as_str());
                    }
                }
                found.map(str::to_owned)
            } else {
                segs.iter().find(|s| t_src >= s.start && t_src < s.end).map(|s| s.text.clone())
            }
        } else {
            None
        };

        let webcam = match (self.webcam_offset, p.camera.show) {
            (Some(offset), true) => Some(WebcamFrame {
                cx: p.camera.position[0],
                cy: p.camera.position[1],
                size: p.camera.size,
                shape: p.camera.shape,
                mirror: p.camera.mirror,
                t: (t_src - offset).max(0.0),
            }),
            _ => None,
        };

        FrameState { t_out, t_src, speed, view, cursor, ripples, chips, chip_position: p.keystrokes.position, caption, webcam }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Click, CursorSample, SourceKind, VideoTrackMeta};

    fn meta(duration: f64) -> RecordingMeta {
        RecordingMeta {
            version: 1,
            id: "t".into(),
            created_at: String::new(),
            app_version: "1".into(),
            platform: "macos".into(),
            source: SourceKind::Display { name: "d".into() },
            screen: VideoTrackMeta {
                file: "screen.mp4".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
                codec: "h264".into(),
                start_offset: 0.0,
                duration,
                scale: 2.0,
            },
            camera: None,
            mic: None,
            system_audio: None,
            input: "input.json".into(),
            duration,
        }
    }

    #[test]
    fn a_frame_maps_the_cursor_and_ripples_onto_the_canvas() {
        let mut input = InputLog {
            cursor: (0..600).map(|i| CursorSample { t: i as f64 / 60.0, x: 960.0, y: 540.0, shape: 0 }).collect(),
            clicks: vec![Click { t: 2.0, x: 960.0, y: 540.0, button: 0, up: Some(2.1) }],
            ..Default::default()
        };
        input.normalize();
        let mut project = Project::default();
        project.zoom.auto = false;
        let comp = Composition::new(&project, &meta(10.0), input);
        let f = comp.frame(2.2);
        let c = f.cursor.expect("cursor drawn");
        let (cx, cy) = comp.canvas.card.center();
        assert!((c.x - cx).abs() < 1e-6 && (c.y - cy).abs() < 1e-6, "centre of the screen is the centre of the card");
        assert_eq!(f.ripples.len(), 1);
        assert!(f.webcam.is_none());
        assert_eq!(f.view.zoom, 1.0);
    }

    #[test]
    fn hidden_cursor_and_disabled_overlays_draw_nothing() {
        let mut project = Project::default();
        project.cursor.show = false;
        let comp = Composition::new(&project, &meta(5.0), InputLog::default());
        let f = comp.frame(1.0);
        assert!(f.cursor.is_none() && f.ripples.is_empty() && f.chips.is_empty() && f.caption.is_none());
    }

    #[test]
    fn overlapping_sorted_captions_and_incremental_rebuild() {
        let mut project = Project::default();
        project.captions.show = true;
        project.captions.segments = vec![
            model::CaptionSegment { start: 1.0, end: 8.0, text: "outer".into() },
            model::CaptionSegment { start: 2.0, end: 4.0, text: "inner".into() },
        ];
        let m = meta(10.0);
        let comp = Composition::new(&project, &m, InputLog::default());
        assert_eq!(comp.frame(5.0).caption.as_deref(), Some("outer"));
        assert_eq!(comp.frame(3.0).caption.as_deref(), Some("outer"));

        // Changing an unrelated setting reuses Arc<CameraTrack> and Arc<CursorTrack>.
        let mut p2 = project.clone();
        p2.layout.shadow = 0.2;
        let comp2 = comp.rebuild_from(&p2, &m);
        assert!(Arc::ptr_eq(&comp.camera, &comp2.camera));
        assert!(Arc::ptr_eq(&comp.cursor, &comp2.cursor));
    }
}
