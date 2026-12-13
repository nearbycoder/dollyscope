//! The OS-independent logic behind the Linux backend (`linux/`): session detection, keysym
//! labels, cursor names, pixel conversion, crop/scale math and the mapping of PipeWire buffer
//! metadata (crop region, cursor position, timestamps) into the recorded picture. Nothing here
//! touches X11 or PipeWire, so it is unit-tested on every OS.

// Built for tests on every OS; the PipeWire helpers are only used with the `pipewire` feature.
#![cfg_attr(not(all(target_os = "linux", feature = "pipewire")), allow(dead_code))]

use model::{CursorKind, Mods};

// ---- session ----

/// Which display server the screen is captured from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionKind {
    Wayland,
    X11,
    None,
}

/// Picks the capture backend from `WAYLAND_DISPLAY`, `XDG_SESSION_TYPE` and `DISPLAY`. `wayland`
/// says whether this build has the Wayland (portal + PipeWire) backend; without it a Wayland
/// session falls back to X11 through Xwayland when `DISPLAY` is set.
pub(crate) fn detect_session(wayland_display: Option<&str>, session_type: Option<&str>, display: Option<&str>, wayland: bool) -> SessionKind {
    let set = |v: Option<&str>| v.is_some_and(|s| !s.trim().is_empty());
    let on_wayland = set(wayland_display) || session_type.is_some_and(|t| t.trim().eq_ignore_ascii_case("wayland"));
    if wayland && on_wayland {
        SessionKind::Wayland
    } else if set(display) {
        SessionKind::X11
    } else {
        SessionKind::None
    }
}

/// Whether an X11 `DISPLAY` names a local server (a Unix socket), which shared-memory grabs need:
/// ":0", ":1.0", "unix:0" and socket paths are local; "host:0" and SSH's "localhost:10.0" are TCP.
pub(crate) fn display_is_local(display: &str) -> bool {
    let d = display.trim();
    d.starts_with(':') || d.starts_with("unix:") || d.starts_with('/')
}

// ---- rectangles and sizes ----

/// A pixel rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn right(&self) -> i64 {
        self.x as i64 + self.w as i64
    }

    pub fn bottom(&self) -> i64 {
        self.y as i64 + self.h as i64
    }

    /// The overlap of two rectangles, None when they don't overlap.
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let (x0, y0) = (self.x.max(o.x) as i64, self.y.max(o.y) as i64);
        let (x1, y1) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0 as i32, y0 as i32, (x1 - x0) as u32, (y1 - y0) as u32))
    }
}

/// The global pixel rectangle of an area target: `rect` is `[x, y, w, h]` in the display's local
/// coordinates, `display` the display's global bounds. Rounded to whole pixels and clipped to the
/// display; None when nothing is left.
pub(crate) fn area_rect(display: Rect, rect: [f64; 4]) -> Option<Rect> {
    let [x, y, w, h] = rect;
    if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite()) {
        return None;
    }
    let (dw, dh) = (display.w as f64, display.h as f64);
    let x0 = x.round().clamp(0.0, dw);
    let y0 = y.round().clamp(0.0, dh);
    let x1 = (x + w).round().clamp(0.0, dw);
    let y1 = (y + h).round().clamp(0.0, dh);
    (x1 > x0 && y1 > y0).then(|| Rect::new(display.x + x0 as i32, display.y + y0 as i32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// An area target as fractions `[x, y, w, h]` of its display (for Wayland, where the portal picks
/// the monitor and its pixel size is only known once the stream runs). Clipped to the display;
/// None when nothing is left.
pub(crate) fn area_fractions(rect: [f64; 4], bounds: (f64, f64)) -> Option<[f64; 4]> {
    let [x, y, w, h] = rect;
    let (bw, bh) = bounds;
    if !(x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && bw > 0.0 && bh > 0.0) {
        return None;
    }
    let x0 = (x / bw).clamp(0.0, 1.0);
    let y0 = (y / bh).clamp(0.0, 1.0);
    let x1 = ((x + w) / bw).clamp(0.0, 1.0);
    let y1 = ((y + h) / bh).clamp(0.0, 1.0);
    (x1 > x0 && y1 > y0).then_some([x0, y0, x1 - x0, y1 - y0])
}

/// The whole picture as an area.
pub(crate) const FULL_AREA: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

/// Video size for a `w`×`h` source, its longer side capped at `max_long` (0 = native), with even
/// sides (4:2:0 video). Without a cap an odd source is cropped by a pixel rather than resampled.
pub(crate) fn fit_even(w: u32, h: u32, max_long: u32) -> (u32, u32) {
    let long = w.max(h);
    if max_long == 0 || long <= max_long {
        return ((w & !1).max(2), (h & !1).max(2));
    }
    let k = max_long as f64 / long as f64;
    let cap = (max_long & !1).max(2);
    let even = |v: f64| ((((v / 2.0).round()) as u32) * 2).clamp(2, cap);
    (even(w as f64 * k), even(h as f64 * k))
}

/// Where the readable part of a capture lands in the output picture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    /// Output pixels per source pixel.
    pub scale_x: f64,
    pub scale_y: f64,
    /// The source maps 1:1 (the output is the source minus at most an odd row/column).
    pub crop: bool,
    /// Where the readable part goes in the output.
    pub dst: Rect,
    /// The readable part fills the output 1:1, so it can be passed on untouched.
    pub direct: bool,
}

/// Places a capture into an `out_w`×`out_h` picture. `full` is the whole captured rectangle (a
/// window can be partly off-screen) and `visible` the part that can be read; both in the same
/// coordinates (desktop or buffer pixels).
pub(crate) fn place(full: Rect, visible: Rect, out_w: u32, out_h: u32) -> Placement {
    let crop_fits = |src: u32, out: u32| out <= src && src - out <= 1;
    let crop = crop_fits(full.w, out_w) && crop_fits(full.h, out_h);
    let (sx, sy) = if crop { (1.0, 1.0) } else { (out_w as f64 / full.w.max(1) as f64, out_h as f64 / full.h.max(1) as f64) };
    let map = |v: i64, origin: i32, s: f64, max: u32| (((v - origin as i64) as f64 * s).round() as i64).clamp(0, max as i64);
    let x0 = map(visible.x as i64, full.x, sx, out_w);
    let y0 = map(visible.y as i64, full.y, sy, out_h);
    let x1 = map(visible.right(), full.x, sx, out_w);
    let y1 = map(visible.bottom(), full.y, sy, out_h);
    let dst = Rect::new(x0 as i32, y0 as i32, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32);
    Placement { scale_x: sx, scale_y: sy, crop, dst, direct: crop && visible == full }
}

/// The on-screen rectangle of an X11 client window: grown by the window manager's frame
/// (`_NET_FRAME_EXTENTS`) and shrunk by client-side shadows (`_GTK_FRAME_EXTENTS`). Extents are
/// `[left, right, top, bottom]`.
pub(crate) fn window_rect(client: Rect, frame: Option<[u32; 4]>, shadow: Option<[u32; 4]>) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (client.x as i64, client.y as i64, client.right(), client.bottom());
    if let Some([l, r, t, b]) = frame {
        x0 -= l as i64;
        x1 += r as i64;
        y0 -= t as i64;
        y1 += b as i64;
    }
    if let Some([l, r, t, b]) = shadow {
        // Only when the shadows leave something of the window.
        let (nx0, nx1, ny0, ny1) = (x0 + l as i64, x1 - r as i64, y0 + t as i64, y1 - b as i64);
        if nx1 > nx0 && ny1 > ny0 {
            (x0, x1, y0, y1) = (nx0, nx1, ny0, ny1);
        }
    }
    let clamp = |v: i64| v.clamp(i32::MIN as i64, i32::MAX as i64);
    Rect::new(clamp(x0) as i32, clamp(y0) as i32, (x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32)
}

// ---- names ----

/// A friendly display name from a RandR connector name ("eDP-1", "HDMI-1"); `index` is the
/// display's position in the list.
pub(crate) fn display_name(connector: &str, index: usize) -> String {
    let c = connector.to_ascii_lowercase();
    if c.starts_with("edp") || c.starts_with("lvds") || c.starts_with("dsi") {
        "Built-in Display".into()
    } else if connector.is_empty() {
        format!("Display {}", index + 1)
    } else {
        format!("Display {} ({connector})", index + 1)
    }
}

/// `(instance, class)` from an X11 `WM_CLASS` property value ("firefox\0Firefox\0").
pub(crate) fn wm_class(value: &[u8]) -> (String, String) {
    let mut parts = value.split(|&b| b == 0).map(|p| String::from_utf8_lossy(p).trim().to_string());
    let instance = parts.next().unwrap_or_default();
    let class = parts.next().unwrap_or_default();
    (instance, class)
}

/// The app name to show for a window: its `WM_CLASS` class (or instance), with reverse-DNS ids
/// ("org.gnome.Nautilus") shortened to their last part.
pub(crate) fn app_name(instance: &str, class: &str) -> String {
    let name = if class.is_empty() { instance } else { class };
    match name.rsplit_once('.') {
        Some((prefix, last)) if prefix.contains('.') && !last.is_empty() => last.to_string(),
        _ => name.to_string(),
    }
}

/// `Xft.dpi` from the X resource database string (the root window's `RESOURCE_MANAGER`).
pub(crate) fn xft_dpi(resources: &str) -> Option<f64> {
    resources
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            (k.trim() == "Xft.dpi").then(|| v.trim().parse::<f64>().ok()).flatten()
        })
        .filter(|d| d.is_finite() && *d > 0.0)
}

/// Desktop scale (device pixels per logical point) from `Xft.dpi` (96 dpi = 1×).
pub(crate) fn scale_from_dpi(dpi: Option<f64>) -> f64 {
    dpi.map_or(1.0, |d| (d / 96.0).clamp(1.0, 4.0))
}

