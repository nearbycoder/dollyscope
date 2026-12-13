//! macOS: ScreenCaptureKit for the screen and system audio, CoreGraphics for the pointer and
//! buttons, a listen-only event tap for keys (Input Monitoring), NSCursor for the cursor shape.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};

use crossbeam_channel::{RecvTimeoutError, Sender, bounded};
use model::{CursorKind, Mods, SourceKind};
use screencapturekit::cm::{CMSampleBufferExt, SCFrameStatus};
use screencapturekit::cv::CVPixelBufferLockFlags;
use screencapturekit::error::SCError;
use screencapturekit::prelude::*;
use screencapturekit::stream::delegate_trait::SCStreamDelegateTrait;

use crate::input::{KeyListener, Probe, RawKey, ShapeSample};
use crate::{CaptureError, Display, Frame, FrameData, Geometry, Permission, Permissions, Result, ScreenStream, Sink, StreamConfig, Target, Window};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CGPoint {
    x: f64,
    y: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CGSize {
    width: f64,
    height: f64,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CGRectRaw {
    origin: CGPoint,
    size: CGSize,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
    fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsBuiltin(display: u32) -> bool;
    fn CGDisplayCopyDisplayMode(display: u32) -> *mut c_void;
    fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
    fn CGDisplayModeGetWidth(mode: *mut c_void) -> usize;
    fn CGDisplayModeRelease(mode: *mut c_void);
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *const c_void;
    fn CGRectMakeWithDictionaryRepresentation(dict: *const c_void, rect: *mut CGRectRaw) -> bool;
    fn CGEventTapCreate(tap: u32, place: u32, options: u32, mask: u64, callback: TapCallback, user: *mut c_void) -> *mut c_void;
    fn CGEventTapEnable(tap: *mut c_void, enable: bool);
    fn CGEventGetIntegerValueField(event: *mut c_void, field: u32) -> i64;
    fn CGEventGetFlags(event: *mut c_void) -> u64;
    fn CGEventKeyboardGetUnicodeString(event: *mut c_void, max: usize, actual: *mut usize, chars: *mut u16);
    static kCGWindowBounds: *const c_void;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
    fn CFArrayGetCount(a: *const c_void) -> isize;
    fn CFArrayGetValueAtIndex(a: *const c_void, i: isize) -> *const c_void;
    fn CFDictionaryGetValue(d: *const c_void, key: *const c_void) -> *const c_void;
    fn CFMachPortCreateRunLoopSource(alloc: *const c_void, port: *mut c_void, order: isize) -> *mut c_void;
    fn CFRunLoopGetCurrent() -> *mut c_void;
    fn CFRunLoopAddSource(rl: *mut c_void, source: *mut c_void, mode: *const c_void);
    fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after_source_handled: u8) -> i32;
    fn CFRunLoopStop(rl: *mut c_void);
    static kCFRunLoopCommonModes: *const c_void;
    static kCFRunLoopDefaultMode: *const c_void;
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}

type TapCallback = extern "C" fn(proxy: *mut c_void, kind: u32, event: *mut c_void, user: *mut c_void) -> *mut c_void;

// ---- permissions ----

fn av_status(media: &str) -> Permission {
    use objc2::msg_send;
    use objc2::runtime::AnyClass;
    use objc2_foundation::NSString;
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return Permission::Unknown };
    let ty = NSString::from_str(media);
    let status: isize = unsafe { msg_send![cls, authorizationStatusForMediaType: &*ty] };
    match status {
        3 => Permission::Granted,
        1 | 2 => Permission::Denied,
        _ => Permission::Unknown,
    }
}

pub fn permissions() -> Permissions {
    Permissions {
        screen: if unsafe { CGPreflightScreenCaptureAccess() } { Permission::Granted } else { Permission::Unknown },
        microphone: av_status("soun"),
        camera: av_status("vide"),
        input: if unsafe { CGPreflightListenEventAccess() } { Permission::Granted } else { Permission::Unknown },
    }
}

