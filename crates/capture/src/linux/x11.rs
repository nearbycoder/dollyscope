//! X11: RandR monitors, the EWMH client list, screen grabs on a capture thread (MIT-SHM into a
//! memfd shared with the server, plain GetImage when that isn't available), QueryPointer and
//! XFixes for the pointer and its shape, and a QueryKeymap poller for keys. Everything goes
//! through x11rb's pure-Rust connection, one connection per thread.

use std::ffi::c_void;
use std::os::fd::OwnedFd;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use model::SourceKind;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyError;
use x11rb::protocol::Event;
use x11rb::protocol::randr::{self, ConnectionExt as _};
use x11rb::protocol::shm::{self, ConnectionExt as _};
use x11rb::protocol::xfixes::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt as _, GetPropertyReply, ImageFormat, ImageOrder, MapState, Window as XWindow};
use x11rb::rust_connection::RustConnection;

use crate::input::{KeyListener, Probe, RawKey, ShapeSample};
use crate::linux_logic::{self as logic, Image, KeyLabel, KeyState, ModRole, Rect, Scaler};
use crate::{CaptureError, Display, Frame, FrameData, Geometry, Result, ScreenStream, Sink, StreamConfig, Target, Window, clock};

/// Display id used when the server has no RandR monitors (the whole root window).
const ROOT_DISPLAY: &str = "screen";

fn failed(e: impl std::fmt::Display) -> CaptureError {
    CaptureError::Failed(format!("X11: {e}"))
}

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_WM_NAME,
        _NET_WM_PID,
        _NET_WM_STATE,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_TOOLBAR,
        _NET_WM_WINDOW_TYPE_MENU,
        _NET_WM_WINDOW_TYPE_SPLASH,
        _NET_WM_WINDOW_TYPE_DROPDOWN_MENU,
        _NET_WM_WINDOW_TYPE_POPUP_MENU,
        _NET_WM_WINDOW_TYPE_TOOLTIP,
        _NET_WM_WINDOW_TYPE_NOTIFICATION,
        _NET_WM_WINDOW_TYPE_COMBO,
        _NET_WM_WINDOW_TYPE_DND,
        _NET_FRAME_EXTENTS,
        _GTK_FRAME_EXTENTS,
        UTF8_STRING,
    }
}

impl Atoms {
    fn get(c: &RustConnection) -> Result<Self> {
        Atoms::new(c).map_err(failed)?.reply().map_err(failed)
    }

    /// Window types that aren't app windows (panels, menus, tooltips…).
    fn not_app_window(&self, ty: Atom) -> bool {
        [
            self._NET_WM_WINDOW_TYPE_DESKTOP,
            self._NET_WM_WINDOW_TYPE_DOCK,
            self._NET_WM_WINDOW_TYPE_TOOLBAR,
            self._NET_WM_WINDOW_TYPE_MENU,
            self._NET_WM_WINDOW_TYPE_SPLASH,
            self._NET_WM_WINDOW_TYPE_DROPDOWN_MENU,
            self._NET_WM_WINDOW_TYPE_POPUP_MENU,
            self._NET_WM_WINDOW_TYPE_TOOLTIP,
            self._NET_WM_WINDOW_TYPE_NOTIFICATION,
            self._NET_WM_WINDOW_TYPE_COMBO,
            self._NET_WM_WINDOW_TYPE_DND,
        ]
        .contains(&ty)
    }
}

/// A connection to the X server and its default screen.
struct Conn {
    c: RustConnection,
    root: XWindow,
    depth: u8,
    visual: u32,
    /// Root size at connection time (the live size comes from GetGeometry).
    size0: (u32, u32),
}

impl Conn {
    fn open() -> Result<Self> {
        let (c, screen) = x11rb::connect(None).map_err(|e| CaptureError::Unavailable(format!("Can't connect to the X server: {e}")))?;
        let s = c.setup().roots.get(screen).ok_or_else(|| failed("the default screen is missing"))?;
        let (root, depth, visual, size0) = (s.root, s.root_depth, s.root_visual, (s.width_in_pixels as u32, s.height_in_pixels as u32));
        Ok(Self { c, root, depth, visual, size0 })
    }

    /// The root window's current bounds (RandR changes resize it).
    fn screen_rect(&self) -> Rect {
        let (w, h) = self.c.get_geometry(self.root).ok().and_then(|ck| ck.reply().ok()).map_or(self.size0, |g| (g.width as u32, g.height as u32));
        Rect::new(0, 0, w, h)
    }