// ---- cursors ----

/// The kind of an X cursor from its name (`XFixesGetCursorImageAndName`): CSS names ("pointer")
/// and the legacy X cursor-font names ("hand2") themes alias them to. Unknown or unnamed cursors
/// are `Custom` (drawn from the captured image).
pub(crate) fn cursor_kind(name: &str) -> CursorKind {
    match name.trim().to_ascii_lowercase().as_str() {
        "default" | "left_ptr" | "arrow" | "top_left_arrow" => CursorKind::Arrow,
        "pointer" | "hand" | "hand1" | "hand2" | "pointing_hand" => CursorKind::Pointer,
        "text" | "xterm" | "ibeam" | "vertical-text" => CursorKind::IBeam,
        "crosshair" | "cross" | "tcross" | "cross_reverse" | "diamond_cross" | "cell" | "plus" => CursorKind::Crosshair,
        "move" | "fleur" | "all-scroll" | "size_all" => CursorKind::Move,
        "ew-resize" | "col-resize" | "e-resize" | "w-resize" | "h_double_arrow" | "sb_h_double_arrow" | "size_hor" | "split_h" | "left_side" | "right_side" => {
            CursorKind::ResizeEw
        }
        "ns-resize" | "row-resize" | "n-resize" | "s-resize" | "v_double_arrow" | "sb_v_double_arrow" | "double_arrow" | "size_ver" | "split_v"
        | "top_side" | "bottom_side" => CursorKind::ResizeNs,
        "nwse-resize" | "nw-resize" | "se-resize" | "top_left_corner" | "bottom_right_corner" | "size_fdiag" | "bd_double_arrow" => CursorKind::ResizeNwse,
        "nesw-resize" | "ne-resize" | "sw-resize" | "top_right_corner" | "bottom_left_corner" | "size_bdiag" | "fd_double_arrow" => CursorKind::ResizeNesw,
        "not-allowed" | "no-drop" | "crossed_circle" | "forbidden" | "circle" | "dnd-no-drop" | "dnd-none" => CursorKind::NotAllowed,
        "wait" | "watch" | "progress" | "left_ptr_watch" | "half-busy" | "busy" => CursorKind::Wait,
        "grab" | "openhand" => CursorKind::Grab,
        "grabbing" | "closedhand" => CursorKind::Grabbing,
        _ => CursorKind::Custom,
    }
}

/// XFixes cursor pixels (`0xAARRGGBB`, premultiplied alpha) as straight-alpha RGBA bytes, which
/// is what PNG stores.
pub(crate) fn argb_premul_to_rgba(pixels: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        let a = (p >> 24) as u8;
        let un = |c: u8| match a {
            0 => 0,
            255 => c,
            _ => ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8,
        };
        out.extend_from_slice(&[un((p >> 16) as u8), un((p >> 8) as u8), un(p as u8), a]);
    }
    out
}

/// FNV-1a, continuing from `h` (start with [`FNV_OFFSET`]).
pub(crate) fn fnv1a(mut h: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub(crate) const FNV_OFFSET: u64 = 0xcbf29ce484222325;

/// Identity of a cursor image (size, hot spot and pixels), so the same shape created by different
/// clients is stored once.
pub(crate) fn cursor_key(width: u16, height: u16, hot_x: u16, hot_y: u16, pixels: &[u32]) -> u64 {
    let mut h = FNV_OFFSET;
    for v in [width, height, hot_x, hot_y] {
        h = fnv1a(h, &v.to_le_bytes());
    }
    for p in pixels {
        h = fnv1a(h, &p.to_le_bytes());
    }
    h
}

// ---- keys ----

/// X11 keysyms used for labels (from `X11/keysymdef.h`).
pub(crate) mod keysym {
    pub const NO_SYMBOL: u32 = 0;
    pub const SPACE: u32 = 0x0020;
    pub const ISO_LOCK: u32 = 0xfe01;
    pub const ISO_LEVEL3_SHIFT: u32 = 0xfe03;
    pub const ISO_LEVEL5_LOCK: u32 = 0xfe13;
    pub const ISO_LEFT_TAB: u32 = 0xfe20;
    pub const ISO_ENTER: u32 = 0xfe34;
    pub const DEAD_FIRST: u32 = 0xfe50;
    pub const DEAD_LAST: u32 = 0xfe93;
    pub const BACKSPACE: u32 = 0xff08;
    pub const TAB: u32 = 0xff09;
    pub const RETURN: u32 = 0xff0d;
    pub const PAUSE: u32 = 0xff13;
    pub const SCROLL_LOCK: u32 = 0xff14;
    pub const ESCAPE: u32 = 0xff1b;
    pub const MULTI_KEY: u32 = 0xff20;
    pub const HOME: u32 = 0xff50;
    pub const LEFT: u32 = 0xff51;
    pub const UP: u32 = 0xff52;
    pub const RIGHT: u32 = 0xff53;
    pub const DOWN: u32 = 0xff54;
    pub const PAGE_UP: u32 = 0xff55;
    pub const PAGE_DOWN: u32 = 0xff56;
    pub const END: u32 = 0xff57;
    pub const PRINT: u32 = 0xff61;
    pub const INSERT: u32 = 0xff63;
    pub const MENU: u32 = 0xff67;
    pub const MODE_SWITCH: u32 = 0xff7e;
    pub const NUM_LOCK: u32 = 0xff7f;
    pub const KP_SPACE: u32 = 0xff80;
    pub const KP_TAB: u32 = 0xff89;
    pub const KP_ENTER: u32 = 0xff8d;
    pub const KP_HOME: u32 = 0xff95;
    pub const KP_LEFT: u32 = 0xff96;
    pub const KP_UP: u32 = 0xff97;
    pub const KP_RIGHT: u32 = 0xff98;
    pub const KP_DOWN: u32 = 0xff99;
    pub const KP_PAGE_UP: u32 = 0xff9a;
    pub const KP_PAGE_DOWN: u32 = 0xff9b;
    pub const KP_END: u32 = 0xff9c;
    pub const KP_INSERT: u32 = 0xff9e;
    pub const KP_DELETE: u32 = 0xff9f;
    pub const KP_MULTIPLY: u32 = 0xffaa;
    pub const KP_ADD: u32 = 0xffab;
    pub const KP_SEPARATOR: u32 = 0xffac;
    pub const KP_SUBTRACT: u32 = 0xffad;
    pub const KP_DECIMAL: u32 = 0xffae;
    pub const KP_DIVIDE: u32 = 0xffaf;
    pub const KP_0: u32 = 0xffb0;
    pub const KP_9: u32 = 0xffb9;
    pub const KP_EQUAL: u32 = 0xffbd;
    pub const F1: u32 = 0xffbe;
    pub const F24: u32 = 0xffd5;
    pub const SHIFT_L: u32 = 0xffe1;
    pub const SHIFT_R: u32 = 0xffe2;
    pub const CONTROL_L: u32 = 0xffe3;
    pub const CONTROL_R: u32 = 0xffe4;
    pub const CAPS_LOCK: u32 = 0xffe5;
    pub const SHIFT_LOCK: u32 = 0xffe6;
    pub const META_L: u32 = 0xffe7;
    pub const META_R: u32 = 0xffe8;
    pub const ALT_L: u32 = 0xffe9;
    pub const ALT_R: u32 = 0xffea;
    pub const SUPER_L: u32 = 0xffeb;
    pub const SUPER_R: u32 = 0xffec;
    pub const HYPER_L: u32 = 0xffed;
    pub const HYPER_R: u32 = 0xffee;
    pub const DELETE: u32 = 0xffff;
    pub const EURO_SIGN: u32 = 0x20ac;
    /// Vendor keysyms (XF86 media and hardware keys) start here.
    pub const VENDOR_FIRST: u32 = 0x1000_0000;
}

/// What a held modifier key contributes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModRole {
    Shift,
    Ctrl,
    Alt,
    /// The Super ("Windows") key, recorded as `cmd`.
    Super,
    /// AltGr (`ISO_Level3_Shift`): picks the third level of a key.
    Level3,
}

/// The modifier role of a key from its first keysym.
pub(crate) fn modifier_role(sym: u32) -> Option<ModRole> {
    use keysym::*;
    Some(match sym {
        SHIFT_L | SHIFT_R => ModRole::Shift,
        CONTROL_L | CONTROL_R => ModRole::Ctrl,
        ALT_L | ALT_R | META_L | META_R => ModRole::Alt,
        SUPER_L | SUPER_R | HYPER_L | HYPER_R => ModRole::Super,
        ISO_LEVEL3_SHIFT | MODE_SWITCH => ModRole::Level3,
        _ => return None,
    })
}

/// Keys that only modify or lock others: pressing one alone is not recorded (like macOS, where
/// they arrive as flag changes, not key-downs).
pub(crate) fn is_modifier_key(sym: u32) -> bool {
    use keysym::*;
    modifier_role(sym).is_some() || matches!(sym, CAPS_LOCK | SHIFT_LOCK | NUM_LOCK | SCROLL_LOCK | MULTI_KEY) || (ISO_LOCK..=ISO_LEVEL5_LOCK).contains(&sym)
}

fn is_keypad(sym: u32) -> bool {
    (keysym::KP_SPACE..=keysym::KP_EQUAL).contains(&sym)
}

const F_NAMES: [&str; 24] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23",
    "F24",
];