pub fn request_screen_permission() {
    if !unsafe { CGRequestScreenCaptureAccess() } {
        open_permission_settings("screen");
    }
}

pub fn request_input_permission() {
    if !unsafe { CGRequestListenEventAccess() } {
        open_permission_settings("input");
    }
}

pub fn request_microphone_permission() {
    use objc2::msg_send;
    use objc2::runtime::AnyClass;
    use objc2_foundation::NSString;
    if av_status("soun") == Permission::Denied {
        open_permission_settings("microphone");
        return;
    }
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return };
    let ty = NSString::from_str("soun");
    let block = block2::RcBlock::new(|_granted: objc2::runtime::Bool| {});
    let _: () = unsafe { msg_send![cls, requestAccessForMediaType: &*ty, completionHandler: &*block] };
}

/// Shows macOS's camera prompt (or the settings page once it was declined).
pub fn request_camera_permission() {
    use objc2::msg_send;
    use objc2::runtime::AnyClass;
    use objc2_foundation::NSString;
    if av_status("vide") == Permission::Denied {
        open_permission_settings("camera");
        return;
    }
    let Some(cls) = AnyClass::get(c"AVCaptureDevice") else { return };
    let ty = NSString::from_str("vide");
    let block = block2::RcBlock::new(|_granted: objc2::runtime::Bool| {});
    let _: () = unsafe { msg_send![cls, requestAccessForMediaType: &*ty, completionHandler: &*block] };
}

pub fn open_permission_settings(which: &str) {
    let pane = match which {
        "screen" => "Privacy_ScreenCapture",
        "microphone" => "Privacy_Microphone",
        "camera" => "Privacy_Camera",
        "input" => "Privacy_ListenEvent",
        _ => "Privacy",
    };
    let _ = std::process::Command::new("open").arg(format!("x-apple.systempreferences:com.apple.preference.security?{pane}")).spawn();
}

// ---- displays and windows ----

fn display_scale(id: u32) -> f64 {
    unsafe {
        let mode = CGDisplayCopyDisplayMode(id);
        if mode.is_null() {
            return 1.0;
        }
        let (px, pt) = (CGDisplayModeGetPixelWidth(mode), CGDisplayModeGetWidth(mode));
        CGDisplayModeRelease(mode);
        if pt == 0 { 1.0 } else { px as f64 / pt as f64 }
    }
}

fn content() -> Result<SCShareableContent> {
    SCShareableContent::get().map_err(|e| {
        if unsafe { CGPreflightScreenCaptureAccess() } {
            CaptureError::Failed(format!("{e:?}"))
        } else {
            CaptureError::Permission("Allow Dollyscope in System Settings → Privacy & Security → Screen & System Audio Recording.".into())
        }
    })
}

fn describe_display(d: &SCDisplay, index: usize) -> Display {
    let id = d.display_id();
    let f = d.frame();
    let name = if unsafe { CGDisplayIsBuiltin(id) } { "Built-in Display".to_string() } else { format!("Display {}", index + 1) };
    Display {
        id: id.to_string(),
        name,
        x: f.origin.x,
        y: f.origin.y,
        width: f.size.width,
        height: f.size.height,
        scale: display_scale(id),
        primary: id == unsafe { CGMainDisplayID() },
    }
}

pub fn displays() -> Result<Vec<Display>> {
    let c = content()?;
    let mut out: Vec<Display> = c.displays().iter().enumerate().map(|(i, d)| describe_display(d, i)).collect();
    out.sort_by_key(|d| !d.primary);
    Ok(out)
}

pub fn windows() -> Result<Vec<Window>> {
    let c = content()?;
    let me = std::process::id() as i32;
    let mut out = Vec::new();
    for w in c.windows() {
        let f = w.frame();
        let Some(app) = w.owning_application() else { continue };
        if app.process_id() == me || w.window_layer() != 0 || !w.is_on_screen() || f.size.width < 80.0 || f.size.height < 60.0 {
            continue;
        }
        let name = app.application_name();
        if name.is_empty() || name == "Window Server" || name == "Dock" {
            continue;
        }
        out.push(Window {
            id: w.window_id() as u64,
            app: name,
            title: w.title().unwrap_or_default(),
            x: f.origin.x,
            y: f.origin.y,
            width: f.size.width,
            height: f.size.height,
        });
    }
    Ok(out)
}

