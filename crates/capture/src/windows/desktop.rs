//! Monitors and top-level windows, in physical pixels of the virtual screen.

use std::collections::HashMap;
use std::mem::size_of;

use ::windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_TYPE,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};
use ::windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, FALSE, HWND, LPARAM, LUID, RECT, TRUE};
use ::windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use ::windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use ::windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use ::windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use ::windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, MONITORINFOF_PRIMARY, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use ::windows::core::{BOOL, PWSTR};

use super::DpiScope;
use crate::win_logic::{self, from_wide};
use crate::{CaptureError, Display, Result, Window};

/// A monitor as the capture backend needs it.
#[derive(Debug, Clone)]
pub(super) struct Monitor {
    /// The HMONITOR (handles aren't `Send`, so it travels as a number).
    pub handle: usize,
    /// GDI device name, e.g. `\\.\DISPLAY1`: the display's id.
    pub device: String,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    pub primary: bool,
}

pub fn displays() -> Result<Vec<Display>> {
    let _dpi = DpiScope::per_monitor();
    Ok(monitors()
        .into_iter()
        .map(|m| Display {
            id: m.device,
            name: m.name,
            x: m.x as f64,
            y: m.y as f64,
            width: m.width as f64,
            height: m.height as f64,
            scale: m.scale,
            primary: m.primary,
        })
        .collect())
}

/// The monitor with this id, else the primary one (macOS falls back to the first display too).
/// Callers hold a [`DpiScope`].
pub(super) fn find_monitor(id: &str) -> Option<Monitor> {
    let list = monitors();
    let i = list.iter().position(|m| m.device == id).unwrap_or(0);
    list.into_iter().nth(i)
}

/// Every monitor, primary first, named.
fn monitors() -> Vec<Monitor> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback runs only during this call, while `handles` is alive and unborrowed.
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(collect_monitor), LPARAM(&mut handles as *mut Vec<HMONITOR> as isize)) };
    let names = monitor_names();
    let mut list: Vec<(Monitor, Option<String>, bool)> = handles
        .into_iter()
        .filter_map(monitor)
        .map(|m| {
            let (friendly, internal) = names.get(&m.device).cloned().unwrap_or((None, false));
            (m, friendly, internal)
        })
        .collect();
    list.sort_by_key(|(m, ..)| !m.primary);
    let labels = win_logic::display_names(&list.iter().map(|(_, f, i)| (f.clone(), *i)).collect::<Vec<_>>());
    list.into_iter().zip(labels).map(|((m, ..), name)| Monitor { name, ..m }).collect()
}

unsafe extern "system" fn collect_monitor(monitor: HMONITOR, _dc: HDC, _rect: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Vec` monitors() handed to EnumDisplayMonitors, alive for the call.
    unsafe { (*(data.0 as *mut Vec<HMONITOR>)).push(monitor) };
    TRUE
}

fn monitor(handle: HMONITOR) -> Option<Monitor> {
    let mut info = MONITORINFOEXW { monitorInfo: MONITORINFO { cbSize: size_of::<MONITORINFOEXW>() as u32, ..Default::default() }, ..Default::default() };
    // SAFETY: MONITORINFOEXW starts with MONITORINFO, and cbSize tells GetMonitorInfoW it may fill
    // the extended struct.
    if !unsafe { GetMonitorInfoW(handle, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>()) }.as_bool() {
        return None;
    }
    let r = info.monitorInfo.rcMonitor;
    Some(Monitor {
        handle: handle.0 as usize,
        device: from_wide(&info.szDevice),
        name: String::new(),
        x: r.left,
        y: r.top,
        width: (r.right - r.left).max(0) as u32,
        height: (r.bottom - r.top).max(0) as u32,
        scale: monitor_scale(handle),
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    })
}

fn monitor_scale(monitor: HMONITOR) -> f64 {
    let (mut x, mut y) = (0u32, 0u32);
    // SAFETY: plain out-parameters.
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }.map_or(1.0, |_| win_logic::dpi_scale(x))
}

fn info_header(kind: DISPLAYCONFIG_DEVICE_INFO_TYPE, size: usize, adapter: LUID, id: u32) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: kind, size: size as u32, adapterId: adapter, id }
}

/// Each active display's friendly monitor name and whether it is a laptop panel, by GDI device
/// name. Empty when the display configuration can't be read (names then fall back).
fn monitor_names() -> HashMap<String, (Option<String>, bool)> {
    let mut out = HashMap::new();
    let (mut path_count, mut mode_count) = (0u32, 0u32);
    // SAFETY: plain out-parameters.
    if unsafe { GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count) } != ERROR_SUCCESS {
        return out;
    }
    let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
    let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
    // SAFETY: the arrays hold as many elements as the counts say; QueryDisplayConfig lowers the
    // counts to what it wrote.
    let err = unsafe { QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut path_count, paths.as_mut_ptr(), &mut mode_count, modes.as_mut_ptr(), None) };
    if err != ERROR_SUCCESS {
        return out;
    }
    for path in paths.iter().take(path_count as usize) {
        let (source_info, target_info) = (path.sourceInfo, path.targetInfo);
        let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
            header: info_header(
                DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>(),
                source_info.adapterId,
                source_info.id,
            ),
            ..Default::default()
        };
        // SAFETY: the header starts `source` and its type and size describe the whole struct.
        if unsafe { DisplayConfigGetDeviceInfo((&mut source as *mut DISPLAYCONFIG_SOURCE_DEVICE_NAME).cast()) } != 0 {
            continue;
        }
        let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
            header: info_header(
                DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>(),
                target_info.adapterId,
                target_info.id,
            ),
            ..Default::default()
        };
        // SAFETY: as above, for `target`.
        let named = unsafe { DisplayConfigGetDeviceInfo((&mut target as *mut DISPLAYCONFIG_TARGET_DEVICE_NAME).cast()) } == 0;
        let friendly = named.then(|| from_wide(&target.monitorFriendlyDeviceName)).filter(|n| !n.trim().is_empty());
        let tech = target_info.outputTechnology;
        let internal = tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
            || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
            || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED;
        out.insert(from_wide(&source.viewGdiDeviceName), (friendly, internal));
    }
    out
}

// ---- windows ----

/// Visible, titled, top-level app windows other than our own, front to back.
pub fn windows() -> Result<Vec<Window>> {
    let _dpi = DpiScope::per_monitor();
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: the callback runs only during this call, while `handles` is alive and unborrowed.
    unsafe { EnumWindows(Some(collect_window), LPARAM(&mut handles as *mut Vec<HWND> as isize)) }
        .map_err(|e| CaptureError::Failed(format!("listing windows: {e}")))?;
    let me = std::process::id();
    Ok(handles.into_iter().filter_map(|h| capturable(h, me)).collect())
}

unsafe extern "system" fn collect_window(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Vec` windows() handed to EnumWindows, alive for the call.
    unsafe { (*(data.0 as *mut Vec<HWND>)).push(hwnd) };
    TRUE
}

