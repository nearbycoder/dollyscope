//! Linux backend: PipeWire via the ScreenCast portal on Wayland, X11 (XShm) elsewhere; PulseAudio
//! monitor sources (cpal) for system audio. (Implementation in progress.)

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
        "microphone" => "gnome-control-center",
        "camera" => "gnome-control-center",
        _ => "gnome-control-center",
    };
    let _ = std::process::Command::new(page).spawn();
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