fn window_bounds(id: u32) -> Option<CGRectRaw> {
    unsafe {
        // kCGWindowListOptionIncludingWindow = 1 << 3
        let arr = CGWindowListCopyWindowInfo(1 << 3, id);
        if arr.is_null() {
            return None;
        }
        let mut out = None;
        if CFArrayGetCount(arr) > 0 {
            let dict = CFArrayGetValueAtIndex(arr, 0);
            let bounds = CFDictionaryGetValue(dict, kCGWindowBounds);
            let mut r = CGRectRaw::default();
            if !bounds.is_null() && CGRectMakeWithDictionaryRepresentation(bounds, &mut r) {
                out = Some(r);
            }
        }
        CFRelease(arr);
        out
    }
}

// ---- screen capture ----

struct Handler {
    sink: Arc<dyn Sink>,
    audio_buf: Mutex<Vec<f32>>,
}

struct StreamDelegate {
    sink: Arc<dyn Sink>,
}

impl SCStreamDelegateTrait for StreamDelegate {
    fn did_stop_with_error(&self, error: SCError) {
        self.sink.error(format!("screen capture stopped: {error}"));
    }
}

impl SCStreamOutputTrait for Handler {
    fn did_output_sample_buffer(&self, sample: CMSampleBuffer, kind: SCStreamOutputType) {
        if !self.sink.is_accepting() {
            return;
        }
        let time = sample.presentation_timestamp().as_seconds().unwrap_or_else(crate::clock::now);
        match kind {
            SCStreamOutputType::Screen => {
                if !sample.frame_status().is_some_and(|s| matches!(s, SCFrameStatus::Complete)) {
                    return;
                }
                let Some(pb) = sample.pixel_buffer() else { return };
                let Ok(g) = pb.lock(CVPixelBufferLockFlags::READ_ONLY) else { return };
                let (w, h) = (g.width() as u32, g.height() as u32);
                if g.plane_count() >= 2 {
                    let (Some(py), Some(puv)) = (g.base_address_of_plane(0), g.base_address_of_plane(1)) else { return };
                    let (ys, uvs) = (g.bytes_per_row_of_plane(0), g.bytes_per_row_of_plane(1));
                    let (yh, uvh) = (g.height_of_plane(0), g.height_of_plane(1));
                    let y = unsafe { std::slice::from_raw_parts(py, ys * yh) };
                    let uv = unsafe { std::slice::from_raw_parts(puv, uvs * uvh) };
                    self.sink.frame(Frame { time, width: w, height: h, data: FrameData::Nv12 { y, y_stride: ys, uv, uv_stride: uvs } });
                } else if let Some(slice) = unsafe { g.as_slice() } {
                    self.sink.frame(Frame { time, width: w, height: h, data: FrameData::Bgra { data: slice, stride: g.bytes_per_row() } });
                }
            }
            SCStreamOutputType::Audio => {
                let Ok(list) = sample.audio_buffer_list() else { return };
                let n = list.num_buffers();
                if n == 0 {
                    return;
                }
                let rate = sample
                    .format_description()
                    .and_then(|fd| fd.audio_sample_rate())
                    .filter(|r| (8_000.0..=384_000.0).contains(r))
                    .map(|r| r.round() as u32)
                    .unwrap_or(48_000);
                // ScreenCaptureKit delivers non-interleaved float32, one buffer per channel.
                // Handle mono and stereo on the stack without allocating a Vec of channel slices.
                let mut chans: [&[f32]; 2] = [&[], &[]];
                let mut channels = 0usize;
                for i in 0..n.min(2) {
                    if let Some(b) = list.get(i) {
                        let d = b.data();
                        chans[channels] = unsafe { std::slice::from_raw_parts(d.as_ptr() as *const f32, d.len() / 4) };
                        channels += 1;
                    }
                }
                if channels == 0 {
                    return;
                }
                if channels == 1 {
                    if !chans[0].is_empty() {
                        self.sink.system_audio(chans[0], 1, rate, time);
                    }
                    return;
                }
                let frames = chans[0].len().min(chans[1].len());
                if frames == 0 {
                    return;
                }
                let mut out = self.audio_buf.lock().unwrap();
                out.clear();
                out.reserve(frames * 2);
                for (&l, &r) in chans[0][..frames].iter().zip(&chans[1][..frames]) {
                    out.push(l);
                    out.push(r);
                }
                self.sink.system_audio(&out, 2, rate, time);
            }
            _ => {}
        }
    }
}