    /// Grabs come back as Z-pixmaps; only 32-bit little-endian xRGB is handled, which every
    /// current X server (and Xwayland) uses for depth 24/32.
    fn check_pixel_format(&self) -> Result<()> {
        let setup = self.c.setup();
        let bpp = setup.pixmap_formats.iter().find(|f| f.depth == self.depth).map_or(0, |f| f.bits_per_pixel);
        let visual = setup.roots.iter().flat_map(|s| &s.allowed_depths).flat_map(|d| &d.visuals).find(|v| v.visual_id == self.visual);
        let xrgb = visual.is_some_and(|v| v.red_mask == 0xff_0000 && v.green_mask == 0xff00 && v.blue_mask == 0xff);
        if matches!(self.depth, 24 | 32) && bpp == 32 && setup.image_byte_order == ImageOrder::LSB_FIRST && xrgb {
            Ok(())
        } else {
            Err(CaptureError::Unavailable(format!("This X server's pixel format isn't supported (depth {}, {bpp} bits per pixel).", self.depth)))
        }
    }

    /// Device pixels per logical point, from `Xft.dpi` (what GNOME/KDE set for HiDPI scaling).
    fn desktop_scale(&self) -> f64 {
        let dpi = self
            .c
            .get_property(false, self.root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, 1 << 16)
            .ok()
            .and_then(|ck| ck.reply().ok())
            .and_then(|r| logic::xft_dpi(&String::from_utf8_lossy(&r.value)));
        logic::scale_from_dpi(dpi)
    }
}

// ---- displays ----

struct Monitor {
    connector: String,
    rect: Rect,
    primary: bool,
}

/// RandR 1.5 monitors (empty when the server doesn't have them).
fn monitors(x: &Conn) -> Vec<Monitor> {
    let c = &x.c;
    if !matches!(c.extension_information(randr::X11_EXTENSION_NAME), Ok(Some(_))) {
        return Vec::new();
    }
    let Some(v) = c.randr_query_version(1, 5).ok().and_then(|ck| ck.reply().ok()) else { return Vec::new() };
    if (v.major_version, v.minor_version) < (1, 5) {
        return Vec::new();
    }
    let Some(reply) = c.randr_get_monitors(x.root, true).ok().and_then(|ck| ck.reply().ok()) else { return Vec::new() };
    // Send every name request first, then read the replies: one round trip.
    let names: Vec<_> = reply.monitors.iter().map(|m| c.get_atom_name(m.name).ok()).collect();
    reply
        .monitors
        .iter()
        .zip(names)
        .filter(|(m, _)| m.width > 0 && m.height > 0)
        .map(|(m, name)| Monitor {
            connector: name.and_then(|ck| ck.reply().ok()).map(|r| String::from_utf8_lossy(&r.name).into_owned()).unwrap_or_default(),
            rect: Rect::new(m.x as i32, m.y as i32, m.width as u32, m.height as u32),
            primary: m.primary,
        })
        .collect()
}

fn display_list(x: &Conn) -> Vec<Display> {
    let scale = x.desktop_scale();
    let mut mons = monitors(x);
    if mons.is_empty() {
        mons.push(Monitor { connector: String::new(), rect: x.screen_rect(), primary: true });
    }
    mons.sort_by_key(|m| (!m.primary, m.rect.x, m.rect.y));
    if !mons.iter().any(|m| m.primary)
        && let Some(first) = mons.first_mut()
    {
        first.primary = true;
    }
    mons.into_iter()
        .enumerate()
        .map(|(i, m)| Display {
            id: if m.connector.is_empty() { ROOT_DISPLAY.to_string() } else { m.connector.clone() },
            name: logic::display_name(&m.connector, i),
            x: m.rect.x as f64,
            y: m.rect.y as f64,
            width: m.rect.w as f64,
            height: m.rect.h as f64,
            scale,
            primary: m.primary,
        })
        .collect()
}

pub(super) fn displays() -> Result<Vec<Display>> {
    Ok(display_list(&Conn::open()?))
}

// ---- windows ----

/// Top-level app windows, topmost first: the EWMH stacking list, or the root's children when no
/// EWMH window manager runs.
fn client_list(x: &Conn, a: &Atoms) -> Vec<XWindow> {
    for (prop, bottom_up) in [(a._NET_CLIENT_LIST_STACKING, true), (a._NET_CLIENT_LIST, false)] {
        let list: Option<Vec<u32>> =
            x.c.get_property(false, x.root, prop, AtomEnum::WINDOW, 0, 1 << 16)
                .ok()
                .and_then(|ck| ck.reply().ok())
                .and_then(|r| r.value32().map(|v| v.collect()));
        if let Some(mut list) = list
            && !list.is_empty()
        {
            if bottom_up {
                list.reverse();
            }
            return list;
        }
    }
    x.c.query_tree(x.root).ok().and_then(|ck| ck.reply().ok()).map(|t| t.children.into_iter().rev().collect()).unwrap_or_default()
}