/// Names of non-text keys, spelled exactly like the macOS backend's.
pub(crate) fn special_name(sym: u32) -> Option<&'static str> {
    use keysym::*;
    Some(match sym {
        RETURN | KP_ENTER | ISO_ENTER => "Enter",
        TAB | KP_TAB | ISO_LEFT_TAB => "Tab",
        SPACE | KP_SPACE => "Space",
        BACKSPACE => "Backspace",
        ESCAPE => "Escape",
        DELETE | KP_DELETE => "Delete",
        HOME | KP_HOME => "Home",
        END | KP_END => "End",
        PAGE_UP | KP_PAGE_UP => "PageUp",
        PAGE_DOWN | KP_PAGE_DOWN => "PageDown",
        LEFT | KP_LEFT => "Left",
        RIGHT | KP_RIGHT => "Right",
        UP | KP_UP => "Up",
        DOWN | KP_DOWN => "Down",
        F1..=F24 => F_NAMES[(sym - F1) as usize],
        INSERT | KP_INSERT => "Insert",
        PRINT => "Print",
        PAUSE => "Pause",
        MENU => "Menu",
        _ => return None,
    })
}

/// The character a keysym types: Latin-1 and Unicode keysyms, the euro sign and keypad digits
/// and operators. Legacy non-Latin keysyms (old Cyrillic/Greek tables) are not mapped.
pub(crate) fn keysym_char(sym: u32) -> Option<char> {
    use keysym::*;
    let c = match sym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(sym),
        0x0100_0100..=0x0110_ffff => char::from_u32(sym - 0x0100_0000),
        EURO_SIGN => Some('€'),
        KP_0..=KP_9 => char::from_digit(sym - KP_0, 10),
        KP_MULTIPLY => Some('*'),
        KP_ADD => Some('+'),
        KP_SEPARATOR => Some(','),
        KP_SUBTRACT => Some('-'),
        KP_DECIMAL => Some('.'),
        KP_DIVIDE => Some('/'),
        KP_EQUAL => Some('='),
        _ => None,
    }?;
    (!c.is_control()).then_some(c)
}

/// The single-character uppercase of a lowercase letter.
fn single_upper(c: char) -> Option<char> {
    let mut u = c.to_uppercase();
    let first = u.next()?;
    (u.next().is_none() && first != c).then_some(first)
}

fn upper(c: char) -> char {
    single_upper(c).unwrap_or(c)
}

/// The US-layout name of an evdev key code (X key code = evdev + 8), for shortcuts typed on a
/// layout whose letters aren't Latin (the macOS backend names shortcut keys the same way).
pub(crate) fn us_key(keycode: u8) -> Option<&'static str> {
    const ROW1: [&str; 12] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "="];
    const ROW2: [&str; 12] = ["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P", "[", "]"];
    const ROW3: [&str; 12] = ["A", "S", "D", "F", "G", "H", "J", "K", "L", ";", "'", "`"];
    const ROW4: [&str; 10] = ["Z", "X", "C", "V", "B", "N", "M", ",", ".", "/"];
    let k = keycode as usize;
    match k {
        10..=21 => Some(ROW1[k - 10]),
        24..=35 => Some(ROW2[k - 24]),
        38..=49 => Some(ROW3[k - 38]),
        51 => Some("\\"),
        52..=61 => Some(ROW4[k - 52]),
        _ => None,
    }
}

/// Modifier and lock state when a key went down.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct KeyState {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_: bool,
    /// AltGr held.
    pub level3: bool,
    pub caps_lock: bool,
    pub num_lock: bool,
    /// The active keyboard group (layout), 0-based.
    pub group: u8,
}

impl KeyState {
    pub fn mods(&self) -> Mods {
        Mods { cmd: self.super_, ctrl: self.ctrl, alt: self.alt, shift: self.shift }
    }

    fn command(&self) -> bool {
        self.ctrl || self.alt || self.super_
    }
}

/// What to record for a key-down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum KeyLabel {
    /// A modifier or lock key alone, or a vendor (media) key: not recorded.
    Skip,
    /// A non-text key ("Enter", "F5").
    Special(&'static str),
    /// A text key: the character it types, or for shortcuts the key's uppercase name.
    Text(String),
    /// A key without a known label (recorded for timing only).
    Unknown,
}

/// The first and second level of a key in `group` (X11 core keyboard encoding: group 1 is
/// `syms[0..2]`, group 2 `syms[2..4]`; an empty group falls back to the first).
fn group_levels(syms: &[u32], group: u8) -> (u32, u32) {
    let at = |i: usize| syms.get(i).copied().unwrap_or(keysym::NO_SYMBOL);
    let g = if group == 1 { 2 } else { 0 };
    match (at(g), at(g + 1)) {
        (keysym::NO_SYMBOL, keysym::NO_SYMBOL) => (at(0), at(1)),
        pair => pair,
    }
}

/// The character a non-command key types, following Shift, Caps Lock (which only affects letters,
/// and cancels with Shift as in XKB's alphabetic key type) and AltGr (the third and fourth levels,
/// which XKB's core mapping puts at `syms[4..6]` for group 1 and `syms[6..8]` for group 2).
fn typed_char(syms: &[u32], st: &KeyState) -> Option<char> {
    if st.level3 {
        let base = if st.group == 1 { 6 } else { 4 };
        let pick = syms.get(base + st.shift as usize).copied().filter(|&s| s != keysym::NO_SYMBOL);
        if let Some(c) = pick.and_then(keysym_char) {
            return Some(c);
        }
    }
    let (k1, k2) = group_levels(syms, st.group);
    let c1 = keysym_char(k1);
    let c2 = if k2 == keysym::NO_SYMBOL { c1.map(upper) } else { keysym_char(k2) };
    let letter = c1.is_some_and(|c| single_upper(c).is_some());
    match (st.shift, st.caps_lock && letter) {
        (false, false) => c1,
        (false, true) => c1.map(upper),
        (true, false) => c2.or(c1),
        (true, true) => c1,
    }
}

/// The label for a key-down. `syms` are the key's keysyms (`GetKeyboardMapping`), `keycode` its
/// X key code. Special keys get their names; with Ctrl/Alt/Super held a text key is named by its
/// unshifted, uppercased symbol ("Ctrl+Shift+T" → "T"); otherwise it's the character typed.
pub(crate) fn key_label(keycode: u8, syms: &[u32], st: &KeyState) -> KeyLabel {
    let Some(&base) = syms.iter().find(|&&s| s != keysym::NO_SYMBOL) else { return KeyLabel::Skip };
    if is_modifier_key(base) || base >= keysym::VENDOR_FIRST {
        return KeyLabel::Skip;
    }
    let (k1, k2) = group_levels(syms, st.group);
    let special = if is_keypad(k1) || is_keypad(k2) {
        // Keypad: Num Lock (without Shift) selects the digit level, else the navigation level.
        let sym = if st.num_lock && !st.shift && is_keypad(k2) { k2 } else { k1 };
        if let Some(name) = special_name(sym) {
            return KeyLabel::Special(name);
        }
        return keysym_char(sym).map_or(KeyLabel::Unknown, |c| KeyLabel::Text(c.to_string()));
    } else {
        special_name(k1).or_else(|| special_name(base))
    };
    if let Some(name) = special {
        return KeyLabel::Special(name);
    }
    if (keysym::DEAD_FIRST..=keysym::DEAD_LAST).contains(&base) {
        return KeyLabel::Unknown;
    }
    if st.command() {
        let latin = keysym_char(base).filter(|c| c.is_ascii_graphic()).map(|c| c.to_ascii_uppercase().to_string());
        return latin
            .or_else(|| us_key(keycode).map(str::to_string))
            .or_else(|| keysym_char(k1).map(|c| upper(c).to_string()))
            .map_or(KeyLabel::Unknown, KeyLabel::Text);
    }
    typed_char(syms, st).map_or(KeyLabel::Unknown, |c| KeyLabel::Text(c.to_string()))
}

/// Whether `keycode` is down in a `QueryKeymap` bit vector.
pub(crate) fn key_down(keys: &[u8; 32], keycode: u8) -> bool {
    keys[keycode as usize / 8] & (1 << (keycode % 8)) != 0
}

/// Key codes down in `now` but not in `before`.
pub(crate) fn newly_pressed(before: &[u8; 32], now: &[u8; 32]) -> Vec<u8> {
    let mut out = Vec::new();
    for (byte_idx, (&b, &n)) in before.iter().zip(now).enumerate() {
        let mut diff = n & !b;
        let base = (byte_idx as u8) << 3;
        while diff != 0 {
            let bit = diff.trailing_zeros() as u8;
            out.push(base + bit);
            diff &= diff - 1;
        }
    }
    out
}

// ---- pixels ----

/// A 32-bit-per-pixel picture (BGRA/BGRx, or RGBA/RGBx before a swap).
#[derive(Clone, Copy)]
pub(crate) struct Image<'a> {
    pub data: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub stride: usize,
}

pub(crate) struct ImageMut<'a> {
    pub data: &'a mut [u8],
    pub width: u32,
    pub height: u32,
    pub stride: usize,
}

/// Whether a buffer of `len` bytes holds `h` rows of `w` pixels at `stride`.
pub(crate) fn fits(len: usize, w: u32, h: u32, stride: usize) -> bool {
    let row = w as usize * 4;
    if w == 0 || h == 0 {
        return true;
    }
    stride >= row && (h as usize - 1).checked_mul(stride).and_then(|v| v.checked_add(row)).is_some_and(|need| need <= len)
}

/// Fixed-point weight sum (1.0).
const ONE: u32 = 1 << 14;

/// Precomputed source taps for one axis.
#[derive(Debug, Default)]
struct Axis {
    /// Per destination index: first source index, offset into `weights`, tap count.
    spans: Vec<(usize, usize, usize)>,
    weights: Vec<u32>,
}