struct MacStream {
    stream: SCStream,
    stopped: bool,
    size: (u32, u32),
    geometry: Arc<Mutex<Geometry>>,
    tracker: Option<(Sender<()>, std::thread::JoinHandle<()>)>,
    kind: SourceKind,
    scale: f64,
}

impl MacStream {
    fn stop_inner(&mut self) -> Result<()> {
        if let Some((stop, t)) = self.tracker.take() {
            drop(stop);
            let _ = t.join();
        }
        if !self.stopped {
            self.stopped = true;
            return self.stream.stop_capture().map_err(|e| CaptureError::Failed(format!("stop: {e:?}")));
        }
        Ok(())
    }
}

impl Drop for MacStream {
    fn drop(&mut self) {
        let _ = self.stop_inner();
    }
}

impl ScreenStream for MacStream {
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn geometry(&self) -> Arc<Mutex<Geometry>> {
        self.geometry.clone()
    }
    fn describe(&self) -> SourceKind {
        self.kind.clone()
    }
    fn display_scale(&self) -> f64 {
        self.scale
    }
    fn stop(mut self: Box<Self>) -> Result<()> {
        self.stop_inner()
    }
}

fn even(v: f64) -> u32 {
    ((v / 2.0).round() as u32 * 2).max(2)
}

fn fit(w: f64, h: f64, max_long: u32) -> (u32, u32) {
    let long = w.max(h);
    let k = if max_long > 0 && long > max_long as f64 { max_long as f64 / long } else { 1.0 };
    (even(w * k), even(h * k))
}