fn extents(reply: std::result::Result<GetPropertyReply, ReplyError>) -> Option<[u32; 4]> {
    let v: Vec<u32> = reply.ok()?.value32()?.collect();
    (v.len() == 4).then(|| [v[0], v[1], v[2], v[3]])
}

/// A window's on-screen rectangle (with its window-manager frame, without client-side shadows) and
/// whether it is viewable (not minimized or on another workspace). An X11 error means the window
/// is gone.
fn window_place(x: &Conn, a: &Atoms, w: XWindow) -> std::result::Result<(Rect, bool), ReplyError> {
    let c = &x.c;
    // Send everything, then read the replies: one round trip.
    let attrs = c.get_window_attributes(w)?;
    let geom = c.get_geometry(w)?;
    let pos = c.translate_coordinates(w, x.root, 0, 0)?;
    let frame = c.get_property(false, w, a._NET_FRAME_EXTENTS, AtomEnum::CARDINAL, 0, 4)?;
    let shadow = c.get_property(false, w, a._GTK_FRAME_EXTENTS, AtomEnum::CARDINAL, 0, 4)?;
    let viewable = attrs.reply()?.map_state == MapState::VIEWABLE;
    let geom = geom.reply()?;
    let pos = pos.reply()?;
    let client = Rect::new(pos.dst_x as i32, pos.dst_y as i32, geom.width as u32, geom.height as u32);
    Ok((logic::window_rect(client, extents(frame.reply()), extents(shadow.reply())), viewable))
}

/// Text of a name property: Latin-1 for `STRING`, UTF-8 (lossy) otherwise.
fn text(r: &GetPropertyReply) -> String {
    if r.type_ == u32::from(AtomEnum::STRING) { r.value.iter().map(|&b| b as char).collect() } else { String::from_utf8_lossy(&r.value).into_owned() }
}

struct Details {
    rect: Rect,
    viewable: bool,
    pid: Option<u32>,
    hidden: bool,
    types: Vec<Atom>,
    app: String,
    title: String,
}

fn window_details(x: &Conn, a: &Atoms, w: XWindow) -> std::result::Result<Details, ReplyError> {
    let c = &x.c;
    let pid = c.get_property(false, w, a._NET_WM_PID, AtomEnum::CARDINAL, 0, 1)?;
    let types = c.get_property(false, w, a._NET_WM_WINDOW_TYPE, AtomEnum::ATOM, 0, 64)?;
    let state = c.get_property(false, w, a._NET_WM_STATE, AtomEnum::ATOM, 0, 64)?;
    let net_name = c.get_property(false, w, a._NET_WM_NAME, a.UTF8_STRING, 0, 1024)?;
    let name = c.get_property(false, w, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1024)?;
    let class = c.get_property(false, w, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 1024)?;
    let (rect, viewable) = window_place(x, a, w)?;
    let pid = pid.reply().ok().and_then(|r| r.value32().and_then(|mut v| v.next()));
    let types = types.reply().ok().and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default();
    let hidden = state.reply().ok().and_then(|r| r.value32().map(|mut v| v.any(|s| s == a._NET_WM_STATE_HIDDEN))).unwrap_or(false);
    let title = net_name.reply().ok().filter(|r| !r.value.is_empty()).map(|r| String::from_utf8_lossy(&r.value).into_owned());
    let title = title.or_else(|| name.reply().ok().map(|r| text(&r))).unwrap_or_default();
    let (instance, class) = class.reply().ok().map(|r| logic::wm_class(&r.value)).unwrap_or_default();
    Ok(Details { rect, viewable, pid, hidden, types, app: logic::app_name(&instance, &class), title: title.trim().to_string() })
}

pub(super) fn windows() -> Result<Vec<Window>> {
    let x = Conn::open()?;
    let a = Atoms::get(&x.c)?;
    let me = std::process::id();
    let mut out = Vec::new();
    for id in client_list(&x, &a) {
        // A window can vanish between listing and asking: skip it.
        let Ok(d) = window_details(&x, &a, id) else { continue };
        if d.pid == Some(me) || !d.viewable || d.hidden || d.types.iter().any(|&t| a.not_app_window(t)) {
            continue;
        }
        if d.rect.w < 80 || d.rect.h < 60 || (d.app.is_empty() && d.title.is_empty()) {
            continue;
        }
        out.push(Window { id: id as u64, app: d.app, title: d.title, x: d.rect.x as f64, y: d.rect.y as f64, width: d.rect.w as f64, height: d.rect.h as f64 });
    }
    Ok(out)
}

