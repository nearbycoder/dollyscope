//! Windows backend: Windows.Graphics.Capture for the screen, WASAPI loopback (cpal) for system
//! audio, polling + a low-level keyboard hook for input. (Implementation in progress.)

use std::sync::Arc;

use crate::input::{KeyListener, Probe, RawKey};
use crate::{CaptureError, Display, Permission, Permissions, Result, ScreenStream, Sink, StreamConfig, Window};

pub fn permissions() -> Permissions {
    Permissions { screen: Permission::NotNeeded, microphone: Permission::Unknown, camera: Permission::Unknown, input: Permission::NotNeeded }
}
pub fn request_screen_permission() {}
pub fn request_input_permission() {}
pub fn request_microphone_permission() {}
pub fn open_permission_settings(which: &str) {
    let page = match which {
        "microphone" => "ms-settings:privacy-microphone",
        "camera" => "ms-settings:privacy-webcam",
        _ => "ms-settings:privacy",
    };
    let _ = std::process::Command::new("cmd").args(["/C", "start", "", page]).spawn();
}
pub fn displays() -> Result<Vec<Display>> {
    Err(CaptureError::Unavailable("screen capture is not available in this build".into()))
}
pub fn windows() -> Result<Vec<Window>> {
    Ok(Vec::new())
}
pub fn start_screen(_cfg: &StreamConfig, _sink: Arc<dyn Sink>) -> Result<Box<dyn ScreenStream>> {
    Err(CaptureError::Unavailable("screen capture is not available in this build".into()))
}
pub fn input_probe() -> Option<Box<dyn Probe>> {
    None
}
pub fn key_listener(_cb: Box<dyn Fn(RawKey) + Send>) -> Option<Box<dyn KeyListener>> {
    None
}
pub fn key_listener_needs_permission() -> bool {
    false
}
