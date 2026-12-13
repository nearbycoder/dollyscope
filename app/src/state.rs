//! The app's state and the actions that change it. Views read it; handlers and background jobs
//! (through [`Ui::spawn`]) change it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use capture::{Display, Permissions, Window};
use effects::Composition;
use model::{AppSettings, LibraryEntry, Project, ProjectDir};
use parking_lot::Mutex;
use pipeline::{ExportProgress, ExportResult, OpenProject, Playback, PreviewRenderer};
use rune::{AppHandle, Pixels, TextEdit, Tx};

use crate::paths::Paths;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Onboarding,
    Home,
    Editor,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Recording,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Background,
    Frame,
    Cursor,
    Zoom,
    Camera,
    Overlays,
    Audio,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Background, Tab::Frame, Tab::Cursor, Tab::Zoom, Tab::Camera, Tab::Overlays, Tab::Audio];
    pub fn label(self) -> &'static str {
        match self {
            Tab::Background => "Background",
            Tab::Frame => "Frame",
            Tab::Cursor => "Cursor",
            Tab::Zoom => "Zoom",
            Tab::Camera => "Camera",
            Tab::Overlays => "Keys & Captions",
            Tab::Audio => "Audio",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Tab::Background => "tab-background",
            Tab::Frame => "tab-frame",
            Tab::Cursor => "tab-cursor",
            Tab::Zoom => "tab-zoom",
            Tab::Camera => "tab-camera",
            Tab::Overlays => "tab-keys-and-captions",
            Tab::Audio => "tab-audio",
        }
    }
}

