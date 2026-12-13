//! The pointer, its buttons and the cursor's shape, polled by the input sampler.

use std::cell::Cell;
use std::mem::size_of;
use std::sync::OnceLock;

use ::windows::Win32::Foundation::POINT;
use ::windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP, HDC, HGDIOBJ,
    RGBQUAD,
};
use ::windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use ::windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
use ::windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetCursorPos, GetIconInfo, GetSystemMetrics, HCURSOR, HICON, ICONINFO, IDC_APPSTARTING, IDC_ARROW, IDC_CROSS,
    IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT, LoadCursorW, SM_SWAPBUTTON,
};
use model::CursorKind;

use crate::input::{Probe, ShapeSample};
use crate::win_logic::{button_bits, color_cursor_rgba, cursor_key, encode_png, mono_cursor_rgba, mono_stride};

pub fn input_probe() -> Option<Box<dyn Probe>> {
    super::ensure_dpi_awareness();
    Some(Box::new(WinProbe::default()))
}

#[derive(Default)]
struct WinProbe {
    last_handle: usize,
    last: Option<ShapeSample>,
    dc: Option<MemoryDc>,
}

impl Probe for WinProbe {
    fn pointer(&mut self) -> Option<(f64, f64)> {
        per_monitor_thread();
        let mut p = POINT::default();
        // SAFETY: writes one POINT. Fails on the secure desktop (UAC, lock screen).
        unsafe { GetCursorPos(&mut p) }.ok()?;
        Some((p.x as f64, p.y as f64))
    }

    fn buttons(&mut self) -> u8 {
        // GetAsyncKeyState reports the physical buttons; the swap setting says which is primary.
        // SAFETY (both calls): plain values in and out.
        let down = |vk: VIRTUAL_KEY| (unsafe { GetAsyncKeyState(vk.0 as i32) } as u16 & 0x8000) != 0;
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        button_bits(down(VK_LBUTTON), down(VK_RBUTTON), down(VK_MBUTTON), swapped)
    }

    fn shape(&mut self) -> Option<ShapeSample> {
        let mut info = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        // SAFETY: `info.cbSize` is set, as GetCursorInfo requires.
        unsafe { GetCursorInfo(&mut info) }.ok()?;
        // Hidden, or suppressed during touch and pen input: keep the last shape.
        if info.flags.0 & CURSOR_SHOWING.0 == 0 || info.hCursor.is_invalid() {
            return None;
        }
        let handle = info.hCursor.0 as usize;
        let system = system_kind(handle);
        if system.is_some() && handle == self.last_handle {
            return self.unchanged();
        }
        // System cursors are known by handle; anything else by its pixels, since an app may
        // reuse a handle value for a new image.
        let image = cursor_image(info.hCursor, &mut self.dc);
        let key = match (&image, system) {
            (Some(i), None) => cursor_key(&i.rgba, i.width, i.height, i.hotspot),
            _ => handle as u64,
        };
        self.last_handle = handle;
        if self.last.as_ref().is_some_and(|s| s.key == key) {
            return self.unchanged();
        }
        let sample = ShapeSample {
            key,
            kind: system.unwrap_or(CursorKind::Custom),
            // The image goes along for system cursors too: the renderer draws kinds it has no art
            // for (resize arrows, the busy cursor) from it, in the user's own cursor scheme.
            png: image.as_ref().and_then(|i| encode_png(i.width, i.height, &i.rgba)),
            hotspot: image.as_ref().map_or([0.0; 2], |i| [i.hotspot.0 as f32, i.hotspot.1 as f32]),
            size: image.as_ref().map_or([0; 2], |i| [i.width, i.height]),
            // Desktop coordinates are physical pixels, and so is the cursor bitmap.
            scale: 1.0,
        };
        // Cache metadata only so unchanged polls never clone PNG bytes.
        self.last = Some(ShapeSample { png: None, ..sample });
        Some(sample)
    }
}

impl WinProbe {
    /// The current shape again, without its image (the sampler already has it).
    fn unchanged(&self) -> Option<ShapeSample> {
        self.last.clone()
    }
}

/// The input sampler runs on a thread that never creates windows, so it can stay per-monitor
/// DPI aware for good: positions are then physical pixels even if the process-wide mode
/// couldn't be set.
fn per_monitor_thread() {
    thread_local! {
        static DONE: Cell<bool> = const { Cell::new(false) };
    }
    if !DONE.get() {
        // SAFETY: takes a constant context; only this thread is affected.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        DONE.set(true);
    }
}

/// The kind of a shared system cursor, by handle (LoadCursorW hands out the same shared handles
/// GetCursorInfo reports).
fn system_kind(handle: usize) -> Option<CursorKind> {
    static SYSTEM: OnceLock<Vec<(usize, CursorKind)>> = OnceLock::new();
    let list = SYSTEM.get_or_init(|| {
        [
            (IDC_ARROW, CursorKind::Arrow),
            (IDC_HAND, CursorKind::Pointer),
            (IDC_IBEAM, CursorKind::IBeam),
            (IDC_CROSS, CursorKind::Crosshair),
            (IDC_SIZEWE, CursorKind::ResizeEw),
            (IDC_SIZENS, CursorKind::ResizeNs),
            (IDC_SIZENWSE, CursorKind::ResizeNwse),
            (IDC_SIZENESW, CursorKind::ResizeNesw),
            (IDC_SIZEALL, CursorKind::Move),
            (IDC_NO, CursorKind::NotAllowed),
            (IDC_WAIT, CursorKind::Wait),
            (IDC_APPSTARTING, CursorKind::Wait),
        ]
        .into_iter()
        // SAFETY: loads a shared system cursor by id; there is nothing to free.
        .filter_map(|(id, kind)| unsafe { LoadCursorW(None, id) }.ok().map(|c| (c.0 as usize, kind)))
        .collect()
    });
    list.iter().find(|(h, _)| *h == handle).map(|(_, kind)| *kind)
}