impl Axis {
    /// Area averaging when shrinking (each output pixel averages the source pixels it covers,
    /// weighted by coverage), linear interpolation when growing.
    fn new(src: usize, dst: usize) -> Self {
        let mut axis = Axis { spans: Vec::with_capacity(dst), weights: Vec::new() };
        let scale = src as f64 / dst as f64;
        for d in 0..dst {
            let (start, raw): (usize, Vec<f64>) = if scale >= 1.0 {
                let a = d as f64 * scale;
                let b = (a + scale).min(src as f64);
                let i0 = (a.floor() as usize).min(src - 1);
                let i1 = (b.ceil() as usize).clamp(i0 + 1, src);
                (i0, (i0..i1).map(|i| (b.min(i as f64 + 1.0) - a.max(i as f64)).max(0.0)).collect())
            } else {
                let c = ((d as f64 + 0.5) * scale - 0.5).clamp(0.0, (src - 1) as f64);
                let i0 = c.floor() as usize;
                let f = c - i0 as f64;
                if i0 + 1 < src && f > 1e-9 { (i0, vec![1.0 - f, f]) } else { (i0, vec![1.0]) }
            };
            let total: f64 = raw.iter().sum::<f64>().max(1e-12);
            let mut w: Vec<u32> = raw.iter().map(|v| (v / total * ONE as f64).round() as u32).collect();
            // Make the weights sum to exactly ONE so flat colors stay exact.
            let sum: i64 = w.iter().map(|&v| v as i64).sum();
            if let Some(m) = (0..w.len()).max_by_key(|&i| w[i]) {
                w[m] = (w[m] as i64 + ONE as i64 - sum).max(0) as u32;
            }
            axis.spans.push((start, axis.weights.len(), w.len()));
            axis.weights.extend(w);
        }
        axis
    }
}

enum Plan {
    Copy,
    /// Whole-number shrink by the same factor on both axes: average k×k blocks.
    Box(usize),
    Area(Axis, Axis),
}

/// Resamples 32-bit pixels between sizes, optionally swapping R and B (RGBx → BGRx) on the way.
#[derive(Default)]
pub(crate) struct Scaler {
    plan: Option<((u32, u32, u32, u32), Plan)>,
    tmp: Vec<u8>,
    acc: Vec<u32>,
    last_dst: Option<(u32, u32, Rect)>,
}

impl Scaler {
    /// Scales `src` to fill `dst`. Returns false (leaving `dst` as it was) when a buffer is
    /// smaller than its size says.
    pub fn run(&mut self, src: &Image, dst: &mut ImageMut, swap_rb: bool) -> bool {
        if !fits(src.data.len(), src.width, src.height, src.stride) || !fits(dst.data.len(), dst.width, dst.height, dst.stride) {
            return false;
        }
        if src.width == 0 || src.height == 0 || dst.width == 0 || dst.height == 0 {
            return true;
        }
        let key = (src.width, src.height, dst.width, dst.height);
        if self.plan.as_ref().is_none_or(|(k, _)| *k != key) {
            let (sw, sh, dw, dh) = (src.width as usize, src.height as usize, dst.width as usize, dst.height as usize);
            let plan = if sw == dw && sh == dh {
                Plan::Copy
            } else if sw % dw == 0 && sh % dh == 0 && sw / dw == sh / dh && (2..=8).contains(&(sw / dw)) {
                Plan::Box(sw / dw)
            } else {
                Plan::Area(Axis::new(sw, dw), Axis::new(sh, dh))
            };
            self.plan = Some((key, plan));
        }
        let Some((_, plan)) = &self.plan else { return false };
        match plan {
            Plan::Copy => copy(src, dst, swap_rb),
            Plan::Box(k) => box_shrink(src, dst, *k, swap_rb),
            Plan::Area(h, v) => area(src, dst, h, v, &mut self.tmp, &mut self.acc, swap_rb),
        }
        true
    }
}

fn copy(src: &Image, dst: &mut ImageMut, swap_rb: bool) {
    let row = dst.width as usize * 4;
    for y in 0..dst.height as usize {
        let s = &src.data[y * src.stride..y * src.stride + row];
        let d = &mut dst.data[y * dst.stride..y * dst.stride + row];
        if swap_rb {
            for (dp, sp) in d.chunks_exact_mut(4).zip(s.chunks_exact(4)) {
                dp.copy_from_slice(&[sp[2], sp[1], sp[0], sp[3]]);
            }
        } else {
            d.copy_from_slice(s);
        }
    }
}

fn box_shrink(src: &Image, dst: &mut ImageMut, k: usize, swap_rb: bool) {
    let (dw, dh) = (dst.width as usize, dst.height as usize);
    if k == 2 {
        for y in 0..dh {
            let r0 = &src.data[(y * 2) * src.stride..(y * 2) * src.stride + dw * 8];
            let r1 = &src.data[(y * 2 + 1) * src.stride..(y * 2 + 1) * src.stride + dw * 8];
            let out = &mut dst.data[y * dst.stride..y * dst.stride + dw * 4];
            for ((px, p), q) in out.chunks_exact_mut(4).zip(r0.chunks_exact(8)).zip(r1.chunks_exact(8)) {
                let c0 = ((p[0] as u32 + p[4] as u32 + q[0] as u32 + q[4] as u32 + 2) >> 2) as u8;
                let c1 = ((p[1] as u32 + p[5] as u32 + q[1] as u32 + q[5] as u32 + 2) >> 2) as u8;
                let c2 = ((p[2] as u32 + p[6] as u32 + q[2] as u32 + q[6] as u32 + 2) >> 2) as u8;
                let c3 = ((p[3] as u32 + p[7] as u32 + q[3] as u32 + q[7] as u32 + 2) >> 2) as u8;
                if swap_rb {
                    px.copy_from_slice(&[c2, c1, c0, c3]);
                } else {
                    px.copy_from_slice(&[c0, c1, c2, c3]);
                }
            }
        }
        return;
    }
    let (n, half) = ((k * k) as u32, (k * k / 2) as u32);
    for y in 0..dh {
        let out = &mut dst.data[y * dst.stride..y * dst.stride + dw * 4];
        for (x, px) in out.chunks_exact_mut(4).enumerate() {
            let mut acc = [0u32; 4];
            for j in 0..k {
                let row = (y * k + j) * src.stride + x * k * 4;
                for p in src.data[row..row + k * 4].chunks_exact(4) {
                    for c in 0..4 {
                        acc[c] += p[c] as u32;
                    }
                }
            }
            let r0 = ((acc[0] + half) / n) as u8;
            let g = ((acc[1] + half) / n) as u8;
            let b0 = ((acc[2] + half) / n) as u8;
            let a = ((acc[3] + half) / n) as u8;
            if swap_rb {
                px.copy_from_slice(&[b0, g, r0, a]);
            } else {
                px.copy_from_slice(&[r0, g, b0, a]);
            }
        }
    }
}

fn area(src: &Image, dst: &mut ImageMut, h: &Axis, v: &Axis, tmp: &mut Vec<u8>, acc: &mut Vec<u32>, swap_rb: bool) {
    let (dw, dh) = (dst.width as usize, dst.height as usize);
    let row = dw * 4;
    // Rolling ring buffer of horizontally scaled source rows: keeps only the rows in the active
    // vertical span (~24 KB instead of a 22 MB full-frame intermediate).
    let slots = v.spans.iter().take(dh).map(|&(_, _, n)| n).max().unwrap_or(1).max(1);
    let ring_bytes = row * slots;
    if tmp.len() != ring_bytes {
        tmp.resize(ring_bytes, 0);
    }
    if acc.len() != row {
        acc.resize(row, 0);
    }
    let mut next_src_y = 0usize;
    for (y, &(start, off, n)) in v.spans.iter().enumerate().take(dh) {
        if next_src_y < start {
            next_src_y = start;
        }
        while next_src_y < start + n {
            let s = &src.data[next_src_y * src.stride..];
            let slot = next_src_y % slots;
            let t = &mut tmp[slot * row..(slot + 1) * row];
            for (x, &(hx, hoff, hn)) in h.spans.iter().enumerate() {
                let mut a = [0u32; 4];
                for (i, &w) in h.weights[hoff..hoff + hn].iter().enumerate() {
                    let p = &s[(hx + i) * 4..(hx + i) * 4 + 4];
                    for c in 0..4 {
                        a[c] += w * p[c] as u32;
                    }
                }
                for c in 0..4 {
                    t[x * 4 + c] = ((a[c] + ONE / 2) >> 14) as u8;
                }
            }
            next_src_y += 1;
        }
        acc.fill(0);
        for (j, &w) in v.weights[off..off + n].iter().enumerate() {
            let slot = (start + j) % slots;
            let t = &tmp[slot * row..(slot + 1) * row];
            for (a, &p) in acc.iter_mut().zip(t) {
                *a += w * p as u32;
            }
        }
        let d = &mut dst.data[y * dst.stride..y * dst.stride + row];
        if swap_rb {
            for (dp, ap) in d.chunks_exact_mut(4).zip(acc.chunks_exact(4)) {
                dp[0] = ((ap[2] + ONE / 2) >> 14) as u8;
                dp[1] = ((ap[1] + ONE / 2) >> 14) as u8;
                dp[2] = ((ap[0] + ONE / 2) >> 14) as u8;
                dp[3] = ((ap[3] + ONE / 2) >> 14) as u8;
            }
        } else {
            for (o, &a) in d.iter_mut().zip(acc.iter()) {
                *o = ((a + ONE / 2) >> 14) as u8;
            }
        }
    }
}