// ---- screen capture ----

/// A read-only shared mapping of the memfd the X server writes grabs into.
struct ShmMap {
    ptr: NonNull<c_void>,
    len: usize,
}

impl ShmMap {
    fn new(fd: &OwnedFd, len: usize) -> rustix::io::Result<Self> {
        use rustix::mm::{MapFlags, ProtFlags, mmap};
        // SAFETY: maps `len` bytes of a memfd just sized to `len`, read-only and shared, at an
        // address the kernel picks, so no existing memory is aliased.
        let ptr = unsafe { mmap(std::ptr::null_mut(), len, ProtFlags::READ, MapFlags::SHARED, fd, 0)? };
        NonNull::new(ptr).map(|ptr| Self { ptr, len }).ok_or(rustix::io::Errno::NOMEM)
    }

    fn bytes(&self, len: usize) -> &[u8] {
        // SAFETY: the mapping is `self.len` bytes and lives as long as `self`. The server writes
        // into it only while it handles a ShmGetImage request; the capture thread reads only
        // after that request's reply arrived and before it sends the next one, so nothing writes
        // while the slice is borrowed.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr().cast::<u8>(), len.min(self.len)) }
    }
}

impl Drop for ShmMap {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the region `new` mapped; no slice into it outlives `self`.
        let _ = unsafe { rustix::mm::munmap(self.ptr.as_ptr(), self.len) };
    }
}

/// An MIT-SHM segment: a memfd mapped here and attached to the server.
struct ShmSeg {
    seg: shm::Seg,
    map: ShmMap,
}

impl ShmSeg {
    fn new(c: &RustConnection, len: usize) -> std::result::Result<Self, String> {
        use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
        let fd = memfd_create("dollyscope-x11-capture", MemfdFlags::CLOEXEC).map_err(|e| format!("memfd_create: {e}"))?;
        ftruncate(&fd, len as u64).map_err(|e| format!("ftruncate: {e}"))?;
        let map = ShmMap::new(&fd, len).map_err(|e| format!("mmap: {e}"))?;
        let seg = c.generate_id().map_err(|e| e.to_string())?;
        // The fd travels with the request; the server maps it read-write (it writes the grabs).
        c.shm_attach_fd(seg, fd, false).map_err(|e| e.to_string())?.check().map_err(|e| e.to_string())?;
        Ok(Self { seg, map })
    }
}

/// Whether the server takes memfd segments: MIT-SHM 1.2, over a local socket (file descriptors
/// can't travel over TCP, e.g. SSH X forwarding).
fn shm_supported(c: &RustConnection) -> bool {
    std::env::var("DISPLAY").is_ok_and(|d| logic::display_is_local(&d))
        && matches!(c.extension_information(shm::X11_EXTENSION_NAME), Ok(Some(_)))
        && c.shm_query_version().ok().and_then(|ck| ck.reply().ok()).is_some_and(|v| (v.major_version, v.minor_version) >= (1, 2))
}

struct GrabError {
    message: String,
    /// The connection is gone: stop capturing.
    fatal: bool,
}

impl GrabError {
    fn from_reply(e: ReplyError) -> Self {
        let fatal = matches!(e, ReplyError::ConnectionError(_));
        Self { message: e.to_string(), fatal }
    }
}

/// Grabs rectangles of the root window: through shared memory when possible (no copy over the
/// socket), else with GetImage.
struct Grabber {
    shm: Option<ShmSeg>,
    use_shm: bool,
    plain: Vec<u8>,
    from_shm: bool,
    len: usize,
}

impl Grabber {
    fn new(c: &RustConnection) -> Self {
        Self { shm: None, use_shm: shm_supported(c), plain: Vec::new(), from_shm: false, len: 0 }
    }

    fn release(&mut self, c: &RustConnection) {
        if let Some(s) = self.shm.take() {
            let _ = c.shm_detach(s.seg);
        }
    }

    fn segment(&mut self, c: &RustConnection, need: usize) -> std::result::Result<shm::Seg, String> {
        if let Some(s) = &self.shm
            && s.map.len >= need
        {
            return Ok(s.seg);
        }
        self.release(c);
        // Round up so a window that grows a little doesn't reallocate on every frame.
        let s = ShmSeg::new(c, need.next_multiple_of(1 << 20))?;
        let seg = s.seg;
        self.shm = Some(s);
        Ok(seg)
    }