/// A cursor's picture as straight-alpha RGBA, with its hot spot.
struct CursorImage {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    hotspot: (u32, u32),
}

/// The bitmaps GetIconInfo made for us; deleted on drop.
struct IconBitmaps([HBITMAP; 2]);

impl Drop for IconBitmaps {
    fn drop(&mut self) {
        for b in self.0.into_iter().filter(|b| !b.is_invalid()) {
            // SAFETY: GetIconInfo created this bitmap for the caller, who must delete it.
            let _ = unsafe { DeleteObject(HGDIOBJ::from(b)) };
        }
    }
}

/// A memory device context; deleted on drop.
struct MemoryDc(HDC);

// SAFETY: A GDI memory DC is not thread-affined and `WinProbe` is owned exclusively by one thread.
unsafe impl Send for MemoryDc {}

impl Drop for MemoryDc {
    fn drop(&mut self) {
        // SAFETY: created by CreateCompatibleDC and not used afterwards.
        let _ = unsafe { DeleteDC(self.0) };
    }
}

/// Cursors are at most 256 px a side (a monochrome one stacks two masks); anything bigger is
/// treated as garbage rather than allocated.
const MAX_BITMAP_SIDE: usize = 1024;

fn cursor_image(cursor: HCURSOR, cached_dc: &mut Option<MemoryDc>) -> Option<CursorImage> {
    let mut info = ICONINFO::default();
    // SAFETY: fills `info`, creating two bitmaps that `IconBitmaps` deletes.
    unsafe { GetIconInfo(HICON::from(cursor), &mut info) }.ok()?;
    let _bitmaps = IconBitmaps([info.hbmColor, info.hbmMask]);
    if cached_dc.is_none() {
        // SAFETY: a memory DC compatible with the screen; `MemoryDc` deletes it on drop.
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.is_invalid() {
            return None;
        }
        *cached_dc = Some(MemoryDc(hdc));
    }
    let dc = cached_dc.as_ref()?;
    let (mask_w, mask_h) = bitmap_size(info.hbmMask)?;
    let (width, height, rgba) = if info.hbmColor.is_invalid() {
        // Monochrome: one bitmap with the AND mask on top of the XOR mask.
        let height = mask_h / 2;
        let bits = dib_bits(dc, info.hbmMask, mask_w, height * 2, 1)?;
        (mask_w, height, mono_cursor_rgba(&bits, mono_stride(mask_w), mask_w, height)?)
    } else {
        let (w, h) = bitmap_size(info.hbmColor)?;
        let color = dib_bits(dc, info.hbmColor, w, h, 32)?;
        let mask = if (mask_w, mask_h) == (w, h) { dib_bits(dc, info.hbmMask, w, h, 1) } else { None };
        (w, h, color_cursor_rgba(&color, w, h, mask.as_deref().map(|m| (m, mono_stride(w))))?)
    };
    Some(CursorImage { rgba, width: width as u32, height: height as u32, hotspot: (info.xHotspot, info.yHotspot) })
}

fn bitmap_size(bitmap: HBITMAP) -> Option<(usize, usize)> {
    if bitmap.is_invalid() {
        return None;
    }
    let mut bm = BITMAP::default();
    // SAFETY: writes at most size_of::<BITMAP>() bytes into `bm`.
    let n = unsafe { GetObjectW(HGDIOBJ::from(bitmap), size_of::<BITMAP>() as i32, Some((&mut bm as *mut BITMAP).cast())) };
    let (w, h) = (bm.bmWidth.max(0) as usize, bm.bmHeight.unsigned_abs() as usize);
    (n != 0 && (1..=MAX_BITMAP_SIDE).contains(&w) && (1..=MAX_BITMAP_SIDE).contains(&h)).then_some((w, h))
}

/// A BITMAPINFO with room for the two-colour table of a 1-bit DIB.
#[repr(C)]
struct DibInfo {
    header: BITMAPINFOHEADER,
    colors: [RGBQUAD; 2],
}

/// A bitmap's pixels as a top-down DIB: `bits` 32 gives BGRA, 1 gives mask rows padded to 32 bits.
fn dib_bits(dc: &MemoryDc, bitmap: HBITMAP, width: usize, height: usize, bits: u16) -> Option<Vec<u8>> {
    let stride = if bits == 1 { mono_stride(width) } else { width * 4 };
    let mut buf = vec![0u8; stride * height];
    let mut info = DibInfo {
        header: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: bits,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        colors: [RGBQUAD::default(); 2],
    };
    // SAFETY: `buf` holds `height` rows of this format's stride, `info` has room for the colour
    // table a 1-bit DIB needs, and GetIconInfo's bitmaps aren't selected into any DC.
    let lines =
        unsafe { GetDIBits(dc.0, bitmap, 0, height as u32, Some(buf.as_mut_ptr().cast()), (&mut info as *mut DibInfo).cast::<BITMAPINFO>(), DIB_RGB_COLORS) };
    (lines == height as i32).then_some(buf)
}
