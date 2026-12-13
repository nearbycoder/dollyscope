//! Linux backend. On Wayland (with the `pipewire` feature) the xdg-desktop-portal ScreenCast
//! interface picks a monitor or window and PipeWire delivers its frames and pointer position; on
//! X11 the screen is grabbed with MIT-SHM (or plain GetImage), the pointer and its shape come from
//! QueryPointer and XFixes, and keys from polling the keymap. System audio, in either session, is
//! the default output's PipeWire monitor (`system_audio.rs`, used by `mic.rs`). The
//! OS-independent parts live in `linux_logic.rs`.

#[cfg(feature = "pipewire")]
pub(crate) mod system_audio;
#[cfg(feature = "pipewire")]
mod wayland;
mod x11;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

#[cfg(feature = "pipewire")]
pub(crate) fn init_pipewire() {
    static PW_INIT: std::sync::Once = std::sync::Once::new();
    PW_INIT.call_once(pipewire::init);
}

use crate::input::{KeyListener, Probe, RawKey};
use crate::linux_logic::{SessionKind, detect_session};
use crate::{CaptureError, Display, Permission, Permissions, Result, ScreenStream, Sink, StreamConfig, Window};

/// The display server to capture from, read from the environment each time (cheap, and correct
/// if the app is started before the session variables are final).
fn session() -> SessionKind {
    let var = |k: &str| std::env::var(k).ok();
    detect_session(var("WAYLAND_DISPLAY").as_deref(), var("XDG_SESSION_TYPE").as_deref(), var("DISPLAY").as_deref(), cfg!(feature = "pipewire"))
}

fn no_session() -> CaptureError {
    let on_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    if on_wayland && !cfg!(feature = "pipewire") {
        CaptureError::Unavailable("This is a Wayland session, but this build has no Wayland screen capture and there's no X11 DISPLAY to fall back to.".into())
    } else {
        CaptureError::Unavailable("No graphical session found: neither WAYLAND_DISPLAY nor DISPLAY is set.".into())
    }
}

pub fn permissions() -> Permissions {
    let screen = match session() {
        // The portal asks every time a recording starts (unless the user let it remember).
        SessionKind::Wayland | SessionKind::None => Permission::Unknown,
        SessionKind::X11 => Permission::NotNeeded,
    };
    Permissions { screen, microphone: Permission::Unknown, camera: Permission::Unknown, input: Permission::NotNeeded }
}

/// Nothing to ask ahead of time: X11 has no screen permission and the Wayland portal asks when a
/// recording starts.
pub fn request_screen_permission() {}

pub fn request_input_permission() {}

pub fn request_microphone_permission() {}

/// Best effort: Linux has no standard settings URI, so this opens GNOME's privacy panel when
/// GNOME Settings is installed and does nothing otherwise.
pub fn open_permission_settings(_which: &str) {
    let Some(program) = find_program("gnome-control-center") else { return };
    let child = Command::new(program).arg("privacy").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Ok(mut child) = child {
        // Reap it when it exits so it doesn't linger as a zombie.
        let _ = std::thread::Builder::new().name("dollyscope-settings".into()).spawn(move || {
            let _ = child.wait();
        });
    }
}

fn find_program(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(name)).find(|p| p.is_file())
}

pub fn displays() -> Result<Vec<Display>> {
    match session() {
        #[cfg(feature = "pipewire")]
        SessionKind::Wayland => Ok(wayland::displays()),
        SessionKind::X11 => x11::displays(),
        _ => Err(no_session()),
    }
}

pub fn windows() -> Result<Vec<Window>> {
    match session() {
        // Wayland apps can't list other apps' windows: the portal's own picker chooses one.
        SessionKind::Wayland => Ok(Vec::new()),
        SessionKind::X11 => x11::windows(),
        SessionKind::None => Err(no_session()),
    }
}

/// Starts capturing. On Wayland this blocks while the portal's picker is open (until the user
/// shares a screen or window, or cancels), so call it off the UI thread.
pub fn start_screen(cfg: &StreamConfig, sink: Arc<dyn Sink>) -> Result<Box<dyn ScreenStream>> {
    match session() {
        #[cfg(feature = "pipewire")]
        SessionKind::Wayland => wayland::start_screen(cfg, sink),
        SessionKind::X11 => x11::start_screen(cfg, sink),
        _ => Err(no_session()),
    }
}

/// The pointer and its shape (X11 only: Wayland doesn't let apps read the global pointer; the
/// capture's cursor metadata reports it instead, through [`Sink::cursor`]).
pub fn input_probe() -> Option<Box<dyn Probe>> {
    match session() {
        SessionKind::X11 => x11::input_probe(),
        _ => None,
    }
}

/// Keys (X11 only: Wayland has no way for an app to observe global key presses).
pub fn key_listener(cb: Box<dyn Fn(RawKey) + Send>) -> Option<Box<dyn KeyListener>> {
    match session() {
        SessionKind::X11 => x11::key_listener(cb),
        _ => None,
    }
}

pub fn key_listener_needs_permission() -> bool {
    false
}