pub fn start_screen(cfg: &StreamConfig, sink: Arc<dyn Sink>) -> Result<Box<dyn ScreenStream>> {
    let c = content()?;
    let me = std::process::id() as i32;
    let own_apps: Vec<SCRunningApplication> = c.applications().into_iter().filter(|a| a.process_id() == me).collect();
    let own: Vec<&SCRunningApplication> = own_apps.iter().collect();
    let displays = c.displays();
    let find_display = |id: &str| displays.iter().find(|d| d.display_id().to_string() == id).or_else(|| displays.first());

    let (filter, width, height, geometry, kind, scale, window_id, source_rect) = match &cfg.target {
        Target::Display(id) => {
            let d = find_display(id).ok_or_else(|| CaptureError::Unavailable("no display".into()))?;
            let f = d.frame();
            let s = display_scale(d.display_id());
            let (w, h) = fit(f.size.width * s, f.size.height * s, cfg.max_long_side);
            let filter =
                SCContentFilter::create().with_display(d).with_excluding_applications(&own, &[]).build().map_err(|e| CaptureError::Failed(format!("{e:?}")))?;
            let g = Geometry { origin_x: f.origin.x, origin_y: f.origin.y, scale_x: w as f64 / f.size.width, scale_y: h as f64 / f.size.height };
            let name = describe_display(d, 0).name;
            (filter, w, h, g, SourceKind::Display { name }, s, None, None)
        }
        Target::Area { display, rect } => {
            let d = find_display(display).ok_or_else(|| CaptureError::Unavailable("no display".into()))?;
            let f = d.frame();
            let s = display_scale(d.display_id());
            if rect.iter().any(|v| !v.is_finite()) {
                return Err(CaptureError::Unavailable("The selected area is invalid.".into()));
            }
            let [x, y, rw_raw, rh_raw] = *rect;
            let x0 = x.min(x + rw_raw).clamp(0.0, f.size.width);
            let x1 = x.max(x + rw_raw).clamp(0.0, f.size.width);
            let y0 = y.min(y + rh_raw).clamp(0.0, f.size.height);
            let y1 = y.max(y + rh_raw).clamp(0.0, f.size.height);
            let (rx, ry, rw, rh) = (x0, y0, x1 - x0, y1 - y0);
            if rw < 2.0 || rh < 2.0 {
                return Err(CaptureError::Unavailable("The selected area is too small to record.".into()));
            }
            let (w, h) = fit(rw * s, rh * s, cfg.max_long_side);
            let filter =
                SCContentFilter::create().with_display(d).with_excluding_applications(&own, &[]).build().map_err(|e| CaptureError::Failed(format!("{e:?}")))?;
            let g = Geometry { origin_x: f.origin.x + rx, origin_y: f.origin.y + ry, scale_x: w as f64 / rw, scale_y: h as f64 / rh };
            let name = describe_display(d, 0).name;
            (filter, w, h, g, SourceKind::Area { display: name }, s, None, Some(CGRect::new(rx, ry, rw, rh)))
        }
        Target::Window(id) => {
            let wins = c.windows();
            let win = wins.iter().find(|w| w.window_id() as u64 == *id).ok_or_else(|| CaptureError::Unavailable("that window closed".into()))?;
            let f = win.frame();
            let s = displays
                .iter()
                .find(|d| {
                    let df = d.frame();
                    f.origin.x >= df.origin.x
                        && f.origin.x < df.origin.x + df.size.width
                        && f.origin.y >= df.origin.y
                        && f.origin.y < df.origin.y + df.size.height
                })
                .map(|d| display_scale(d.display_id()))
                .unwrap_or(2.0);
            let (w, h) = fit(f.size.width * s, f.size.height * s, cfg.max_long_side);
            let filter = SCContentFilter::create().with_window(win).build().map_err(|e| CaptureError::Failed(format!("{e:?}")))?;
            let g = Geometry { origin_x: f.origin.x, origin_y: f.origin.y, scale_x: w as f64 / f.size.width, scale_y: h as f64 / f.size.height };
            let app = win.owning_application().map(|a| a.application_name()).unwrap_or_default();
            (filter, w, h, g, SourceKind::Window { app, title: win.title().unwrap_or_default() }, s, Some(*id as u32), None)
        }
    };

    let mut config = SCStreamConfiguration::new()
        .with_width(width)
        .with_height(height)
        .with_pixel_format(PixelFormat::YCbCr_420v)
        .with_shows_cursor(false)
        .with_fps(cfg.fps.clamp(1, 120))
        .with_queue_depth(6);
    if let Ok(c2) = config.clone().with_color_matrix("ITU_R_709_2") {
        config = c2;
    }
    if let Some(r) = source_rect {
        config = config.with_source_rect(r);
    }
    if cfg.system_audio {
        config = config.with_captures_audio(true).with_sample_rate(48_000).with_channel_count(2).with_excludes_current_process_audio(true);
    }
    let mut stream =
        SCStream::new_with_delegate(&filter, &config, StreamDelegate { sink: sink.clone() }).map_err(|e| CaptureError::Failed(format!("{e:?}")))?;
    stream
        .add_output_handler(Handler { sink: sink.clone(), audio_buf: Mutex::new(Vec::new()) }, SCStreamOutputType::Screen)
        .map_err(|e| CaptureError::Failed(format!("{e:?}")))?;
    if cfg.system_audio {
        stream
            .add_output_handler(Handler { sink: sink.clone(), audio_buf: Mutex::new(Vec::with_capacity(4096)) }, SCStreamOutputType::Audio)
            .map_err(|e| CaptureError::Failed(format!("{e:?}")))?;
    }
    stream.start_capture().map_err(|e| CaptureError::Failed(format!("start: {e:?}")))?;

    let geometry = Arc::new(Mutex::new(geometry));
    // Window capture: follow the window as it moves.
    let tracker = window_id.map(|id| {
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let geo = geometry.clone();
        let t = std::thread::spawn(move || {
            while let Err(RecvTimeoutError::Timeout) = stop_rx.recv_timeout(std::time::Duration::from_millis(100)) {
                if let Some(r) = window_bounds(id) {
                    let mut g = geo.lock().unwrap();
                    g.scale_x = width as f64 / r.size.width.max(1.0);
                    g.scale_y = height as f64 / r.size.height.max(1.0);
                    g.origin_x = r.origin.x;
                    g.origin_y = r.origin.y;
                }
            }
        });
        (stop_tx, t)
    });
    Ok(Box::new(MacStream { stream, stopped: false, size: (width, height), geometry, tracker, kind, scale }))
}