/// Draws the readable part of a capture (`src`, already cut to the visible rectangle) into a
/// tightly packed `out_w`×`out_h` picture at `p.dst`, black elsewhere. False when `src` is
/// smaller than its size says.
pub(crate) fn compose(scaler: &mut Scaler, src: &Image, p: &Placement, canvas: &mut Vec<u8>, out_w: u32, out_h: u32, swap_rb: bool) -> bool {
    let stride = out_w as usize * 4;
    let need = stride * out_h as usize;
    let resized = canvas.len() != need;
    if resized {
        canvas.resize(need, 0);
    }
    let key = (out_w, out_h, p.dst);
    if p.dst != Rect::new(0, 0, out_w, out_h) && (resized || scaler.last_dst != Some(key)) {
        canvas.fill(0);
    }
    scaler.last_dst = Some(key);
    if p.dst.is_empty() {
        return true;
    }
    let off = p.dst.y as usize * stride + p.dst.x as usize * 4;
    if p.crop {
        // 1:1: the visible part's top-left, minus an odd edge pixel at most.
        let (w, h) = (p.dst.w.min(src.width), p.dst.h.min(src.height));
        let src = Image { width: w, height: h, ..*src };
        let mut dst = ImageMut { data: &mut canvas[off..], width: w, height: h, stride };
        scaler.run(&src, &mut dst, swap_rb)
    } else {
        let mut dst = ImageMut { data: &mut canvas[off..], width: p.dst.w, height: p.dst.h, stride };
        scaler.run(src, &mut dst, swap_rb)
    }
}

// ---- PipeWire buffers ----

/// The part of a PipeWire video buffer that is recorded, and how it maps to the output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct BufferView {
    /// Rectangle to read, in buffer pixels.
    pub src: Rect,
    /// Where the pointer position from cursor metadata (relative to the cropped picture) starts
    /// in the recorded rectangle.
    pub cursor_origin: (i32, i32),
    pub placement: Placement,
}

/// Maps a buffer of `frame` size, with the producer's crop region (`SPA_META_VideoCrop`, when
/// valid), to the `out` picture. `area` is the recorded part as fractions of the cropped picture
/// ([`FULL_AREA`] for a whole monitor or window). None when nothing is left to read.
pub(crate) fn buffer_view(frame: (u32, u32), crop: Option<Rect>, area: [f64; 4], out: (u32, u32)) -> Option<BufferView> {
    let whole = Rect::new(0, 0, frame.0, frame.1);
    let content = crop.and_then(|c| c.intersect(&whole)).unwrap_or(whole);
    if content.is_empty() {
        return None;
    }
    let [fx, fy, fw, fh] = area;
    let (cw, ch) = (content.w as f64, content.h as f64);
    let x0 = (fx * cw).round().clamp(0.0, cw);
    let y0 = (fy * ch).round().clamp(0.0, ch);
    let x1 = ((fx + fw) * cw).round().clamp(0.0, cw);
    let y1 = ((fy + fh) * ch).round().clamp(0.0, ch);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let src = Rect::new(content.x + x0 as i32, content.y + y0 as i32, (x1 - x0) as u32, (y1 - y0) as u32);
    Some(BufferView { src, cursor_origin: (x0 as i32, y0 as i32), placement: place(src, src, out.0, out.1) })
}

/// Video size for recording `area` (fractions, see [`buffer_view`]) of a `content`-sized picture,
/// rounded the same way `buffer_view` cuts the area so the two agree.
pub(crate) fn area_output(content: (u32, u32), area: [f64; 4], max_long: u32) -> (u32, u32) {
    let [fx, fy, fw, fh] = area;
    let (cw, ch) = (content.0 as f64, content.1 as f64);
    let span = |f0: f64, f1: f64, c: f64| (((f0 + f1) * c).round().clamp(0.0, c) - (f0 * c).round().clamp(0.0, c)).max(1.0) as u32;
    fit_even(span(fx, fw, cw), span(fy, fh, ch), max_long)
}

/// The pointer position from `SPA_META_Cursor` (pixels relative to the cropped picture) in output
/// pixels.
pub(crate) fn cursor_in_output(pos: (i32, i32), view: &BufferView) -> (f32, f32) {
    let x = (pos.0 as i64 - view.cursor_origin.0 as i64) as f64 * view.placement.scale_x;
    let y = (pos.1 as i64 - view.cursor_origin.1 as i64) as f64 * view.placement.scale_y;
    (x as f32, y as f32)
}

/// Capture-clock seconds for a PipeWire buffer: its presentation timestamp (`SPA_META_Header`
/// `pts`, CLOCK_MONOTONIC nanoseconds — the clock [`crate::clock::now`] reads) when plausible,
/// else `now`.
pub(crate) fn buffer_time(pts_ns: Option<i64>, now: f64) -> f64 {
    match pts_ns {
        Some(p) if p > 0 => {
            let t = p as f64 * 1e-9;
            if (now - t).abs() < 1.0 { t } else { now }
        }
        _ => now,
    }
}

/// Byte size of `SPA_META_Cursor` metadata with room for a `w`×`h` 32-bit cursor bitmap, given
/// the sizes of `spa_meta_cursor` and `spa_meta_bitmap` (what PipeWire consumers request).
pub(crate) fn cursor_meta_size(cursor_struct: usize, bitmap_struct: usize, w: u32, h: u32) -> i32 {
    (cursor_struct as i64 + bitmap_struct as i64 + w as i64 * h as i64 * 4).min(i32::MAX as i64) as i32
}

/// Thins a stream of frames to at most `fps`, tolerating jitter (a compositor may deliver at its
/// refresh rate, faster than the recording's frame rate).
#[derive(Debug)]
pub(crate) struct FramePacer {
    period: f64,
    next_due: f64,
}

impl FramePacer {
    pub fn new(fps: u32) -> Self {
        Self { period: 1.0 / fps.max(1) as f64, next_due: f64::NEG_INFINITY }
    }

    /// Whether to keep a frame captured at `t`.
    pub fn take(&mut self, t: f64) -> bool {
        if t < self.next_due - 0.25 * self.period {
            return false;
        }
        self.next_due = if t - self.next_due > self.period { t + self.period } else { self.next_due + self.period };
        true
    }
}

// ---- system audio ----

/// Interleaved samples from the bytes of an F32LE PipeWire buffer (a trailing partial sample is
/// ignored; NaN and infinities become silence so one bad buffer can't poison the WAV).
pub(crate) fn f32le_samples(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|b| {
            let s = f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
            if s.is_finite() { s } else { 0.0 }
        })
        .collect()
}

/// Interleaved frames of `from` channels as `to` channels (1 or 2), like the microphone path:
/// mono averages every channel; stereo keeps the first two (front left/right) or doubles mono.
pub(crate) fn remix(samples: &[f32], from: usize, to: usize) -> Vec<f32> {
    if from == 0 || to == 0 {
        return Vec::new();
    }
    if from == to {
        return samples[..samples.len() / from * from].to_vec();
    }
    let mut out = Vec::with_capacity(samples.len() / from * to);
    for frame in samples.chunks_exact(from) {
        if to == 1 {
            out.push(frame.iter().sum::<f32>() / from as f32);
        } else {
            let (l, r) = (frame[0], frame.get(1).copied().unwrap_or(frame[0]));
            out.extend_from_slice(&[l, r]);
        }
    }
    out
}

/// Capture-clock time of the first of `frames` frames at `rate` Hz that ended at `now` (what
/// the microphone path stamps too).
pub(crate) fn first_frame_time(now: f64, frames: usize, rate: u32) -> f64 {
    if rate == 0 { now } else { now - frames as f64 / rate as f64 }
}

/// Peak absolute sample (the level meter).
pub(crate) fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

/// Fused single-pass F32LE byte decode + NaN/Inf sanitize + channel remix into `out`, returning
/// the peak absolute amplitude of the appended samples.
pub(crate) fn remix_f32le_into(bytes: &[u8], from: usize, to: usize, out: &mut Vec<f32>) -> f32 {
    if from == 0 || to == 0 {
        return 0.0;
    }
    let frame_bytes = from * 4;
    let frames = bytes.len() / frame_bytes;
    if frames == 0 {
        return 0.0;
    }
    let read_f32 = |chunk: &[u8]| {
        let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        if s.is_finite() { s } else { 0.0 }
    };
    out.reserve(frames * to);
    let mut max_peak = 0.0f32;
    if from == to {
        for b in bytes[..frames * frame_bytes].chunks_exact(4) {
            let s = read_f32(b);
            max_peak = max_peak.max(s.abs());
            out.push(s);
        }
    } else if to == 1 {
        let inv = 1.0 / from as f32;
        for frame in bytes[..frames * frame_bytes].chunks_exact(frame_bytes) {
            let mut sum = 0.0f32;
            for b in frame.chunks_exact(4) {
                sum += read_f32(b);
            }
            let s = sum * inv;
            max_peak = max_peak.max(s.abs());
            out.push(s);
        }
    } else {
        for frame in bytes[..frames * frame_bytes].chunks_exact(frame_bytes) {
            let l = read_f32(&frame[0..4]);
            let r = if from >= 2 { read_f32(&frame[4..8]) } else { l };
            max_peak = max_peak.max(l.abs()).max(r.abs());
            out.push(l);
            out.push(r);
        }
    }
    max_peak
}

// ---- X11 state masks ----

/// Pressed buttons from an X11 key/button mask: Button1 (primary) → bit 0, Button3 (secondary) →
/// bit 1, Button2 (middle) → bit 2.
pub(crate) fn button_bits(mask: u16) -> u8 {
    let mut b = 0;
    if mask & (1 << 8) != 0 {
        b |= 1;
    }
    if mask & (1 << 10) != 0 {
        b |= 2;
    }
    if mask & (1 << 9) != 0 {
        b |= 4;
    }
    b
}