    /// Grabs `r` (inside the root window) as BGRx rows of `r.w * 4` bytes; see [`Self::pixels`].
    fn grab(&mut self, x: &Conn, r: Rect) -> std::result::Result<(), GrabError> {
        let (Ok(px), Ok(py), Ok(w), Ok(h)) = (i16::try_from(r.x), i16::try_from(r.y), u16::try_from(r.w), u16::try_from(r.h)) else {
            return Err(GrabError { message: "the area is outside X11's coordinate range".into(), fatal: true });
        };
        let need = r.w as usize * r.h as usize * 4;
        let format = u8::from(ImageFormat::Z_PIXMAP);
        let mut shm_error = None;
        if self.use_shm {
            match self.segment(&x.c, need) {
                Err(e) => {
                    log::warn!("X11: MIT-SHM unavailable ({e}); capturing with GetImage");
                    self.use_shm = false;
                    self.release(&x.c);
                }
                Ok(seg) => match x.c.shm_get_image(x.root, px, py, w, h, !0, format, seg, 0).map_err(ReplyError::from).and_then(|ck| ck.reply()) {
                    Ok(reply) if reply.size as usize >= need => {
                        self.from_shm = true;
                        self.len = need;
                        return Ok(());
                    }
                    Ok(reply) => shm_error = Some(format!("short image ({} of {need} bytes)", reply.size)),
                    Err(e @ ReplyError::ConnectionError(_)) => return Err(GrabError::from_reply(e)),
                    Err(e) => shm_error = Some(e.to_string()),
                },
            }
        }
        match x.c.get_image(ImageFormat::Z_PIXMAP, x.root, px, py, w, h, !0).map_err(ReplyError::from).and_then(|ck| ck.reply()) {
            Ok(img) if img.data.len() >= need => {
                if let Some(e) = shm_error {
                    // GetImage works where ShmGetImage didn't: shared memory is the problem.
                    log::warn!("X11: MIT-SHM grab failed ({e}); capturing with GetImage");
                    self.use_shm = false;
                    self.release(&x.c);
                }
                self.plain = img.data;
                self.from_shm = false;
                self.len = need;
                Ok(())
            }
            Ok(img) => Err(GrabError { message: format!("short image ({} of {need} bytes)", img.data.len()), fatal: false }),
            Err(e) => Err(GrabError::from_reply(e)),
        }
    }

    /// The last grab.
    fn pixels(&self) -> &[u8] {
        if self.from_shm { self.shm.as_ref().map_or(&[][..], |s| s.map.bytes(self.len)) } else { self.plain.get(..self.len).unwrap_or(&[]) }
    }
}

enum Source {
    /// A display or an area: a fixed rectangle of the root window.
    Fixed(Rect),
    /// A window: the root window at the window's current place, every frame.
    Window(XWindow, Atoms),
}

struct Capture {
    x: Conn,
    source: Source,
    out: (u32, u32),
    fps: u32,
    sink: Arc<dyn Sink>,
    geometry: Arc<Mutex<Geometry>>,
    stop: Arc<AtomicBool>,
}

impl Capture {
    fn run(self) {
        let period = Duration::from_secs_f64(1.0 / self.fps.clamp(1, 120) as f64);
        let (w, h) = self.out;
        let mut grabber = Grabber::new(&self.x.c);
        let mut scaler = Scaler::default();
        let mut canvas = Vec::new();
        let mut screen = self.x.screen_rect();
        let mut screen_checked = Instant::now();
        let mut failures = 0u32;
        let mut last_geometry = None;
        let mut next = Instant::now();
        while !self.stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if now < next {
                std::thread::sleep(next - now);
                continue;
            }
            next += period;
            if next <= now {
                // Fell behind: skip the missed frames instead of bursting.
                next = now + period;
            }
            if !self.sink.is_accepting() {
                continue;
            }
            if now.duration_since(screen_checked) > Duration::from_secs(2) {
                screen = self.x.screen_rect();
                screen_checked = now;
            }
            let full = match &self.source {
                Source::Fixed(r) => *r,
                Source::Window(win, atoms) => match window_place(&self.x, atoms, *win) {
                    Ok((r, true)) => r,
                    // Minimized or on another workspace: no frames until it's back.
                    Ok((_, false)) => continue,
                    Err(ReplyError::X11Error(_)) => {
                        self.sink.error("The recorded window was closed.".into());
                        break;
                    }
                    Err(e) => {
                        self.sink.error(format!("Screen capture stopped: {e}"));
                        break;
                    }
                },
            };
            let Some(visible) = full.intersect(&screen) else { continue };
            // Stamped at the request: the server reads the screen as it handles it.
            let t = clock::now();
            if let Err(e) = grabber.grab(&self.x, visible) {
                if e.fatal {
                    self.sink.error(format!("Screen capture stopped: {}", e.message));
                    break;
                }
                failures += 1;
                // Usually the desktop was resized under us; look again.
                screen = self.x.screen_rect();
                if failures == 30 {
                    self.sink.error(format!("Screen capture is failing: {}", e.message));
                }
                continue;
            }
            failures = 0;
            let p = logic::place(full, visible, w, h);
            let g = Geometry { origin_x: full.x as f64, origin_y: full.y as f64, scale_x: p.scale_x, scale_y: p.scale_y };
            if last_geometry != Some(g) {
                if let Ok(mut shared) = self.geometry.lock() {
                    *shared = g;
                }
                last_geometry = Some(g);
            }
            let pixels = grabber.pixels();
            let stride = visible.w as usize * 4;
            if p.direct && logic::fits(pixels.len(), w, h, stride) {
                self.sink.frame(Frame { time: t, width: w, height: h, data: FrameData::Bgra { data: pixels, stride } });
            } else if logic::compose(&mut scaler, &Image { data: pixels, width: visible.w, height: visible.h, stride }, &p, &mut canvas, w, h, false) {
                self.sink.frame(Frame { time: t, width: w, height: h, data: FrameData::Bgra { data: &canvas, stride: w as usize * 4 } });
            }
        }
        grabber.release(&self.x.c);
    }
}