// ---- input ----

pub struct MacProbe {
    last_shape_hash: u64,
    last_sample: Option<ShapeSample>,
}

pub fn input_probe() -> Option<Box<dyn Probe>> {
    Some(Box::new(MacProbe { last_shape_hash: 0, last_sample: None }))
}

impl Probe for MacProbe {
    fn pointer(&mut self) -> Option<(f64, f64)> {
        unsafe {
            let e = CGEventCreate(std::ptr::null());
            if e.is_null() {
                return None;
            }
            let p = CGEventGetLocation(e);
            CFRelease(e);
            Some((p.x, p.y))
        }
    }

    fn buttons(&mut self) -> u8 {
        // kCGEventSourceStateCombinedSessionState = 0; buttons left 0, right 1, centre 2.
        let mut b = 0u8;
        for (bit, button) in [(0u8, 0u32), (1, 1), (2, 2)] {
            if unsafe { CGEventSourceButtonState(0, button) } {
                b |= 1 << bit;
            }
        }
        b
    }

    fn shape(&mut self) -> Option<ShapeSample> {
        let last_key = self.last_shape_hash;
        match std::panic::catch_unwind(|| cursor::current(last_key)).ok().flatten()? {
            cursor::Poll::Unchanged => self.last_sample.clone(),
            cursor::Poll::Changed(s) => {
                self.last_shape_hash = s.key;
                // Keep metadata only so unchanged polls never clone PNG bytes.
                self.last_sample = Some(ShapeSample { png: None, ..s });
                Some(s)
            }
        }
    }
}