/// Caps Lock, Num Lock and the keyboard group from an X11 state mask (`QueryPointer`): Lock is
/// bit 1, `num_lock_mask` the modifier Num Lock is mapped to, the XKB group bits 13–14.
pub(crate) fn lock_state(mask: u16, num_lock_mask: u16) -> (bool, bool, u8) {
    (mask & 0x2 != 0, num_lock_mask != 0 && mask & num_lock_mask != 0, ((mask >> 13) & 0x3) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> KeyState {
        KeyState::default()
    }

    #[test]
    fn session_detection() {
        assert_eq!(detect_session(Some("wayland-0"), None, Some(":0"), true), SessionKind::Wayland);
        assert_eq!(detect_session(None, Some("wayland"), None, true), SessionKind::Wayland);
        assert_eq!(detect_session(Some("wayland-0"), Some("wayland"), Some(":0"), false), SessionKind::X11, "no Wayland backend: Xwayland");
        assert_eq!(detect_session(Some("wayland-0"), None, None, false), SessionKind::None);
        assert_eq!(detect_session(None, Some("x11"), Some(":1"), true), SessionKind::X11);
        assert_eq!(detect_session(Some(""), Some("tty"), Some("  "), true), SessionKind::None);
        assert!(display_is_local(":0") && display_is_local(":1.0") && display_is_local("unix:0"));
        assert!(display_is_local("/tmp/launch-abc/org.xquartz:0"));
        assert!(!display_is_local("localhost:10.0") && !display_is_local("192.168.1.5:0"));
    }

    #[test]
    fn letters_and_digits() {
        let a = [0x61, 0x41]; // a A
        assert_eq!(key_label(38, &a, &st()), KeyLabel::Text("a".into()));
        assert_eq!(key_label(38, &a, &KeyState { shift: true, ..st() }), KeyLabel::Text("A".into()));
        assert_eq!(key_label(38, &a, &KeyState { caps_lock: true, ..st() }), KeyLabel::Text("A".into()));
        assert_eq!(key_label(38, &a, &KeyState { caps_lock: true, shift: true, ..st() }), KeyLabel::Text("a".into()));
        // Shortcuts name the key in uppercase, whatever Shift does.
        assert_eq!(key_label(38, &a, &KeyState { ctrl: true, shift: true, ..st() }), KeyLabel::Text("A".into()));
        assert_eq!(key_label(28, &[0x74, 0x54], &KeyState { super_: true, ..st() }), KeyLabel::Text("T".into()));
        let one = [0x31, 0x21]; // 1 !
        assert_eq!(key_label(10, &one, &st()), KeyLabel::Text("1".into()));
        assert_eq!(key_label(10, &one, &KeyState { shift: true, ..st() }), KeyLabel::Text("!".into()));
        assert_eq!(key_label(10, &one, &KeyState { caps_lock: true, ..st() }), KeyLabel::Text("1".into()), "Caps Lock only affects letters");
        assert_eq!(key_label(10, &one, &KeyState { ctrl: true, shift: true, ..st() }), KeyLabel::Text("1".into()));
        // A lone keysym: the second level is its uppercase.
        assert_eq!(key_label(52, &[0x7a], &KeyState { shift: true, ..st() }), KeyLabel::Text("Z".into()));
        // Latin-1 and Unicode keysyms.
        assert_eq!(key_label(47, &[0xf6, 0xd6], &KeyState { shift: true, ..st() }), KeyLabel::Text("Ö".into()));
        assert_eq!(key_label(47, &[0x0100_0451, 0x0100_0401], &st()), KeyLabel::Text("ё".into()));
    }

    #[test]
    fn groups_and_altgr() {
        // us,ru: Ctrl+C on the Russian group is still "C"; plain typing gives the Cyrillic letter.
        let c = [0x63, 0x43, 0x0100_0441, 0x0100_0421];
        assert_eq!(key_label(54, &c, &KeyState { group: 1, ..st() }), KeyLabel::Text("с".into()));
        assert_eq!(key_label(54, &c, &KeyState { group: 1, ctrl: true, ..st() }), KeyLabel::Text("C".into()));
        // A key without a second group uses the first.
        assert_eq!(key_label(10, &[0x31, 0x21], &KeyState { group: 1, ..st() }), KeyLabel::Text("1".into()));
        // ru,us with a legacy Cyrillic keysym first: shortcuts fall back to the US key name.
        assert_eq!(key_label(54, &[0x6d3, 0x6f3, 0x63, 0x43], &KeyState { ctrl: true, ..st() }), KeyLabel::Text("C".into()));
        assert_eq!(key_label(54, &[0x6d3, 0x6f3], &st()), KeyLabel::Unknown, "legacy keysyms aren't mapped");
        // de: AltGr+Q types @ (third level at syms[4]).
        let q = [0x71, 0x51, 0x71, 0x51, 0x40, 0x07d9];
        assert_eq!(key_label(24, &q, &KeyState { level3: true, ..st() }), KeyLabel::Text("@".into()));
        assert_eq!(key_label(24, &q, &st()), KeyLabel::Text("q".into()));
    }

    #[test]
    fn special_keys_match_the_macos_names() {
        let cases: [(&[u32], &str); 17] = [
            (&[keysym::RETURN], "Enter"),
            (&[keysym::KP_ENTER], "Enter"),
            (&[keysym::TAB, keysym::ISO_LEFT_TAB], "Tab"),
            (&[keysym::SPACE], "Space"),
            (&[keysym::BACKSPACE], "Backspace"),
            (&[keysym::ESCAPE], "Escape"),
            (&[keysym::DELETE], "Delete"),
            (&[keysym::HOME], "Home"),
            (&[keysym::END], "End"),
            (&[keysym::PAGE_UP], "PageUp"),
            (&[keysym::PAGE_DOWN], "PageDown"),
            (&[keysym::LEFT], "Left"),
            (&[keysym::RIGHT], "Right"),
            (&[keysym::UP], "Up"),
            (&[keysym::DOWN], "Down"),
            (&[keysym::F1], "F1"),
            (&[keysym::F1 + 11], "F12"),
        ];
        for (syms, name) in cases {
            assert_eq!(key_label(9, syms, &st()), KeyLabel::Special(name), "{syms:x?}");
            assert_eq!(key_label(9, syms, &KeyState { shift: true, ctrl: true, ..st() }), KeyLabel::Special(name), "with modifiers {syms:x?}");
        }
    }

    #[test]
    fn keypad_follows_num_lock() {
        let kp7 = [keysym::KP_HOME, 0xffb7];
        assert_eq!(key_label(79, &kp7, &st()), KeyLabel::Special("Home"));
        assert_eq!(key_label(79, &kp7, &KeyState { num_lock: true, ..st() }), KeyLabel::Text("7".into()));
        assert_eq!(key_label(79, &kp7, &KeyState { num_lock: true, shift: true, ..st() }), KeyLabel::Special("Home"));
        assert_eq!(key_label(86, &[keysym::KP_ADD], &st()), KeyLabel::Text("+".into()));
    }

    #[test]
    fn modifiers_and_media_keys_are_skipped() {
        for sym in
            [keysym::SHIFT_L, keysym::CONTROL_R, keysym::ALT_L, keysym::SUPER_L, keysym::CAPS_LOCK, keysym::ISO_LEVEL3_SHIFT, keysym::NUM_LOCK, keysym::META_L]
        {
            assert_eq!(key_label(50, &[sym], &st()), KeyLabel::Skip, "{sym:x}");
        }
        assert_eq!(key_label(122, &[0x1008ff11], &st()), KeyLabel::Skip, "XF86AudioLowerVolume");
        assert_eq!(key_label(200, &[], &st()), KeyLabel::Skip, "no symbol");
        assert_eq!(key_label(34, &[0xfe51, 0xfe50], &st()), KeyLabel::Unknown, "dead key");
        assert_eq!(modifier_role(keysym::ALT_R), Some(ModRole::Alt));
        assert_eq!(modifier_role(keysym::SUPER_R), Some(ModRole::Super));
        assert_eq!(modifier_role(keysym::ISO_LEVEL3_SHIFT), Some(ModRole::Level3));
        assert_eq!(modifier_role(0x61), None);
        let m = KeyState { super_: true, ctrl: true, ..st() }.mods();
        assert!(m.cmd && m.ctrl && !m.alt && !m.shift);
    }

    #[test]
    fn keymap_diff() {
        let mut before = [0u8; 32];
        let mut now = [0u8; 32];
        before[4] = 0b0100_0000; // key 38 held already
        now[4] = 0b0100_0000;
        now[1] = 0b0000_0100; // key 10 went down
        now[31] = 0b1000_0000; // key 255
        assert_eq!(newly_pressed(&before, &now), vec![10, 255]);
        assert!(key_down(&now, 38) && !key_down(&now, 39));
    }

    #[test]
    fn us_key_names() {
        assert_eq!(us_key(38), Some("A"));
        assert_eq!(us_key(24), Some("Q"));
        assert_eq!(us_key(10), Some("1"));
        assert_eq!(us_key(19), Some("0"));
        assert_eq!(us_key(61), Some("/"));
        assert_eq!(us_key(51), Some("\\"));
        assert_eq!(us_key(9), None);
    }

    #[test]
    fn cursor_names() {
        assert_eq!(cursor_kind("left_ptr"), CursorKind::Arrow);
        assert_eq!(cursor_kind("default"), CursorKind::Arrow);
        assert_eq!(cursor_kind("hand2"), CursorKind::Pointer);
        assert_eq!(cursor_kind("pointer"), CursorKind::Pointer);
        assert_eq!(cursor_kind("xterm"), CursorKind::IBeam);
        assert_eq!(cursor_kind("text"), CursorKind::IBeam);
        assert_eq!(cursor_kind("crosshair"), CursorKind::Crosshair);
        assert_eq!(cursor_kind("fleur"), CursorKind::Move);
        assert_eq!(cursor_kind("sb_h_double_arrow"), CursorKind::ResizeEw);
        assert_eq!(cursor_kind("col-resize"), CursorKind::ResizeEw);
        assert_eq!(cursor_kind("ns-resize"), CursorKind::ResizeNs);
        assert_eq!(cursor_kind("top_left_corner"), CursorKind::ResizeNwse);
        assert_eq!(cursor_kind("bd_double_arrow"), CursorKind::ResizeNwse);
        assert_eq!(cursor_kind("fd_double_arrow"), CursorKind::ResizeNesw);
        assert_eq!(cursor_kind("nesw-resize"), CursorKind::ResizeNesw);
        assert_eq!(cursor_kind("not-allowed"), CursorKind::NotAllowed);
        assert_eq!(cursor_kind("crossed_circle"), CursorKind::NotAllowed);
        assert_eq!(cursor_kind("watch"), CursorKind::Wait);
        assert_eq!(cursor_kind("wait"), CursorKind::Wait);
        assert_eq!(cursor_kind("grab"), CursorKind::Grab);
        assert_eq!(cursor_kind("grabbing"), CursorKind::Grabbing);
        assert_eq!(cursor_kind(""), CursorKind::Custom);
        assert_eq!(cursor_kind("zoom-in"), CursorKind::Custom);
    }

    #[test]
    fn premultiplied_argb_to_straight_rgba() {
        let px = [
            0xff10_2030, // opaque
            0x0000_0000, // transparent
            0x8040_2000, // half alpha: 0x40 premultiplied → 0x80 straight
            0x0101_0101, // tiny alpha keeps a full channel
            0x80ff_ffff, // invalid (channel > alpha) clamps
        ];
        let rgba = argb_premul_to_rgba(&px);
        assert_eq!(&rgba[0..4], &[0x10, 0x20, 0x30, 0xff]);
        assert_eq!(&rgba[4..8], &[0, 0, 0, 0]);
        assert_eq!(&rgba[8..12], &[0x80, 0x40, 0x00, 0x80]);
        assert_eq!(&rgba[12..16], &[0xff, 0xff, 0xff, 0x01]);
        assert_eq!(&rgba[16..20], &[0xff, 0xff, 0xff, 0x80]);
        // Content-identical cursors share a key; the hot spot matters.
        assert_eq!(cursor_key(2, 1, 0, 0, &px[..2]), cursor_key(2, 1, 0, 0, &px[..2]));
        assert_ne!(cursor_key(2, 1, 0, 0, &px[..2]), cursor_key(2, 1, 1, 0, &px[..2]));
    }

    #[test]
    fn even_sizes_and_caps() {
        assert_eq!(fit_even(1920, 1080, 0), (1920, 1080));
        assert_eq!(fit_even(801, 601, 0), (800, 600), "odd sources crop a pixel");
        assert_eq!(fit_even(3840, 2160, 1920), (1920, 1080));
        assert_eq!(fit_even(2560, 1440, 1920), (1920, 1080));
        assert_eq!(fit_even(1366, 768, 1280), (1280, 720));
        assert_eq!(fit_even(1080, 1920, 1280), (720, 1280), "portrait");
        assert_eq!(fit_even(1, 1, 0), (2, 2));
        assert_eq!(fit_even(5000, 3, 1001), (1000, 2));
    }

    #[test]
    fn area_rects() {
        let d = Rect::new(1920, 0, 2560, 1440);
        assert_eq!(area_rect(d, [100.4, 50.6, 640.0, 360.0]), Some(Rect::new(2020, 51, 640, 360)));
        assert_eq!(area_rect(d, [-50.0, -50.0, 100.0, 100.0]), Some(Rect::new(1920, 0, 50, 50)), "clipped to the display");
        assert_eq!(area_rect(d, [3000.0, 0.0, 10.0, 10.0]), None);
        assert_eq!(area_rect(d, [0.0, 0.0, f64::NAN, 1.0]), None);
        assert_eq!(area_fractions([480.0, 270.0, 960.0, 540.0], (1920.0, 1080.0)), Some([0.25, 0.25, 0.5, 0.5]));
        assert_eq!(area_fractions([1800.0, 0.0, 400.0, 1080.0], (1920.0, 1080.0)), Some([0.9375, 0.0, 0.0625, 1.0]));
        assert_eq!(area_fractions([0.0, 0.0, 10.0, 10.0], (0.0, 0.0)), None);
    }

    #[test]
    fn placement() {
        // Whole and 1:1: passed through.
        let full = Rect::new(100, 50, 800, 600);
        let p = place(full, full, 800, 600);
        assert!(p.direct && p.crop && p.dst == Rect::new(0, 0, 800, 600));
        // Odd source: still 1:1, the last column/row is dropped.
        let odd = Rect::new(0, 0, 801, 601);
        let p = place(odd, odd, 800, 600);
        assert!(p.direct && p.scale_x == 1.0);
        // Half off the left edge of the screen: the visible part lands on the right half.
        let win = Rect::new(-400, 0, 800, 600);
        let vis = win.intersect(&Rect::new(0, 0, 1920, 1080)).unwrap();
        let p = place(win, vis, 800, 600);
        assert!(!p.direct && p.crop);
        assert_eq!(p.dst, Rect::new(400, 0, 400, 600));
        // Downscaled by half.
        let big = Rect::new(0, 0, 3840, 2160);
        let p = place(big, big, 1920, 1080);
        assert!(!p.direct && !p.crop && p.scale_x == 0.5 && p.dst == Rect::new(0, 0, 1920, 1080));
        // A window that grew after the start is squeezed into the same picture.
        let p = place(Rect::new(0, 0, 1000, 600), Rect::new(0, 0, 1000, 600), 800, 600);
        assert!((p.scale_x - 0.8).abs() < 1e-12 && p.scale_y == 1.0 && !p.crop);
    }

    #[test]
    fn window_rects() {
        let client = Rect::new(100, 130, 800, 600);
        assert_eq!(window_rect(client, Some([1, 1, 30, 1]), None), Rect::new(99, 100, 802, 631));
        assert_eq!(window_rect(Rect::new(0, 0, 900, 700), None, Some([50, 50, 40, 60])), Rect::new(50, 40, 800, 600));
        assert_eq!(window_rect(Rect::new(0, 0, 10, 10), None, Some([20, 20, 20, 20])), Rect::new(0, 0, 10, 10), "bogus shadows are ignored");
    }

    #[test]
    fn names_and_resources() {
        assert_eq!(display_name("eDP-1", 0), "Built-in Display");
        assert_eq!(display_name("HDMI-1", 1), "Display 2 (HDMI-1)");
        assert_eq!(display_name("", 0), "Display 1");
        assert_eq!(wm_class(b"firefox\0Firefox\0"), ("firefox".into(), "Firefox".into()));
        assert_eq!(wm_class(b"xterm"), ("xterm".into(), String::new()));
        assert_eq!(app_name("org.gnome.Nautilus", "org.gnome.Nautilus"), "Nautilus");
        assert_eq!(app_name("code", ""), "code");
        assert_eq!(app_name("x", "Google-chrome"), "Google-chrome");
        assert_eq!(app_name("x", "Foo.bar"), "Foo.bar", "one dot isn't an app id");
        assert_eq!(xft_dpi("Xft.antialias:\t1\nXft.dpi:\t192\nXft.hinting:\t1\n"), Some(192.0));
        assert_eq!(xft_dpi("Xcursor.size: 24\n"), None);
        assert_eq!(scale_from_dpi(Some(192.0)), 2.0);
        assert_eq!(scale_from_dpi(Some(144.0)), 1.5);
        assert_eq!(scale_from_dpi(Some(72.0)), 1.0);
        assert_eq!(scale_from_dpi(None), 1.0);
    }

    fn solid(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
        px.iter().copied().cycle().take((w * h * 4) as usize).collect()
    }

    #[test]
    fn scaler_box_area_copy() {
        let mut s = Scaler::default();
        // 4×2 → 2×1 (2×2 boxes).
        #[rustfmt::skip]
        let src = [
            0, 0, 0, 255,   40, 40, 40, 255,   100, 0, 0, 255,   200, 0, 0, 255,
            80, 80, 80, 255, 120, 120, 120, 255, 100, 0, 0, 255,   200, 0, 0, 255,
        ];
        let mut out = vec![0u8; 8];
        let ok = s.run(&Image { data: &src, width: 4, height: 2, stride: 16 }, &mut ImageMut { data: &mut out, width: 2, height: 1, stride: 8 }, false);
        assert!(ok);
        assert_eq!(out, [60, 60, 60, 255, 150, 0, 0, 255]);
        // Flat colors survive area averaging at an odd ratio exactly.
        let src = solid(7, 5, [10, 20, 30, 255]);
        let mut out = vec![0u8; 3 * 2 * 4];
        assert!(s.run(&Image { data: &src, width: 7, height: 5, stride: 28 }, &mut ImageMut { data: &mut out, width: 3, height: 2, stride: 12 }, false));
        assert!(out.chunks_exact(4).all(|p| p == [10, 20, 30, 255]), "{out:?}");
        // 3 → 2 columns: the middle source pixel is split between both outputs.
        let src = [0, 0, 0, 0, 90, 90, 90, 90, 180, 180, 180, 180];
        let mut out = vec![0u8; 8];
        assert!(s.run(&Image { data: &src, width: 3, height: 1, stride: 12 }, &mut ImageMut { data: &mut out, width: 2, height: 1, stride: 8 }, false));
        assert_eq!(out, [30, 30, 30, 30, 150, 150, 150, 150]);
        // Copy with an R/B swap and padded strides.
        let src = [1, 2, 3, 4, 9, 9, 5, 6, 7, 8, 9, 9];
        let mut out = vec![0u8; 8];
        assert!(s.run(&Image { data: &src, width: 1, height: 2, stride: 6 }, &mut ImageMut { data: &mut out, width: 1, height: 2, stride: 4 }, true));
        assert_eq!(out, [3, 2, 1, 4, 7, 6, 5, 8]);
        // Upscaling interpolates between neighbours.
        let src = [0, 0, 0, 0, 100, 100, 100, 100];
        let mut out = vec![0u8; 16];
        assert!(s.run(&Image { data: &src, width: 2, height: 1, stride: 8 }, &mut ImageMut { data: &mut out, width: 4, height: 1, stride: 16 }, false));
        assert_eq!(out.chunks_exact(4).map(|p| p[0]).collect::<Vec<_>>(), vec![0, 25, 75, 100]);
        // Short buffers are refused instead of panicking.
        let mut out = vec![0u8; 4];
        assert!(!s.run(&Image { data: &[0u8; 7], width: 2, height: 1, stride: 8 }, &mut ImageMut { data: &mut out, width: 1, height: 1, stride: 4 }, false));
    }

    #[test]
    fn compose_places_the_visible_part() {
        let mut s = Scaler::default();
        let mut canvas = Vec::new();
        // A 2×1 visible strip of a 4×1 window whose left half is off-screen.
        let src = solid(2, 1, [50, 60, 70, 255]);
        let p = place(Rect::new(-2, 0, 4, 1), Rect::new(0, 0, 2, 1), 4, 1);
        assert!(compose(&mut s, &Image { data: &src, width: 2, height: 1, stride: 8 }, &p, &mut canvas, 4, 1, false));
        assert_eq!(canvas, [0, 0, 0, 0, 0, 0, 0, 0, 50, 60, 70, 255, 50, 60, 70, 255]);
        // 1:1 with an odd column: the extra pixel is dropped, not resampled.
        let src = [1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3];
        let full = Rect::new(0, 0, 3, 1);
        let p = place(full, full, 2, 1);
        assert!(compose(&mut s, &Image { data: &src, width: 3, height: 1, stride: 12 }, &p, &mut canvas, 2, 1, true));
        assert_eq!(canvas, [1, 1, 1, 1, 2, 2, 2, 2]);
    }

    #[test]
    fn pipewire_buffer_mapping() {
        // A monitor stream, no crop, recorded whole: 1:1.
        let v = buffer_view((2560, 1440), None, FULL_AREA, (2560, 1440)).unwrap();
        assert!(v.placement.direct && v.src == Rect::new(0, 0, 2560, 1440));
        assert_eq!(cursor_in_output((1280, 720), &v), (1280.0, 720.0));
        // Downscaled to 1280×720: the pointer scales with the picture.
        let v = buffer_view((2560, 1440), None, FULL_AREA, (1280, 720)).unwrap();
        assert_eq!(cursor_in_output((1280, 720), &v), (640.0, 360.0));
        // Area: the middle quarter of the monitor, cursor relative to the area.
        let v = buffer_view((2560, 1440), None, [0.25, 0.25, 0.5, 0.5], (1280, 720)).unwrap();
        assert_eq!(v.src, Rect::new(640, 360, 1280, 720));
        assert!(v.placement.direct);
        assert_eq!(cursor_in_output((640, 360), &v), (0.0, 0.0));
        assert_eq!(cursor_in_output((1920, 1080), &v), (1280.0, 720.0));
        assert_eq!(cursor_in_output((0, 0), &v), (-640.0, -360.0), "outside the area stays outside");
        // A window stream whose buffer has shadow margins, cropped by the producer; the cursor is
        // relative to the cropped picture.
        let v = buffer_view((900, 700), Some(Rect::new(50, 40, 800, 600)), FULL_AREA, (800, 600)).unwrap();
        assert_eq!(v.src, Rect::new(50, 40, 800, 600));
        assert_eq!(cursor_in_output((10, 20), &v), (10.0, 20.0));
        // A crop region outside the buffer is clipped; an empty one ignored.
        assert_eq!(buffer_view((100, 100), Some(Rect::new(50, 50, 100, 100)), FULL_AREA, (50, 50)).unwrap().src, Rect::new(50, 50, 50, 50));
        assert_eq!(buffer_view((100, 100), Some(Rect::new(500, 500, 10, 10)), FULL_AREA, (100, 100)).unwrap().src, Rect::new(0, 0, 100, 100));
        assert!(buffer_view((0, 0), None, FULL_AREA, (2, 2)).is_none());
        // The output size for an area matches the rectangle buffer_view cuts, so it passes 1:1.
        for (content, area) in [((2560, 1440), [0.25, 0.25, 0.5, 0.5]), ((1366, 768), [0.1, 0.33, 0.333, 0.271]), ((1920, 1080), FULL_AREA)] {
            let out = area_output(content, area, 0);
            let v = buffer_view(content, None, area, out).unwrap();
            assert!(v.placement.crop && v.src.w - out.0 <= 1 && v.src.h - out.1 <= 1, "{content:?} {area:?} {out:?} {:?}", v.src);
        }
        assert_eq!(area_output((3840, 2160), FULL_AREA, 1920), (1920, 1080));
    }

    #[test]
    fn pipewire_timestamps_and_meta_sizes() {
        let now = 5000.0;
        assert!((buffer_time(Some(4_999_990_000_000), now) - 4999.99).abs() < 1e-9);
        assert_eq!(buffer_time(Some(12_000_000), now), now, "not on the monotonic clock");
        assert_eq!(buffer_time(Some(0), now), now);
        assert_eq!(buffer_time(None, now), now);
        assert_eq!(cursor_meta_size(28, 20, 64, 64), 28 + 20 + 64 * 64 * 4);
        assert_eq!(cursor_meta_size(28, 20, 100_000, 100_000), i32::MAX);
    }

    #[test]
    fn frame_pacing() {
        // 144 Hz in, 60 fps out: about 60 kept per second.
        let mut p = FramePacer::new(60);
        let kept = (0..144).filter(|i| p.take(*i as f64 / 144.0)).count();
        assert!((59..=61).contains(&kept), "{kept}");
        // 60 in, 30 out: every other frame.
        let mut p = FramePacer::new(30);
        let kept: Vec<bool> = (0..6).map(|i| p.take(i as f64 / 60.0)).collect();
        assert_eq!(kept, [true, false, true, false, true, false]);
        // At the target rate, jitter doesn't drop frames.
        let mut p = FramePacer::new(60);
        assert!([0.0, 0.0150, 0.0340, 0.0500, 0.0660].iter().all(|&t| p.take(t)));
        // After a stall it doesn't burst to catch up.
        let mut p = FramePacer::new(10);
        assert!(p.take(0.0) && p.take(5.0) && !p.take(5.01));
    }

    #[test]
    fn system_audio_samples_and_channels() {
        // F32LE bytes → samples; a trailing partial sample is dropped, NaN/inf become silence.
        let mut bytes = Vec::new();
        for s in [0.5f32, -0.25, f32::NAN, f32::INFINITY, 1.0] {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
        assert_eq!(f32le_samples(&bytes), vec![0.5, -0.25, 0.0, 0.0, 1.0]);
        assert!(f32le_samples(&[1, 2, 3]).is_empty());
        // Stereo stays stereo (a partial frame is dropped).
        assert_eq!(remix(&[0.1, 0.2, 0.3, 0.4, 0.5], 2, 2), vec![0.1, 0.2, 0.3, 0.4]);
        // 5.1 → stereo keeps front left/right.
        assert_eq!(remix(&[0.1, 0.2, 0.9, 0.9, 0.9, 0.9, 0.3, 0.4, 0.0, 0.0, 0.0, 0.0], 6, 2), vec![0.1, 0.2, 0.3, 0.4]);
        // Mono doubles to both sides; stereo averages down to mono.
        assert_eq!(remix(&[0.5, -0.5], 1, 2), vec![0.5, 0.5, -0.5, -0.5]);
        assert_eq!(remix(&[0.2, 0.4, -1.0, 1.0], 2, 1), vec![0.3, 0.0]);
        assert!(remix(&[0.1, 0.2], 0, 2).is_empty() && remix(&[0.1], 1, 0).is_empty());
        assert_eq!(peak(&[0.1, -0.8, 0.5]), 0.8);
        assert_eq!(peak(&[]), 0.0);
        // Fused F32LE decode + remix + peak matches the two-step path.
        let mut fused = Vec::new();
        let p = remix_f32le_into(&bytes, 2, 2, &mut fused);
        assert_eq!(fused, vec![0.5, -0.25, 0.0, 0.0]);
        assert!((p - 0.5).abs() < 1e-6);
    }

    #[test]
    fn system_audio_timestamps() {
        // 1024 frames at 48 kHz that just arrived started 21.33 ms ago.
        assert!((first_frame_time(100.0, 1024, 48_000) - (100.0 - 1024.0 / 48_000.0)).abs() < 1e-12);
        assert_eq!(first_frame_time(100.0, 0, 48_000), 100.0);
        assert_eq!(first_frame_time(100.0, 480, 0), 100.0);
        // Two queued buffers stamped as one batch: the second follows the first without overlap.
        let (now, rate) = (50.0, 48_000);
        let batch = first_frame_time(now, 2 * 960, rate);
        assert!((batch + 960.0 / rate as f64 - first_frame_time(now, 960, rate)).abs() < 1e-12);
    }

    #[test]
    fn x11_masks() {
        assert_eq!(button_bits(0), 0);
        assert_eq!(button_bits(1 << 8), 1, "Button1 = primary");
        assert_eq!(button_bits(1 << 10), 2, "Button3 = secondary");
        assert_eq!(button_bits(1 << 9), 4, "Button2 = middle");
        assert_eq!(button_bits((1 << 8) | (1 << 9) | (1 << 10) | 0x1 | (1 << 11)), 7, "modifiers and wheel buttons ignored");
        assert_eq!(lock_state(0x2 | 0x10 | (1 << 13), 0x10), (true, true, 1));
        assert_eq!(lock_state(0x10, 0), (false, false, 0), "no Num Lock modifier");
        assert_eq!(lock_state(3 << 13, 0x10), (false, false, 3));
    }
}