struct X11Stream {
    size: (u32, u32),
    geometry: Arc<Mutex<Geometry>>,
    kind: SourceKind,
    scale: f64,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl X11Stream {
    /// Stops the capture thread; true if it had panicked.
    fn halt(&mut self) -> bool {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().is_some_and(|t| t.join().is_err())
    }
}

impl ScreenStream for X11Stream {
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
        if self.halt() {
            return Err(CaptureError::Failed("the screen capture thread panicked".into()));
        }
        Ok(())
    }
}

impl Drop for X11Stream {
    fn drop(&mut self) {
        self.halt();
    }
}

pub(super) fn start_screen(cfg: &StreamConfig, sink: Arc<dyn Sink>) -> Result<Box<dyn ScreenStream>> {
    let x = Conn::open()?;
    x.check_pixel_format()?;
    let scale = x.desktop_scale();
    let screen = x.screen_rect();
    let display = |id: &str| -> Result<Display> {
        let list = display_list(&x);
        list.iter().find(|d| d.id == id).or_else(|| list.first()).cloned().ok_or_else(|| CaptureError::Unavailable("No display found.".into()))
    };
    let bounds = |d: &Display| Rect::new(d.x as i32, d.y as i32, d.width as u32, d.height as u32);
    let (source, first, kind) = match &cfg.target {
        Target::Display(id) => {
            let d = display(id)?;
            let r = bounds(&d).intersect(&screen).ok_or_else(|| CaptureError::Unavailable("That display is outside the screen.".into()))?;
            (Source::Fixed(r), r, SourceKind::Display { name: d.name })
        }
        Target::Area { display: id, rect } => {
            let d = display(id)?;
            let r = logic::area_rect(bounds(&d), *rect)
                .and_then(|r| r.intersect(&screen))
                .ok_or_else(|| CaptureError::Unavailable("The selected area is empty.".into()))?;
            (Source::Fixed(r), r, SourceKind::Area { display: d.name })
        }
        Target::Window(id) => {
            let gone = || CaptureError::Unavailable("That window closed.".into());
            let win = XWindow::try_from(*id).map_err(|_| gone())?;
            let atoms = Atoms::get(&x.c)?;
            let d = window_details(&x, &atoms, win).map_err(|_| gone())?;
            if !d.viewable || d.rect.is_empty() {
                return Err(CaptureError::Unavailable("That window is minimized or on another workspace.".into()));
            }
            (Source::Window(win, atoms), d.rect, SourceKind::Window { app: d.app, title: d.title })
        }
    };
    let out = logic::fit_even(first.w, first.h, cfg.max_long_side);
    let p = logic::place(first, first, out.0, out.1);
    let geometry = Arc::new(Mutex::new(Geometry { origin_x: first.x as f64, origin_y: first.y as f64, scale_x: p.scale_x, scale_y: p.scale_y }));
    let stop = Arc::new(AtomicBool::new(false));
    let job = Capture { x, source, out, fps: cfg.fps, sink, geometry: geometry.clone(), stop: stop.clone() };
    let thread = std::thread::Builder::new().name("dollyscope-x11-capture".into()).spawn(move || job.run()).map_err(CaptureError::Io)?;
    Ok(Box::new(X11Stream { size: out, geometry, kind, scale, stop, thread: Some(thread) }))
}

// ---- pointer ----