mod cursor {
    use super::*;
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSCursor};
    use objc2_foundation::NSDictionary;

    pub enum Poll {
        Unchanged,
        Changed(ShapeSample),
    }

    fn hash(bytes: &[u8]) -> u64 {
        // FNV-1a
        let mut h: u64 = 0xcbf29ce484222325;
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    /// `+[NSCursor <name>]`, None instead of a panic when AppKit hands back nil (no app yet).
    fn class_cursor(name: &str) -> Option<Retained<NSCursor>> {
        let cls = AnyClass::get(c"NSCursor")?;
        let sel = objc2::runtime::Sel::register(&std::ffi::CString::new(name).ok()?);
        let obj: Option<Retained<AnyObject>> = unsafe { msg_send![cls, performSelector: sel] };
        obj.and_then(|o| o.downcast::<NSCursor>().ok())
    }

    fn tiff_hash(c: &NSCursor) -> Option<u64> {
        let tiff = c.image().TIFFRepresentation()?;
        // SAFETY: `tiff` is freshly returned by AppKit and immutable while borrowed here.
        Some(hash(unsafe { tiff.as_bytes_unchecked() }))
    }

    fn known() -> Vec<(u64, CursorKind)> {
        let mut v = Vec::new();
        for (name, k) in [
            ("arrowCursor", CursorKind::Arrow),
            ("pointingHandCursor", CursorKind::Pointer),
            ("IBeamCursor", CursorKind::IBeam),
            ("crosshairCursor", CursorKind::Crosshair),
            ("openHandCursor", CursorKind::Grab),
            ("closedHandCursor", CursorKind::Grabbing),
            ("operationNotAllowedCursor", CursorKind::NotAllowed),
        ] {
            if let Some(c) = class_cursor(name)
                && let Some(key) = tiff_hash(&c)
            {
                v.push((key, k));
            }
        }
        v
    }

    pub fn current(last_key: u64) -> Option<Poll> {
        static KNOWN: std::sync::Mutex<Vec<(u64, CursorKind)>> = std::sync::Mutex::new(Vec::new());
        objc2::rc::autoreleasepool(|_| {
            let c = class_cursor("currentSystemCursor")?;
            let image = c.image();
            let tiff = image.TIFFRepresentation()?;
            // Hash the TIFF bytes first so unchanged cursors skip NSBitmapImageRep + PNG encoding.
            let key = hash(unsafe { tiff.as_bytes_unchecked() });
            if last_key != 0 && key == last_key {
                return Some(Poll::Unchanged);
            }
            let size = image.size();
            let hot = c.hotSpot();
            let rep: Retained<NSBitmapImageRep> = NSBitmapImageRep::imageRepWithData(&tiff)?;
            let (pw, ph) = (rep.pixelsWide() as u32, rep.pixelsHigh() as u32);
            let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?.to_vec();
            let scale = if size.width > 0.0 { pw as f32 / size.width as f32 } else { 1.0 };
            let mut known_list = KNOWN.lock().ok()?;
            if known_list.is_empty() {
                *known_list = known();
            }
            let kind = known_list.iter().find(|(k, _)| *k == key).map(|(_, kind)| *kind).unwrap_or(CursorKind::Custom);
            Some(Poll::Changed(ShapeSample { key, kind, png: Some(png), hotspot: [hot.x as f32 * scale, hot.y as f32 * scale], size: [pw, ph], scale }))
        })
    }
}

// ---- keys ----

struct TapState {
    cb: Box<dyn Fn(RawKey) + Send>,
    tap: AtomicPtr<c_void>,
}

extern "C" fn tap_callback(_proxy: *mut c_void, kind: u32, event: *mut c_void, user: *mut c_void) -> *mut c_void {
    let state = unsafe { &*(user as *const TapState) };
    // kCGEventTapDisabledByTimeout / ByUserInput: turn it back on.
    if kind == 0xFFFFFFFE || kind == 0xFFFFFFFF {
        let tap = state.tap.load(Ordering::Acquire);
        if !tap.is_null() {
            unsafe { CGEventTapEnable(tap, true) };
        }
        return event;
    }
    if kind != 10 {
        return event; // keyDown only
    }
    let time = crate::clock::now();
    let code = unsafe { CGEventGetIntegerValueField(event, 9) } as u16; // kCGKeyboardEventKeycode
    let flags = unsafe { CGEventGetFlags(event) };
    let mods = Mods { shift: flags & 0x0002_0000 != 0, ctrl: flags & 0x0004_0000 != 0, alt: flags & 0x0008_0000 != 0, cmd: flags & 0x0010_0000 != 0 };
    let (label, special) = match special_key(code) {
        Some(l) => (Some(l.to_string()), true),
        None => {
            let mut buf = [0u16; 8];
            let mut n = 0usize;
            unsafe { CGEventKeyboardGetUnicodeString(event, 8, &mut n, buf.as_mut_ptr()) };
            let s = String::from_utf16_lossy(&buf[..n.min(8)]);
            // With modifiers the typed character can be a control character; fall back to the
            // US key name.
            let s = if s.chars().all(|c| c.is_control()) || mods.cmd || mods.ctrl || mods.alt { us_key(code).map(str::to_string).unwrap_or(s) } else { s };
            ((!s.is_empty()).then_some(s), false)
        }
    };
    (state.cb)(RawKey { time, label, mods, special });
    event
}