fn capturable(hwnd: HWND, me: u32) -> Option<Window> {
    // SAFETY (both calls): any handle value is accepted; one that closed since the enumeration
    // just makes them fail.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
        return None;
    }
    // SAFETY: as above; reads the extended style (0 if the window is gone).
    let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    let has = |flag: u32| ex & flag != 0;
    if has(WS_EX_TOOLWINDOW.0) || (has(WS_EX_NOACTIVATE.0) && !has(WS_EX_APPWINDOW.0)) || is_cloaked(hwnd) {
        return None;
    }
    // Our own windows are skipped before anything sends them a message from this thread.
    let pid = process_id(hwnd);
    if pid == 0 || pid == me || win_logic::is_shell_window_class(&class_name(hwnd)) {
        return None;
    }
    let title = window_title(hwnd);
    let r = window_bounds(hwnd)?;
    let (width, height) = ((r.right - r.left) as f64, (r.bottom - r.top) as f64);
    if title.trim().is_empty() || !win_logic::big_enough(width, height) {
        return None;
    }
    Some(Window { id: hwnd.0 as usize as u64, app: app_name(hwnd, pid), title, x: r.left as f64, y: r.top as f64, width, height })
}

/// Hidden UWP shells and windows on other virtual desktops are "cloaked": present but not shown.
fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: DWMWA_CLOAKED writes one DWORD into `cloaked`.
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), size_of::<u32>() as u32) }.is_ok() && cloaked != 0
}

fn process_id(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: plain out-parameter.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    // SAFETY: writes at most `buf.len()` units, returning how many.
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())])
}

fn window_title(hwnd: HWND) -> String {
    // SAFETY: plain handle.
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    // SAFETY: writes at most `buf.len()` units, returning how many (without the NUL).
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..(n.max(0) as usize).min(buf.len())])
}

/// A window's visible bounds without the invisible resize borders, which is what
/// Windows.Graphics.Capture frames.
pub(super) fn window_bounds(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: DWMWA_EXTENDED_FRAME_BOUNDS writes one RECT into `r` (in physical pixels).
    let dwm = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut r as *mut RECT).cast(), size_of::<RECT>() as u32) };
    if dwm.is_ok() && r.right > r.left && r.bottom > r.top {
        return Some(r);
    }
    // SAFETY: writes one RECT into `r`.
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    (r.right > r.left && r.bottom > r.top).then_some(r)
}

/// The app and title shown for a window recording.
pub(super) fn window_labels(hwnd: HWND) -> (String, String) {
    (app_name(hwnd, process_id(hwnd)), window_title(hwnd))
}

/// The scale of the display a window is (mostly) on.
pub(super) fn window_scale(hwnd: HWND) -> f64 {
    // SAFETY: plain handle; MONITOR_DEFAULTTONEAREST always yields a monitor.
    monitor_scale(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
}

/// The app's executable name. UWP apps are framed by ApplicationFrameHost; their own process owns
/// a child window of the frame.
fn app_name(hwnd: HWND, pid: u32) -> String {
    let name = process_name(pid).unwrap_or_default();
    if name.eq_ignore_ascii_case("ApplicationFrameHost")
        && let Some(inner) = child_process(hwnd, pid).and_then(process_name)
    {
        return inner;
    }
    name
}

fn process_name(pid: u32) -> Option<String> {
    // SAFETY: returns an owned handle, closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` holds `len` units; the call stores how many it wrote in `len`.
    let ok = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.is_ok();
    // SAFETY: `process` is open and not used afterwards.
    let _ = unsafe { CloseHandle(process) };
    ok.then(|| win_logic::exe_stem(&String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())])))
}

/// A process other than `host` that owns a child window of `hwnd`.
fn child_process(hwnd: HWND, host: u32) -> Option<u32> {
    let mut found = (host, 0u32);
    // SAFETY: the callback runs only during this call, while `found` is alive and unborrowed.
    let _ = unsafe { EnumChildWindows(Some(hwnd), Some(other_process), LPARAM(&mut found as *mut (u32, u32) as isize)) };
    (found.1 != 0).then_some(found.1)
}

unsafe extern "system" fn other_process(child: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `(host, found)` pair child_process() handed to EnumChildWindows.
    let found = unsafe { &mut *(data.0 as *mut (u32, u32)) };
    let pid = process_id(child);
    if pid != 0 && pid != found.0 {
        found.1 = pid;
        return FALSE;
    }
    TRUE
}