struct X11Probe {
    x: Conn,
    /// Button/modifier mask from the last `pointer()` call, consumed by `buttons()`.
    mask: Option<u16>,
    /// XFixes major version (0: no cursor images).
    xfixes: u32,
    /// Whether XFixes cursor change notifications are subscribed so unchanged polls skip IPC.
    cursor_notify: bool,
    cursor_dirty: bool,
    scale: f32,
    serial: Option<u32>,
    last: Option<ShapeSample>,
}

fn xfixes_version(c: &RustConnection) -> u32 {
    if !matches!(c.extension_information(xfixes::X11_EXTENSION_NAME), Ok(Some(_))) {
        return 0;
    }
    // XFixes requests are refused until the client has said which version it speaks.
    c.xfixes_query_version(4, 0).ok().and_then(|ck| ck.reply().ok()).map_or(0, |v| v.major_version)
}

pub(super) fn input_probe() -> Option<Box<dyn Probe>> {
    let x = Conn::open().ok()?;
    let xfixes = xfixes_version(&x.c);
    let cursor_notify = xfixes >= 1
        && x.c
            .xfixes_select_cursor_input(x.root, xfixes::CursorNotifyMask::DISPLAY_CURSOR)
            .ok()
            .and_then(|ck| ck.check().ok())
            .is_some();
    let scale = x.desktop_scale() as f32;
    Some(Box::new(X11Probe { x, mask: None, xfixes, cursor_notify, cursor_dirty: true, scale, serial: None, last: None }))
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(out)
}

impl X11Probe {
    fn query_mask(&self) -> Option<u16> {
        self.x.c.query_pointer(self.x.root).ok()?.reply().ok().map(|r| u16::from(r.mask))
    }

    fn unchanged(&self) -> Option<ShapeSample> {
        self.last.clone()
    }
}

impl Probe for X11Probe {
    fn pointer(&mut self) -> Option<(f64, f64)> {
        let r = self.x.c.query_pointer(self.x.root).ok()?.reply().ok()?;
        self.mask = Some(u16::from(r.mask));
        Some((r.root_x as f64, r.root_y as f64))
    }

    fn buttons(&mut self) -> u8 {
        // The sampler calls this right after `pointer()`, whose reply already has the buttons.
        let mask = match self.mask.take() {
            Some(m) => Some(m),
            None => self.query_mask(),
        };
        mask.map_or(0, logic::button_bits)
    }

    fn shape(&mut self) -> Option<ShapeSample> {
        if self.xfixes == 0 {
            return None;
        }
        if self.cursor_notify {
            while let Ok(Some(ev)) = self.x.c.poll_for_event() {
                if matches!(ev, Event::XfixesCursorNotify(_)) {
                    self.cursor_dirty = true;
                }
            }
            if !self.cursor_dirty && self.last.is_some() {
                return self.unchanged();
            }
            self.cursor_dirty = false;
        }
        let c = &self.x.c;
        let (w, h, hot_x, hot_y, serial, pixels, name) = if self.xfixes >= 2 {
            let r = c.xfixes_get_cursor_image_and_name().ok()?.reply().ok()?;
            (r.width, r.height, r.xhot, r.yhot, r.cursor_serial, r.cursor_image, String::from_utf8_lossy(&r.name).into_owned())
        } else {
            let r = c.xfixes_get_cursor_image().ok()?.reply().ok()?;
            (r.width, r.height, r.xhot, r.yhot, r.cursor_serial, r.cursor_image, String::new())
        };
        // The server's serial changes whenever the cursor does; the content key also merges the
        // same image created by different clients.
        if self.serial == Some(serial) {
            return self.unchanged();
        }
        let count = w as usize * h as usize;
        if count == 0 || pixels.len() < count {
            return None;
        }
        let key = logic::cursor_key(w, h, hot_x, hot_y, &pixels[..count]);
        self.serial = Some(serial);
        if self.last.as_ref().is_some_and(|s| s.key == key) {
            return self.unchanged();
        }
        let png = encode_png(w as u32, h as u32, &logic::argb_premul_to_rgba(&pixels[..count]));
        let sample =
            ShapeSample { key, kind: logic::cursor_kind(&name), png, hotspot: [hot_x as f32, hot_y as f32], size: [w as u32, h as u32], scale: self.scale };
        // Cache metadata only so unchanged polls never clone PNG bytes.
        self.last = Some(ShapeSample { png: None, ..sample });
        Some(sample)
    }
}

// ---- keys ----

/// The keyboard mapping: keysyms per key code, what each modifier key does, and which modifier
/// bit Num Lock sets.
struct Keymap {
    min: u8,
    per: usize,
    syms: Vec<u32>,
    roles: [Option<ModRole>; 256],
    num_lock_mask: u16,
}