fn special_key(code: u16) -> Option<&'static str> {
    Some(match code {
        36 | 76 => "Enter",
        48 => "Tab",
        49 => "Space",
        51 => "Backspace",
        53 => "Escape",
        117 => "Delete",
        115 => "Home",
        119 => "End",
        116 => "PageUp",
        121 => "PageDown",
        123 => "Left",
        124 => "Right",
        125 => "Down",
        126 => "Up",
        122 => "F1",
        120 => "F2",
        99 => "F3",
        118 => "F4",
        96 => "F5",
        97 => "F6",
        98 => "F7",
        100 => "F8",
        101 => "F9",
        109 => "F10",
        103 => "F11",
        111 => "F12",
        _ => return None,
    })
}

fn us_key(code: u16) -> Option<&'static str> {
    const KEYS: [&str; 51] = [
        "A", "S", "D", "F", "H", "G", "Z", "X", "C", "V", "§", "B", "Q", "W", "E", "R", "Y", "T", "1", "2", "3", "4", "6", "5", "=", "9", "7", "-", "8", "0",
        "]", "O", "U", "[", "I", "P", "", "L", "J", "'", "K", ";", "\\", ",", "/", "N", "M", ".", "", "", "`",
    ];
    KEYS.get(code as usize).copied().filter(|s| !s.is_empty())
}

struct MacKeys {
    stopped: Arc<AtomicBool>,
    runloop: Arc<Mutex<usize>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MacKeys {
    fn end(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let rl = *self.runloop.lock().unwrap();
        if rl != 0 {
            unsafe { CFRunLoopStop(rl as *mut c_void) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl KeyListener for MacKeys {
    fn stop(mut self: Box<Self>) {
        self.end();
    }
}

impl Drop for MacKeys {
    fn drop(&mut self) {
        self.end();
    }
}

pub fn key_listener_needs_permission() -> bool {
    !unsafe { CGPreflightListenEventAccess() }
}

pub fn key_listener(cb: Box<dyn Fn(RawKey) + Send>) -> Option<Box<dyn KeyListener>> {
    if !unsafe { CGPreflightListenEventAccess() } {
        return None;
    }
    let stopped = Arc::new(AtomicBool::new(false));
    let stopped2 = stopped.clone();
    let runloop = Arc::new(Mutex::new(0usize));
    let rl2 = runloop.clone();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("dollyscope-keys".into())
        .spawn(move || unsafe {
            let state = Box::into_raw(Box::new(TapState { cb, tap: AtomicPtr::new(std::ptr::null_mut()) }));
            // kCGSessionEventTap = 1, kCGHeadInsertEventTap = 0, kCGEventTapOptionListenOnly = 1
            let tap = CGEventTapCreate(1, 0, 1, 1 << 10, tap_callback, state as *mut c_void);
            if tap.is_null() {
                let _ = ready_tx.send(false);
                drop(Box::from_raw(state));
                return;
            }
            (*state).tap.store(tap, Ordering::Release);
            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
            let rl = CFRunLoopGetCurrent();
            CFRunLoopAddSource(rl, source, kCFRunLoopCommonModes);
            CGEventTapEnable(tap, true);
            *rl2.lock().unwrap() = rl as usize;
            let _ = ready_tx.send(true);
            // Poll in bounded slices checking `stopped` so `stop()` can never race ahead of
            // entering the run loop and deadlock `thread.join()`.
            while !stopped2.load(Ordering::Acquire) {
                CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.25, 0);
            }
            *rl2.lock().unwrap() = 0;
            CGEventTapEnable(tap, false);
            CFRelease(source);
            CFRelease(tap);
            drop(Box::from_raw(state));
        })
        .ok()?;
    match ready_rx.recv_timeout(std::time::Duration::from_secs(2)) {
        Ok(true) => Some(Box::new(MacKeys { stopped, runloop, thread: Some(thread) })),
        _ => {
            stopped.store(true, Ordering::Release);
            None
        }
    }
}
