//! Capture: the screen (ScreenCaptureKit on macOS, Windows.Graphics.Capture on Windows, PipeWire
//! via the desktop portal on Wayland and X11 elsewhere on Linux), system audio, the microphone,
//! the camera, and the pointer/click/key log — and the [`Recorder`] that ties them into a project.
//!
//! Every track is stamped on one monotonic clock ([`clock::now`]), the same clock the OS stamps
//! captured frames with, so tracks line up without guesswork.

pub mod activity;
#[cfg(feature = "recorder")]
pub mod camera;
pub mod clock;
pub mod input;
#[cfg(feature = "recorder")]
pub mod mic;
#[cfg(feature = "recorder")]
pub mod recorder;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as platform;

#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as platform;
#[cfg(any(windows, test))]
mod win_logic;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(any(target_os = "linux", test))]
mod linux_logic;

use std::sync::Arc;

#[cfg(feature = "recorder")]
pub use recorder::{Recorder, RecorderStatus, RecordingRequest};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("Screen recording permission is needed. {0}")]
    Permission(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("capture failed: {0}")]
    Failed(String),
    #[cfg(feature = "recorder")]
    #[error(transparent)]
    Media(#[from] media::MediaError),
    #[error(transparent)]
    Model(#[from] model::ModelError),
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, CaptureError>;

/// A display, in the desktop's global coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    pub id: String,
    pub name: String,
    /// Bounds in logical points (macOS) or physical pixels (Windows, X11).
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Device pixels per logical point.
    pub scale: f64,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Display(String),
    Window(u64),
    /// A rectangle on a display, in that display's local coordinates (same units as its bounds).
    Area {
        display: String,
        rect: [f64; 4],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Granted,
    Denied,
    /// Not asked yet (or the OS doesn't say).
    Unknown,
    /// No permission concept on this platform/desktop.
    NotNeeded,
}

/// Permissions the onboarding walks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permissions {
    pub screen: Permission,
    pub microphone: Permission,
    pub camera: Permission,
    /// Keystroke capture (macOS Input Monitoring).
    pub input: Permission,
}

pub fn permissions() -> Permissions {
    platform::permissions()
}

/// Asks the OS for screen-recording access (shows the system prompt or opens System Settings).
pub fn request_screen_permission() {
    platform::request_screen_permission()
}

/// Asks for keystroke access (macOS Input Monitoring).
pub fn request_input_permission() {
    platform::request_input_permission()
}

/// Asks for microphone access.
pub fn request_microphone_permission() {
    platform::request_microphone_permission()
}

/// Asks for camera access (macOS shows its prompt; elsewhere this opens the settings page when the
/// camera was turned off for apps).
pub fn request_camera_permission() {
    #[cfg(target_os = "macos")]
    platform::request_camera_permission();
    #[cfg(not(target_os = "macos"))]
    if permissions().camera == Permission::Denied {
        platform::open_permission_settings("camera");
    }
}

/// Opens the OS settings page for a permission.
pub fn open_permission_settings(which: &str) {
    platform::open_permission_settings(which)
}

pub fn displays() -> Result<Vec<Display>> {
    platform::displays()
}

pub fn windows() -> Result<Vec<Window>> {
    platform::windows()
}

/// Short platform name stored in recordings.
pub fn platform_name() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(target_os = "windows") {
        "windows"
    } else {
        "linux"
    }
}

/// A captured frame in system memory, valid for the duration of the callback.
pub struct Frame<'a> {
    /// Seconds on [`clock::now`]'s clock.
    pub time: f64,
    pub width: u32,
    pub height: u32,
    pub data: FrameData<'a>,
}

pub enum FrameData<'a> {
    Nv12 { y: &'a [u8], y_stride: usize, uv: &'a [u8], uv_stride: usize },
    Bgra { data: &'a [u8], stride: usize },
}

/// Where captured frames, system audio and cursor metadata go.
pub trait Sink: Send + Sync + 'static {
    /// Lock-free hint checked before expensive GPU readbacks or CPU scaling: returns false while
    /// startup is still rebasing the clock or the recording is paused.
    fn is_accepting(&self) -> bool {
        true
    }
    fn frame(&self, frame: Frame<'_>);
    /// Interleaved float samples at `rate` Hz; `time` is the first sample's capture time.
    fn system_audio(&self, samples: &[f32], channels: u16, rate: u32, time: f64);
    /// Pointer position from the capture itself (Wayland cursor metadata), in video pixels.
    fn cursor(&self, _time: f64, _x: f32, _y: f32) {}
    fn error(&self, message: String);
}

/// How captured video pixels relate to the desktop, for mapping the pointer into the video.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    /// Top-left of the captured area in global desktop coordinates.
    pub origin_x: f64,
    pub origin_y: f64,
    /// Video pixels per desktop unit.
    pub scale_x: f64,
    pub scale_y: f64,
}

impl Geometry {
    pub fn map(&self, x: f64, y: f64) -> (f32, f32) {
        (((x - self.origin_x) * self.scale_x) as f32, ((y - self.origin_y) * self.scale_y) as f32)
    }
}

/// What to capture.
#[derive(Debug, Clone)]
pub struct StreamConfig {
    pub target: Target,
    pub fps: u32,
    /// Cap on the longer side of the video (0 = native).
    pub max_long_side: u32,
    pub system_audio: bool,
}

/// A running screen capture.
pub trait ScreenStream: Send {
    /// Video frame size.
    fn size(&self) -> (u32, u32);
    /// Live mapping from desktop coordinates to video pixels (window capture updates it as the
    /// window moves).
    fn geometry(&self) -> Arc<std::sync::Mutex<Geometry>>;
    /// Human-readable description of what's captured.
    fn describe(&self) -> model::SourceKind;
    /// Device pixels per logical point of the captured display.
    fn display_scale(&self) -> f64;
    /// Whether the desktop reports clicks to apps (false on Wayland).
    fn clicks_observable(&self) -> bool {
        true
    }
    fn stop(self: Box<Self>) -> Result<()>;
}

/// Starts capturing the screen into `sink`.
pub fn start_screen(config: &StreamConfig, sink: Arc<dyn Sink>) -> Result<Box<dyn ScreenStream>> {
    platform::start_screen(config, sink)
}