impl Keymap {
    fn fetch(c: &RustConnection) -> std::result::Result<Self, ReplyError> {
        let (min, max) = (c.setup().min_keycode, c.setup().max_keycode);
        let count = max.saturating_sub(min).saturating_add(1);
        let mapping = c.get_keyboard_mapping(min, count)?.reply()?;
        let per = mapping.keysyms_per_keycode as usize;
        let mut map = Keymap { min, per, syms: mapping.keysyms, roles: [None; 256], num_lock_mask: 0 };
        for code in min..=max {
            map.roles[code as usize] = map.syms(code).iter().find(|&&s| s != logic::keysym::NO_SYMBOL).and_then(|&s| logic::modifier_role(s));
        }
        // Num Lock is on whichever of the eight modifiers lists the Num_Lock key (usually Mod2).
        if let Ok(mods) = c.get_modifier_mapping().map_err(ReplyError::from).and_then(|ck| ck.reply()) {
            let per_mod = (mods.keycodes.len() / 8).max(1);
            for (i, keys) in mods.keycodes.chunks(per_mod).enumerate().take(8) {
                if keys.iter().any(|&k| k != 0 && map.syms(k).contains(&logic::keysym::NUM_LOCK)) {
                    map.num_lock_mask = 1 << i;
                }
            }
        }
        Ok(map)
    }

    fn syms(&self, code: u8) -> &[u32] {
        if self.per == 0 || code < self.min {
            return &[];
        }
        let i = (code - self.min) as usize * self.per;
        self.syms.get(i..i + self.per).unwrap_or(&[])
    }

    /// Modifiers held in a keymap snapshot.
    fn held(&self, keys: &[u8; 32]) -> KeyState {
        let mut st = KeyState::default();
        for code in 0..=255u8 {
            if !logic::key_down(keys, code) {
                continue;
            }
            match self.roles[code as usize] {
                Some(ModRole::Shift) => st.shift = true,
                Some(ModRole::Ctrl) => st.ctrl = true,
                Some(ModRole::Alt) => st.alt = true,
                Some(ModRole::Super) => st.super_ = true,
                Some(ModRole::Level3) => st.level3 = true,
                None => {}
            }
        }
        st
    }
}

struct X11Keys {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl X11Keys {
    fn end(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl KeyListener for X11Keys {
    fn stop(mut self: Box<Self>) {
        self.end();
    }
}

impl Drop for X11Keys {
    fn drop(&mut self) {
        self.end();
    }
}

fn keymap_now(c: &RustConnection) -> Option<[u8; 32]> {
    Some(c.query_keymap().ok()?.reply().ok()?.keys)
}

/// Polls the keyboard state at 200 Hz (X11 gives every client that without special permission)
/// and reports keys that went down since the last poll.
pub(super) fn key_listener(cb: Box<dyn Fn(RawKey) + Send>) -> Option<Box<dyn KeyListener>> {
    let x = Conn::open().ok()?;
    let mut map = Keymap::fetch(&x.c).ok()?;
    // Keys already held when recording starts aren't presses.
    let mut before = keymap_now(&x.c)?;
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let thread = std::thread::Builder::new()
        .name("dollyscope-keys".into())
        .spawn(move || {
            while !stop2.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
                // The server tells every client when the keyboard mapping changes.
                let mut remap = false;
                loop {
                    match x.c.poll_for_event() {
                        Ok(Some(Event::MappingNotify(_))) => remap = true,
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
                if remap && let Ok(m) = Keymap::fetch(&x.c) {
                    map = m;
                }
                let t = clock::now();
                let Some(keys) = keymap_now(&x.c) else { return };
                let pressed = logic::newly_pressed(&before, &keys);
                before = keys;
                if pressed.is_empty() {
                    continue;
                }
                let mut st = map.held(&keys);
                let mask = x.c.query_pointer(x.root).ok().and_then(|ck| ck.reply().ok()).map_or(0, |r| u16::from(r.mask));
                (st.caps_lock, st.num_lock, st.group) = logic::lock_state(mask, map.num_lock_mask);
                let mods = st.mods();
                for code in pressed {
                    let (label, special) = match logic::key_label(code, map.syms(code), &st) {
                        KeyLabel::Skip => continue,
                        KeyLabel::Special(name) => (Some(name.to_string()), true),
                        KeyLabel::Text(s) => (Some(s), false),
                        KeyLabel::Unknown => (None, false),
                    };
                    cb(RawKey { time: t, label, mods, special });
                }
            }
        })
        .ok()?;
    Some(Box::new(X11Keys { stop, thread: Some(thread) }))
}
