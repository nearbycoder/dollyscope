//! Windows backend: Windows.Graphics.Capture for the screen (system audio is a WASAPI loopback in
//! the recorder), GetCursorPos/GetAsyncKeyState polling for the pointer and buttons, the cursor
//! handle's bitmaps for its shape, and a low-level keyboard hook for keys.
//!
//! The process is made per-monitor DPI aware (v2), so every desktop coordinate here (displays,
//! windows, the pointer) is in physical pixels of the virtual screen and a display's scale is its
//! DPI / 96. The pure parts (frame math, CPU scaling, cursor bitmaps, key names) live in
//! `win_logic`, where they are tested on any OS.

#![allow(unsafe_code)]

mod desktop;
mod keys;
mod pointer;
mod screen;

use std::sync::Once;

use ::windows::Win32::Foundation::ERROR_SUCCESS;
use ::windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
use ::windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use ::windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext, SetThreadDpiAwarenessContext,
};
use ::windows::Win32::UI::Shell::ShellExecuteW;
use ::windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use ::windows::core::{HSTRING, PCWSTR, w};

pub use desktop::{displays, windows};
pub use keys::{key_listener, key_listener_needs_permission};
pub use pointer::input_probe;
pub use screen::start_screen;

use crate::win_logic;
use crate::{Permission, Permissions};

// ---- DPI awareness ----

/// Makes the process per-monitor DPI aware (v2), once. It fails harmlessly when the manifest or
/// the UI toolkit set the awareness first (winit asks for the same mode).
fn ensure_dpi_awareness() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: takes a constant context; failing leaves the process as it was.
        let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    });
}

/// Per-monitor-v2 DPI awareness for the current thread until dropped, so Win32 calls made
/// meanwhile see physical pixels whatever the process-wide mode ended up being. The previous
/// mode comes back on drop, which matters on the UI thread: a window takes its DPI mode from
/// the thread that creates it.
struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    fn per_monitor() -> Self {
        ensure_dpi_awareness();
        // SAFETY: takes a constant context and returns the thread's previous one (null on failure).
        DpiScope(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: restores the context SetThreadDpiAwarenessContext returned on this thread.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

// ---- permissions ----

/// Screen capture and keyboard hooks need no permission on Windows; the microphone and camera
/// follow the Privacy & security switches.
pub fn permissions() -> Permissions {
    Permissions { screen: Permission::NotNeeded, microphone: consent("microphone"), camera: consent("webcam"), input: Permission::NotNeeded }
}

pub fn request_screen_permission() {}

pub fn request_input_permission() {}

/// Windows has no consent prompt for desktop apps: the microphone just works unless a switch in
/// Settings turned it off, so a denial is answered by opening that page.
pub fn request_microphone_permission() {
    if consent("microphone") == Permission::Denied {
        open_permission_settings("microphone");
    }
}

pub fn open_permission_settings(which: &str) {
    let uri = win_logic::settings_uri(which);
    // ShellExecute may load COM shell extensions, so it runs on a short-lived thread with COM
    // initialized, which also keeps the caller from waiting on the shell.
    let _ = std::thread::Builder::new().name("dollyscope-settings".into()).spawn(move || {
        // SAFETY: initializes COM for this thread only; balanced below.
        let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
        // SAFETY: every string outlives the call; no window owns the request.
        let shown = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(uri), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
        if com {
            // SAFETY: balances the CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
        // ShellExecute reports success with a value above 32.
        if shown.0 as usize <= 32 {
            let _ = std::process::Command::new("explorer.exe").arg(uri).spawn();
        }
    });
}

/// The privacy switch for a capability (`microphone`, `webcam`): device-wide, the user's, and
/// the user's "let desktop apps access" one.
fn consent(capability: &str) -> Permission {
    let key = format!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{capability}");
    let device = registry_value(HKEY_LOCAL_MACHINE, &key);
    let user = registry_value(HKEY_CURRENT_USER, &key);
    let desktop_apps = registry_value(HKEY_CURRENT_USER, &format!(r"{key}\NonPackaged"));
    win_logic::consent(&[device.as_deref(), user.as_deref(), desktop_apps.as_deref()])
}

/// The `Value` string under `root\key`, if there is one.
fn registry_value(root: HKEY, key: &str) -> Option<String> {
    let mut buf = [0u16; 64];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: `buf` is writable for `bytes` bytes; RegGetValueW writes at most that many and
    // stores how many it wrote in `bytes`.
    let err = unsafe { RegGetValueW(root, &HSTRING::from(key), w!("Value"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut bytes)) };
    (err == ERROR_SUCCESS).then(|| win_logic::from_wide(&buf[..(bytes as usize / 2).min(buf.len())]))
}