/// What's selected on the timeline.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sel {
    Zoom(u32),
    Cut(usize),
    Speed(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    pub id: u64,
    pub title: String,
    pub body: String,
    pub kind: ToastKind,
    pub until: f64,
    /// Optional action: reveal this path.
    pub reveal: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

pub struct Editor {
    pub op: OpenProject,
    pub comp: Arc<Composition>,
    pub preview: Option<PreviewRenderer>,
    pub pixels: Pixels,
    pub playhead: f64,
    pub playback: Option<Playback>,
    pub tab: Tab,
    pub selected: Option<Sel>,
    pub undo: Vec<Project>,
    pub redo: Vec<Project>,
    /// Coalesces continuous edits (a slider drag) into one undo step.
    pub last_edit: Option<(&'static str, Instant)>,
    pub dirty_since: Option<Instant>,
    pub version: u64,
    pub requested: Option<(u64, u64, (u32, u32))>,
    /// Device pixels of the preview area.
    pub preview_px: (u32, u32),
    pub timeline_w: f32,
    pub title: TextEdit,
    pub open_select: Option<&'static str>,
    pub preview_ms: f64,
    pub gpu: String,
    /// Timeline drag: the dragged item's (start, end) at press.
    pub drag_origin: Option<(f64, f64)>,
    /// Caption generation in progress (0–1).
    pub captioning: Option<f32>,
}

impl Editor {
    pub fn duration(&self) -> f64 {
        self.comp.duration()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportPreset {
    Original,
    Uhd,
    Web,
    Social,
    Gif,
}

impl ExportPreset {
    pub const ALL: [ExportPreset; 5] = [ExportPreset::Original, ExportPreset::Uhd, ExportPreset::Web, ExportPreset::Social, ExportPreset::Gif];
    pub fn label(self) -> &'static str {
        match self {
            ExportPreset::Original => "1080p",
            ExportPreset::Uhd => "4K",
            ExportPreset::Web => "720p",
            ExportPreset::Social => "9:16",
            ExportPreset::Gif => "GIF",
        }
    }
}

pub struct ExportUi {
    pub open: bool,
    pub preset: ExportPreset,
    pub hevc: bool,
    pub fps: u32,
    pub quality: f32,
    pub progress: Option<Arc<ExportProgress>>,
    pub result: Option<Result<ExportResult, String>>,
}

impl Default for ExportUi {
    fn default() -> Self {
        Self { open: false, preset: ExportPreset::Original, hevc: false, fps: 60, quality: 0.75, progress: None, result: None }
    }
}

/// A recording in progress (the recorder itself lives behind a mutex so the HUD, tray and
/// shortcut can all stop it).
pub struct Recording {
    pub recorder: Arc<Mutex<Option<capture::Recorder>>>,
    pub cancelled: Arc<AtomicBool>,
    pub status: capture::RecorderStatus,
    pub dir: ProjectDir,
    pub stopping: bool,
}

#[derive(Debug, Clone, Default)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: String,
    /// The download page (used when the release has no installer for this computer).
    pub url: String,
    /// This computer's installer from the signed manifest (name, URL, SHA-256, size).
    pub asset: Option<updates::UpdateAsset>,
    /// Download progress (0–1) while downloading.
    pub progress: Option<f32>,
    /// The verified installer once downloaded.
    pub file: Option<std::path::PathBuf>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    Available(String),
    Failed(String),
}

pub struct Ui {
    pub paths: Paths,
    pub settings: AppSettings,
    pub screen: Screen,
    pub onboarding_step: usize,
    pub settings_tab: SettingsTab,
    pub library: Vec<LibraryEntry>,
    pub thumbs: HashMap<PathBuf, rune::Image>,
    /// Recording dirs whose thumbnail couldn't be read, so `poll` doesn't retry on every frame.
    pub failed_thumbs: HashSet<PathBuf>,
    pub images: Option<rune::ImageCache>,
    pub displays: Vec<Display>,
    pub windows: Vec<Window>,
    pub mics: Vec<String>,
    /// Default input device name fetched on the background thread by [`Ui::refresh_sources`].
    pub default_mic: Option<String>,
    pub perms: Permissions,
    pub recording: Option<Recording>,
    pub countdown: Option<(Instant, u32)>,
    pub pending_area: Option<(String, [f64; 4])>,
    pub editor: Option<Box<Editor>>,
    pub export: ExportUi,
    pub toasts: Vec<Toast>,
    pub next_toast: u64,
    pub update: UpdateState,
    pub update_info: Option<UpdateInfo>,
    pub open_select: Option<&'static str>,
    pub confirm_delete: Option<ProjectDir>,
    pub handle: Option<AppHandle<Ui>>,
    pub tray: Option<Arc<std::sync::Mutex<Option<rune::Tray>>>>,
    pub tray_recording: Option<bool>,
    pub hud: Option<rune::OverlayHandle<crate::ui::hud::Hud>>,
    pub pickers: Vec<rune::OverlayHandle<crate::ui::hud::Picker>>,
    pub started: Instant,
    pub headless: bool,
    pub clock: f64,
    pub hevc_available: bool,
    /// The encoders this computer has, and the optional OpenH264 download.
    pub codecs: crate::codecs::Codecs,
    /// Cached result of whether the preferred Whisper model is downloaded and verified.
    pub caption_model_downloaded: Option<bool>,
    /// Caption model download progress (0–1) while downloading.
    pub model_download: Option<f32>,
    /// Headless scene preview of the floating recording HUD pill.
    pub hud_preview: Option<crate::ui::hud::HudMode>,
    /// Finished background jobs waiting to be applied (headless runs and tests, whose runtime
    /// doesn't drain the app handle); `poll` applies them.
    pub jobs: Arc<parking_lot::Mutex<Vec<Job>>>,
}

/// A finished background job's effect on the state.
pub type Job = Box<dyn FnOnce(&mut Ui, &mut Tx) + Send>;

impl Ui {
    pub fn new(paths: Paths) -> Self {
        paths.cleanup_legacy_beta_state();
        let settings = AppSettings::load(&paths.settings_file());
        let headless = rune::tooling::headless_run().is_some() || paths.headless;
        let screen = if settings.onboarding_done { Screen::Home } else { Screen::Onboarding };
        let mut s = Self {
            paths,
            settings,
            screen,
            onboarding_step: 0,
            settings_tab: SettingsTab::General,
            library: Vec::new(),
            thumbs: HashMap::new(),
            failed_thumbs: HashSet::new(),
            images: None,
            displays: Vec::new(),
            windows: Vec::new(),
            mics: Vec::new(),
            default_mic: None,
            perms: Permissions {
                screen: capture::Permission::Unknown,
                microphone: capture::Permission::Unknown,
                camera: capture::Permission::Unknown,
                input: capture::Permission::Unknown,
            },
            recording: None,
            countdown: None,
            pending_area: None,
            editor: None,
            export: ExportUi::default(),
            toasts: Vec::new(),
            next_toast: 1,
            update: UpdateState::Idle,
            update_info: None,
            open_select: None,
            confirm_delete: None,
            handle: None,
            tray: None,
            tray_recording: None,
            hud: None,
            pickers: Vec::new(),
            started: Instant::now(),
            headless,
            clock: 0.0,
            hevc_available: false,
            codecs: Default::default(),
            caption_model_downloaded: None,
            model_download: None,
            hud_preview: None,
            jobs: Arc::default(),
        };
        s.refresh_library();
        s
    }

    pub fn library_dir(&self) -> PathBuf {
        self.paths.library(&self.settings)
    }

    pub fn save_settings(&self) {
        let _ = self.settings.save(&self.paths.settings_file());
    }

    pub fn refresh_library(&mut self) {
        self.library = model::Library::new(self.library_dir()).list();
        let live: HashSet<&std::path::Path> = self.library.iter().map(|e| e.dir.path()).collect();
        self.thumbs.retain(|p, _| live.contains(p.as_path()));
        self.failed_thumbs.retain(|p| live.contains(p.as_path()));
    }

    /// Updates the menu bar tray title/menu whenever recording/countdown state transitions.
    pub fn sync_tray(&mut self) {
        let rec = self.recording.is_some() || self.countdown.is_some();
        if self.tray_recording == Some(rec) {
            return;
        }
        let Some(slot) = &self.tray else { return };
        if let Ok(guard) = slot.lock()
            && let Some(t) = guard.as_ref()
        {
            t.set_menu(crate::tray_menu(rec));
            t.set_title(if rec { "●" } else { "" });
            self.tray_recording = Some(rec);
        }
    }

    pub fn toast(&mut self, kind: ToastKind, title: impl Into<String>, body: impl Into<String>) {
        let id = self.next_toast;
        self.next_toast += 1;
        self.toasts.push(Toast { id, title: title.into(), body: body.into(), kind, until: self.clock + 5.0, reveal: None });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub fn toast_reveal(&mut self, title: impl Into<String>, body: impl Into<String>, path: PathBuf) {
        self.toast(ToastKind::Success, title, body);
        if let Some(t) = self.toasts.last_mut() {
            t.reveal = Some(path);
            t.until = self.clock + 8.0;
        }
    }

    /// Runs `work` on a background thread and applies `done` to the state when it finishes.
    pub fn spawn<T: Send + 'static>(&self, work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut Ui, T, &mut Tx) + Send + 'static) {
        if self.headless {
            let jobs = self.jobs.clone();
            std::thread::spawn(move || {
                let out = work();
                jobs.lock().push(Box::new(move |s: &mut Ui, tx: &mut Tx| done(s, out, tx)));
            });
            return;
        }
        match &self.handle {
            Some(h) => {
                let h = h.clone();
                std::thread::spawn(move || {
                    let out = work();
                    h.update(move |s, tx| done(s, out, tx));
                });
            }
            None => log::warn!("spawn before the app handle was set"),
        }
    }

    /// Posts state changes from a worker thread while it runs (download progress): through the
    /// app handle, or the job queue in headless runs.
    pub fn poster(&self) -> impl Fn(Job) + Send + Clone + 'static {
        let (headless, jobs, handle) = (self.headless, self.jobs.clone(), self.handle.clone());
        move |job: Job| {
            if headless {
                jobs.lock().push(job);
            } else if let Some(h) = &handle {
                h.update(move |s, tx| job(s, tx));
            }
        }
    }

    /// Applies finished background jobs queued by headless runs; true when any ran.
    pub fn apply_jobs(&mut self, tx: &mut Tx) -> bool {
        let jobs = std::mem::take(&mut *self.jobs.lock());
        let any = !jobs.is_empty();
        for job in jobs {
            job(self, tx);
        }
        any
    }

    pub fn refresh_sources(&mut self) {
        self.perms = capture::permissions();
        if self.headless {
            return;
        }
        self.spawn(
            || {
                (
                    capture::displays().unwrap_or_default(),
                    capture::windows().unwrap_or_default(),
                    capture::mic::input_devices(),
                    capture::mic::default_input_name(),
                )
            },
            |s, (d, w, m, default_mic), _| {
                s.displays = d;
                s.windows = w;
                s.mics = m;
                s.default_mic = default_mic;
            },
        );
    }

    // ---- editor ----

    pub fn open_editor(&mut self, dir: ProjectDir) {
        match OpenProject::open(dir) {
            Ok(op) => {
                let comp = op.composition();
                let pixels = Pixels::new();
                let preview = if self.headless {
                    None
                } else {
                    let px = pixels.clone();
                    match PreviewRenderer::start(&op, move |f| {
                        px.set(f.width, f.height, f.rgba);
                    }) {
                        Ok(p) => Some(p),
                        Err(e) => {
                            self.toast(ToastKind::Error, "Preview unavailable", e.to_string());
                            None
                        }
                    }
                };
                let gpu = preview.as_ref().map(|p| p.gpu().to_string()).unwrap_or_default();
                let title = TextEdit::new(&op.project.title);
                self.editor = Some(Box::new(Editor {
                    op,
                    comp,
                    preview,
                    pixels,
                    playhead: 0.0,
                    playback: None,
                    tab: Tab::Background,
                    selected: None,
                    undo: Vec::new(),
                    redo: Vec::new(),
                    last_edit: None,
                    dirty_since: None,
                    version: 1,
                    requested: None,
                    preview_px: (1280, 720),
                    timeline_w: 800.0,
                    title,
                    open_select: None,
                    preview_ms: 0.0,
                    gpu,
                    drag_origin: None,
                    captioning: None,
                }));
                self.screen = Screen::Editor;
                self.export = ExportUi::default();
            }
            Err(e) => self.toast(ToastKind::Error, "Couldn't open the recording", e.to_string()),
        }
    }

    pub fn close_editor(&mut self) {
        if let Some(ed) = self.editor.take()
            && ed.dirty_since.is_some()
        {
            let _ = ed.op.save();
        }
        self.refresh_library();
        self.screen = Screen::Home;
    }
}

impl Editor {
    /// Applies an edit to the project with undo, rebuilding the composition. `key` names the
    /// control so a continuous drag (same key within half a second) is one undo step.
    pub fn edit(&mut self, key: &'static str, f: impl FnOnce(&mut Project)) {
        let now = Instant::now();
        let continuing = self.last_edit.is_some_and(|(k, at)| k == key && now.duration_since(at).as_secs_f64() < 0.6);
        if !continuing {
            self.undo.push(self.op.project.clone());
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
            self.redo.clear();
        }
        self.last_edit = Some((key, now));
        f(&mut self.op.project);
        let dur = self.op.meta.duration;
        self.op.project.sanitize(dur);
        self.rebuild();
    }

    pub fn rebuild(&mut self) {
        self.comp = self.op.composition_from(&self.comp);
        self.version += 1;
        self.dirty_since.get_or_insert_with(Instant::now);
        self.playhead = self.playhead.clamp(0.0, self.comp.duration());
    }

    pub fn undo(&mut self) {
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.op.project, p));
            self.last_edit = None;
            self.rebuild();
        }
    }

    pub fn redo(&mut self) {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.op.project, p));
            self.last_edit = None;
            self.rebuild();
        }
    }

    pub fn seek(&mut self, t: f64) {
        self.playhead = t.clamp(0.0, self.comp.duration());
        if self.playback.is_some() {
            self.playback = Some(Playback::start(&self.op, self.playhead, self.comp.duration()));
        }
    }

    pub fn toggle_play(&mut self) {
        if self.playback.take().is_some() {
            return;
        }
        if self.playhead >= self.comp.duration() - 0.05 {
            self.playhead = 0.0;
        }
        self.playback = Some(Playback::start(&self.op, self.playhead, self.comp.duration()));
    }

    /// Asks the preview thread for the current frame if anything changed.
    pub fn request_preview(&mut self) {
        let key = (self.version, (self.playhead * 1000.0) as u64, self.preview_px);
        if self.requested == Some(key) {
            return;
        }
        self.requested = Some(key);
        if let Some(p) = &self.preview {
            let (cw, ch) = fit_size(self.comp.canvas.width, self.preview_px);
            p.request(self.comp.clone(), self.playhead, (cw, ch));
        }
    }

    /// Renders the current frame synchronously into the preview image (headless runs, where no
    /// preview thread runs).
    pub fn render_now(&mut self) {
        let Ok(mut r) = render::Renderer::new() else { return };
        let Ok(mut src) = pipeline::Sources::open(&self.op) else { return };
        r.prepare_cursors(&self.comp, Some(self.op.dir.path()));
        let st = self.comp.frame(self.playhead);
        let _ = src.seek(st.t_src, st.webcam.as_ref().map(|w| w.t));
        let (w, h) = fit_size(self.comp.canvas.width, self.preview_px);
        let (render_src, ids) = src.render_sources_and_ids(st.webcam.is_some());
        r.render_with_ids(&self.comp, &st, render_src, ids, (w, h));
        self.pixels.set(w, h, r.read_rgba());
    }

    pub fn save_if_idle(&mut self) {
        if let Some(since) = self.dirty_since
            && since.elapsed().as_secs_f64() > 0.8
        {
            self.op.project.title = self.title.text.to_string();
            let _ = self.op.save();
            self.dirty_since = None;
        }
    }
}

/// Output pixel size that fits a canvas of aspect `aspect` (width/height) into `area`.
pub fn fit_size(aspect: f64, area: (u32, u32)) -> (u32, u32) {
    let (aw, ah) = (area.0.max(64) as f64, area.1.max(64) as f64);
    let (w, h) = if aw / ah > aspect { (ah * aspect, ah) } else { (aw, aw / aspect) };
    (((w as u32) & !1).max(2), ((h as u32) & !1).max(2))
}

pub fn format_time(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0).floor() as u64;
    let s = t - m as f64 * 60.0;
    format!("{m}:{s:04.1}")
}

pub fn format_duration(t: f64) -> String {
    let t = t.max(0.0).round() as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_canvas_into_area() {
        assert_eq!(fit_size(16.0 / 9.0, (1600, 1600)), (1600, 900));
        assert_eq!(fit_size(9.0 / 16.0, (1600, 900)), (506, 900));
    }

    #[test]
    fn formats_times() {
        assert_eq!(format_time(75.25), "1:15.2");
        assert_eq!(format_duration(3725.0), "1:02:05");
        assert_eq!(format_duration(65.4), "1:05");
    }
}
