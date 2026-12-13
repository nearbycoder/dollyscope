//! The platform-independent half of the Windows backend: frame size, crop and pointer-mapping
//! math, frame pacing and timestamps, the CPU scale/letterbox path for frames, cursor bitmap
//! conversion with a minimal PNG writer, key naming, and the privacy-consent rules. No Win32 calls
//! here, so the unit tests run on any OS (`cargo test -p dollyscope-capture win_logic`).

#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::{Geometry, Permission};

// ---- sizes, crops and the desktop → video mapping ----

/// Rounds to the nearest even number, at least 2 (video encoders want even dimensions).
pub fn even(v: f64) -> u32 {
    ((v / 2.0).round().max(0.0) as u32 * 2).max(2)
}

/// Output size for a `w`×`h` picture with its longer side capped at `max_long` (0 = native).
pub fn fit(w: f64, h: f64, max_long: u32) -> (u32, u32) {
    let long = w.max(h);
    let k = if max_long > 0 && long > max_long as f64 { max_long as f64 / long } else { 1.0 };
    (even(w * k), even(h * k))
}

/// The largest even number not above `v`.
pub fn even_floor(v: u32) -> u32 {
    v & !1
}

/// A rectangle of pixels in a captured texture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Region {
    pub fn full(w: u32, h: u32) -> Self {
        Region { x: 0, y: 0, w, h }
    }

    /// This region inside a `w`×`h` texture, trimmed to even size; None if less than 2×2 is left.
    pub fn clip(self, w: u32, h: u32) -> Option<Region> {
        let (x, y) = (self.x.min(w), self.y.min(h));
        let rw = even_floor(self.w.min(w - x));
        let rh = even_floor(self.h.min(h - y));
        (rw >= 2 && rh >= 2).then_some(Region { x, y, w: rw, h: rh })
    }
}

/// The part of a `display_w`×`display_h` display an area recording crops out: `rect` is
/// `[x, y, width, height]` in display-local pixels (a negative size counts from the other edge),
/// clipped to the display and trimmed to even size.
pub fn area_region(display_w: u32, display_h: u32, rect: [f64; 4]) -> Option<Region> {
    if rect.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let [x, y, w, h] = rect;
    let px = |v: f64, max: u32| v.round().clamp(0.0, max as f64) as u32;
    let (x0, x1) = (px(x.min(x + w), display_w), px(x.max(x + w), display_w));
    let (y0, y1) = (px(y.min(y + h), display_h), px(y.max(y + h), display_h));
    Region { x: x0, y: y0, w: x1 - x0, h: y1 - y0 }.clip(display_w, display_h)
}

/// Where a captured picture lands in the output frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Fits a `src_w`×`src_h` picture into an `out_w`×`out_h` frame, keeping its aspect ratio and
/// centring it (a window resized mid-recording ends up letterboxed). A fit within 1 % of the
/// frame fills it instead, so even-size rounding never leaves a hairline bar.
pub fn letterbox(src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> Placement {
    let full = Placement { x: 0, y: 0, w: out_w, h: out_h };
    if src_w == 0 || src_h == 0 || out_w == 0 || out_h == 0 {
        return full;
    }
    let s = (out_w as f64 / src_w as f64).min(out_h as f64 / src_h as f64);
    let w = ((src_w as f64 * s).round() as u32).clamp(1, out_w);
    let h = ((src_h as f64 * s).round() as u32).clamp(1, out_h);
    if (out_w - w) as u64 * 100 <= out_w as u64 && (out_h - h) as u64 * 100 <= out_h as u64 {
        return full;
    }
    Placement { x: (out_w - w) / 2, y: (out_h - h) / 2, w, h }
}

/// The desktop → video mapping for a `src_w`×`src_h` picture whose top-left pixel is at desktop
/// (`x`, `y`), placed into an `out_w`×`out_h` frame by [`letterbox`].
pub fn letterbox_geometry(x: f64, y: f64, src_w: u32, src_h: u32, out_w: u32, out_h: u32) -> Geometry {
    let p = letterbox(src_w, src_h, out_w, out_h);
    let sx = p.w as f64 / src_w.max(1) as f64;
    let sy = p.h as f64 / src_h.max(1) as f64;
    Geometry { origin_x: x - p.x as f64 / sx, origin_y: y - p.y as f64 / sy, scale_x: sx, scale_y: sy }
}

/// Display scale from a monitor's effective DPI (96 DPI = 100 %).
pub fn dpi_scale(dpi: u32) -> f64 {
    if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 }
}

// ---- timing ----

/// Seconds on the QueryPerformanceCounter timeline ([`crate::clock::now`]) from a WinRT
/// `SystemRelativeTime`, which is the same counter expressed in 100 ns ticks.
pub fn qpc_ticks_to_seconds(ticks_100ns: i64) -> f64 {
    ticks_100ns as f64 * 1e-7
}

/// A frame's capture time: its own timestamp when that is plausible (within a second of `now`),
/// else `now`.
pub fn frame_time(ticks_100ns: i64, now: f64) -> f64 {
    let t = qpc_ticks_to_seconds(ticks_100ns);
    if ticks_100ns > 0 && (t - now).abs() < 1.0 { t } else { now }
}

/// Keeps frames at no more than the target rate (Windows.Graphics.Capture delivers one per
/// display refresh while the content changes).
#[derive(Debug, Clone)]
pub struct Pacer {
    period: f64,
    next: Option<f64>,
}

impl Pacer {
    pub fn new(fps: u32) -> Self {
        Pacer { period: 1.0 / fps.clamp(1, 240) as f64, next: None }
    }

    /// Whether to keep a frame captured at `t`.
    pub fn admit(&mut self, t: f64) -> bool {
        // A quarter period of slack: frame times jitter around the display's vsync.
        if let Some(next) = self.next
            && t < next - self.period * 0.25
        {
            return false;
        }
        self.next = Some(match self.next {
            // On schedule: stay on the grid so the average rate is exactly the target.
            Some(next) if t - next <= self.period => next + self.period,
            // First frame, or the first after a pause in screen updates: start a new grid.
            _ => t + self.period,
        });
        true
    }
}

// ---- frames on the CPU ----

/// A BGRA picture in memory, rows `stride` bytes apart.
#[derive(Debug, Clone, Copy)]
pub struct Bgra<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub width: usize,
    pub height: usize,
}

impl Bgra<'_> {
    /// Whether `data` holds every pixel the dimensions claim (the last row may stop at its end).
    pub fn is_valid(&self) -> bool {
        let Some(row) = self.width.checked_mul(4) else { return false };
        let need = self.height.checked_sub(1).and_then(|h| h.checked_mul(self.stride)).and_then(|v| v.checked_add(row));
        self.width > 0 && self.stride >= row && need.is_some_and(|need| self.data.len() >= need)
    }

    fn row(&self, y: usize) -> &[u8] {
        &self.data[y * self.stride..y * self.stride + self.width * 4]
    }
}

/// Builds frames on the CPU when the captured picture isn't the output size: scales it to fit
/// (aspect kept, centred on opaque black) with 2×2 box reductions while it is at least twice the
/// target and one bilinear pass for the rest. Buffers carry over from frame to frame.
#[derive(Default)]
pub struct Composer {
    out: Vec<u8>,
    out_size: (usize, usize),
    placement: Option<Placement>,
    halves: [Vec<u8>; 2],
    taps: Option<TapTable>,
    scratch: Vec<u8>,
}

impl Composer {
    /// `src` fitted into an `out_w`×`out_h` frame (stride `out_w * 4`); None for malformed input.
    pub fn compose(&mut self, src: Bgra<'_>, out_w: usize, out_h: usize) -> Option<&[u8]> {
        if !src.is_valid() || out_w == 0 || out_h == 0 {
            return None;
        }
        let len = out_w.checked_mul(out_h)?.checked_mul(4)?;
        if self.out_size != (out_w, out_h) || self.out.len() != len {
            self.out.clear();
            self.out.resize(len, 0);
            self.out_size = (out_w, out_h);
            self.placement = None;
        }
        let p = letterbox(src.width as u32, src.height as u32, out_w as u32, out_h as u32);
        if self.placement != Some(p) {
            // Any bars are opaque black; the picture's own area is overwritten below.
            for px in self.out.as_chunks_mut::<4>().0 {
                *px = [0, 0, 0, 255];
            }
            self.placement = Some(p);
        }
        let stride = out_w * 4;
        let dst = &mut self.out[p.y as usize * stride + p.x as usize * 4..];
        scale(src, Target { data: dst, stride, width: p.w as usize, height: p.h as usize }, &mut self.halves, &mut self.taps, &mut self.scratch);
        Some(&self.out[..])
    }
}

/// Where [`scale`] writes: a `width`×`height` picture at the start of `data`.
struct Target<'a> {
    data: &'a mut [u8],
    stride: usize,
    width: usize,
    height: usize,
}

/// Bilinear sample positions: the two source pixels and the second one's weight out of 256.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tap {
    a: usize,
    b: usize,
    wb: u32,
}

struct TapTable {
    key: (usize, usize, usize, usize),
    xs: Vec<Tap>,
    ys: Vec<Tap>,
}

fn taps(src: usize, dst: usize) -> Vec<Tap> {
    let ratio = src as f64 / dst as f64;
    let last = src.saturating_sub(1);
    (0..dst)
        .map(|i| {
            // Pixel centres: output pixel i covers source [i * ratio, (i + 1) * ratio).
            let c = ((i as f64 + 0.5) * ratio - 0.5).clamp(0.0, last as f64);
            let a = c.floor() as usize;
            Tap { a, b: (a + 1).min(last), wb: (((c - a as f64) * 256.0).round() as u32).min(256) }
        })
        .collect()
}

/// Scales `src` into `dst` (both valid; `dst` holds `height` rows of `stride` bytes, the last
/// one possibly just `width * 4`).
fn scale(src: Bgra<'_>, dst: Target<'_>, halves: &mut [Vec<u8>; 2], table: &mut Option<TapTable>, scratch: &mut Vec<u8>) {
    let (dw, dh) = (dst.width, dst.height);
    if dw == 0 || dh == 0 {
        return;
    }
    let [a, b] = halves;
    // 2×2 box reductions while the picture is at least twice the target: cheap, and they keep the
    // bilinear pass from skipping (aliasing) source pixels on big reductions.
    let (mut w, mut h, mut level) = (src.width, src.height, 0usize);
    while w >= 2 * dw && h >= 2 * dh {
        let (nw, nh) = (w / 2, h / 2);
        // When the final 2×2 reduction hits the exact output size (e.g. 4K → 1080p), write
        // directly into `dst.data` and skip the intermediate buffer + memcpy.
        if (nw, nh) == (dw, dh) {
            let from = match level {
                0 => src,
                n if n % 2 == 1 => Bgra { data: &a[..], stride: w * 4, width: w, height: h },
                _ => Bgra { data: &b[..], stride: w * 4, width: w, height: h },
            };
            let dst_stride = dst.stride;
            par_rows(dst.data, dst_stride, nh, nw * nh, scratch, |y0, rows, band, _| halve_rows(from, y0, rows, dst_stride, band));
            return;
        }
        let (from, to) = match level {
            0 => (src, &mut *a),
            n if n % 2 == 1 => (Bgra { data: &a[..], stride: w * 4, width: w, height: h }, &mut *b),
            _ => (Bgra { data: &b[..], stride: w * 4, width: w, height: h }, &mut *a),
        };
        let need = nw * nh * 4;
        if to.len() != need {
            to.resize(need, 0);
        }
        par_rows(to, nw * 4, nh, nw * nh, scratch, |y0, rows, band, _| halve_rows(from, y0, rows, nw * 4, band));
        (w, h, level) = (nw, nh, level + 1);
    }
    let cur = match level {
        0 => src,
        n if n % 2 == 1 => Bgra { data: &a[..], stride: w * 4, width: w, height: h },
        _ => Bgra { data: &b[..], stride: w * 4, width: w, height: h },
    };
    if (w, h) == (dw, dh) {
        for y in 0..dh {
            dst.data[y * dst.stride..y * dst.stride + dw * 4].copy_from_slice(cur.row(y));
        }
        return;
    }
    let key = (w, h, dw, dh);
    if table.as_ref().is_none_or(|t| t.key != key) {
        *table = Some(TapTable { key, xs: taps(w, dw), ys: taps(h, dh) });
    }
    let Some(t) = table.as_ref() else { return };
    let stride = dst.stride;
    par_rows(dst.data, stride, dh, dw * dh, scratch, |y0, rows, band, tmp| {
        if tmp.len() != w * 4 {
            tmp.resize(w * 4, 0);
        }
        for (i, ty) in t.ys[y0..y0 + rows].iter().enumerate() {
            bilinear_row(cur, &t.xs, *ty, tmp, &mut band[i * stride..i * stride + dw * 4]);
        }
    });
}

/// Output rows `y0..y0 + rows` of a 2×2 box reduction of `src` into `band` (rows `stride` apart).
fn halve_rows(src: Bgra<'_>, y0: usize, rows: usize, stride: usize, band: &mut [u8]) {
    let nw = src.width / 2;
    for i in 0..rows {
        let (r0, r1) = (src.row(2 * (y0 + i)).as_chunks::<8>().0, src.row(2 * (y0 + i) + 1).as_chunks::<8>().0);
        let out = band[i * stride..i * stride + nw * 4].as_chunks_mut::<4>().0;
        for ((o, p), q) in out.iter_mut().zip(r0).zip(r1) {
            for (c, v) in o.iter_mut().enumerate() {
                *v = ((p[c] as u32 + p[c + 4] as u32 + q[c] as u32 + q[c + 4] as u32 + 2) >> 2) as u8;
            }
        }
    }
}

/// One output row of a separable bilinear scale: a vertical blend of the two source rows into
/// `tmp`, then a horizontal blend into `out`.
fn bilinear_row(src: Bgra<'_>, xs: &[Tap], ty: Tap, tmp: &mut [u8], out: &mut [u8]) {
    let row_src: &[u8] = if ty.wb == 0 {
        src.row(ty.a)
    } else if ty.wb == 256 {
        src.row(ty.b)
    } else {
        let (r0, r1) = (src.row(ty.a), src.row(ty.b));
        let (wa, wb) = (256 - ty.wb, ty.wb);
        for ((t, &p), &q) in tmp.iter_mut().zip(r0).zip(r1) {
            *t = ((p as u32 * wa + q as u32 * wb + 128) >> 8) as u8;
        }
        tmp
    };
    for (o, x) in out.as_chunks_mut::<4>().0.iter_mut().zip(xs) {
        let (pa, pb) = (&row_src[x.a * 4..x.a * 4 + 4], &row_src[x.b * 4..x.b * 4 + 4]);
        let (wa, wb) = (256 - x.wb, x.wb);
        for ((v, &p), &q) in o.iter_mut().zip(pa).zip(pb) {
            *v = ((p as u32 * wa + q as u32 * wb + 128) >> 8) as u8;
        }
    }
}

fn worker_threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 4))
}

#[derive(Clone, Copy)]
struct Band {
    y0: usize,
    rows: usize,
    ptr: *mut u8,
    len: usize,
}

// SAFETY: Each band points to a disjoint slice carved by `split_at_mut`, claimed at most once via
// the atomic band counter, and the caller blocks until every worker finishes before releasing `dst`.
unsafe impl Send for Band {}
unsafe impl Sync for Band {}

#[derive(Clone, Copy)]
struct Job {
    bands: *const Band,
    len: usize,
    next: *const AtomicUsize,
    func: fn(*const (), usize, usize, &mut [u8], &mut Vec<u8>),
    ctx: *const (),
}

// SAFETY: `bands`, `next`, and `ctx` live on the caller's stack for the entire duration of the job
// (`par_rows` waits on `cv_done` until `pending == 0` even across panics via `JobGuard`).
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

struct PoolState {
    generation: u64,
    job: Option<Job>,
    pending: usize,
}

struct ScalePool {
    dispatch: Mutex<()>,
    workers: usize,
    shared: Arc<(Mutex<PoolState>, Condvar, Condvar)>,
}

impl ScalePool {
    fn global() -> &'static ScalePool {
        static POOL: OnceLock<ScalePool> = OnceLock::new();
        POOL.get_or_init(|| {
            let extra = worker_threads().saturating_sub(1);
            let shared = Arc::new((Mutex::new(PoolState { generation: 0, job: None, pending: 0 }), Condvar::new(), Condvar::new()));
            let mut spawned = 0usize;
            for _ in 0..extra {
                let sh = shared.clone();
                if std::thread::Builder::new()
                    .name("dollyscope-scale".into())
                    .spawn(move || {
                        let (lock, cv_work, cv_done) = &*sh;
                        let mut my_gen = 0u64;
                        let mut scratch = Vec::new();
                        loop {
                            let job = {
                                let mut st = lock.lock().unwrap();
                                while st.generation == my_gen {
                                    st = cv_work.wait(st).unwrap();
                                }
                                my_gen = st.generation;
                                st.job
                            };
                            if let Some(job) = job {
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_job(job, &mut scratch)));
                                let mut st = lock.lock().unwrap();
                                st.pending -= 1;
                                if st.pending == 0 {
                                    cv_done.notify_one();
                                }
                            }
                        }
                    })
                    .is_ok()
                {
                    spawned += 1;
                }
            }
            ScalePool { dispatch: Mutex::new(()), workers: spawned, shared }
        })
    }
}

fn run_job(job: Job, scratch: &mut Vec<u8>) {
    // SAFETY: `job.next` and `job.bands[..job.len]` remain alive until every worker decrements
    // `pending` to 0. Each index `i < job.len` is handed out at most once, so slices don't alias.
    let next = unsafe { &*job.next };
    loop {
        let i = next.fetch_add(1, Ordering::Relaxed);
        if i >= job.len {
            break;
        }
        let b = unsafe { *job.bands.add(i) };
        let slice = unsafe { std::slice::from_raw_parts_mut(b.ptr, b.len) };
        (job.func)(job.ctx, b.y0, b.rows, slice, scratch);
    }
}

/// Calls `f(first_row, rows, band, scratch)` over horizontal bands of `dst` (`rows` rows, `stride`
/// bytes apart), spread over a persistent worker pool when there are at least a million pixels of
/// `work`.
fn par_rows<F>(dst: &mut [u8], stride: usize, rows: usize, work: usize, scratch: &mut Vec<u8>, f: F)
where
    F: Fn(usize, usize, &mut [u8], &mut Vec<u8>) + Sync,
{
    let threads = if work >= 1 << 20 { worker_threads() } else { 1 };
    if threads <= 1 || rows < threads * 4 {
        f(0, rows, dst, scratch);
        return;
    }
    let pool = ScalePool::global();
    if pool.workers == 0 {
        f(0, rows, dst, scratch);
        return;
    }
    let Ok(_dispatch) = pool.dispatch.try_lock() else {
        // Another thread is already saturating the pool: finish locally instead of blocking.
        f(0, rows, dst, scratch);
        return;
    };
    let active = pool.workers + 1;
    let per = rows.div_ceil(active * 2);
    let mut bands = Vec::with_capacity(active * 2);
    let (mut rest, mut y) = (dst, 0);
    while y < rows && !rest.is_empty() {
        let n = per.min(rows - y);
        let taken = std::mem::take(&mut rest);
        // The last band keeps whatever is left: its last row may be shorter than `stride`.
        let at = if y + n < rows { (n * stride).min(taken.len()) } else { taken.len() };
        let (head, tail) = taken.split_at_mut(at);
        bands.push(Band { y0: y, rows: n, ptr: head.as_mut_ptr(), len: head.len() });
        (rest, y) = (tail, y + n);
    }
    fn trampoline<F: Fn(usize, usize, &mut [u8], &mut Vec<u8>) + Sync>(ctx: *const (), y0: usize, rows: usize, band: &mut [u8], scratch: &mut Vec<u8>) {
        // SAFETY: `ctx` points to `f` on `par_rows`'s stack frame, alive until `JobGuard` drops.
        let f = unsafe { &*(ctx as *const F) };
        f(y0, rows, band, scratch);
    }
    let next = AtomicUsize::new(0);
    let job = Job { bands: bands.as_ptr(), len: bands.len(), next: &next, func: trampoline::<F>, ctx: (&f as *const F).cast() };
    let (lock, cv_work, _) = &*pool.shared;
    {
        let mut st = lock.lock().unwrap();
        st.job = Some(job);
        st.pending = pool.workers;
        st.generation += 1;
        cv_work.notify_all();
    }
    // Wait for all workers before `bands`, `next`, `f`, and `dst` leave scope, even on panic.
    struct JobGuard<'a>(&'a (Mutex<PoolState>, Condvar, Condvar));
    impl Drop for JobGuard<'_> {
        fn drop(&mut self) {
            let (lock, _, cv_done) = self.0;
            let mut st = lock.lock().unwrap();
            while st.pending > 0 {
                st = cv_done.wait(st).unwrap();
            }
            st.job = None;
        }
    }
    let _guard = JobGuard(&pool.shared);
    run_job(job, scratch);
}

// ---- cursor images ----

/// Bytes per row of a 1-bit-per-pixel DIB (rows are padded to 32 bits).
pub fn mono_stride(width: usize) -> usize {
    width.div_ceil(32) * 4
}

fn bit(bits: &[u8], row_start: usize, x: usize) -> bool {
    bits[row_start + x / 8] & (0x80 >> (x % 8)) != 0
}

/// Straight-alpha RGBA from a monochrome cursor's mask bitmap: `bits` holds `height` rows of the
/// AND mask then `height` rows of the XOR mask, `stride` bytes per row, most significant bit first.
pub fn mono_cursor_rgba(bits: &[u8], stride: usize, width: usize, height: usize) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || stride * 8 < width || bits.len() < stride * height * 2 {
        return None;
    }
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            out.extend_from_slice(match (bit(bits, y * stride, x), bit(bits, (y + height) * stride, x)) {
                (false, false) => &[0, 0, 0, 255],
                (false, true) => &[255, 255, 255, 255],
                (true, false) => &[0, 0, 0, 0],
                // "Invert the screen" can't be shown in an image; black reads best on light UI.
                (true, true) => &[0, 0, 0, 255],
            });
        }
    }
    Some(out)
}

/// Straight-alpha RGBA from a colour cursor's 32-bit BGRA pixels (straight alpha, as cursors
/// store it). Cursors without an alpha channel take their transparency from the AND `mask`
/// (1 bit per pixel, rows `stride` bytes apart): a set bit over black is transparent.
pub fn color_cursor_rgba(bgra: &[u8], width: usize, height: usize, mask: Option<(&[u8], usize)>) -> Option<Vec<u8>> {
    let n = width.checked_mul(height)?;
    if n == 0 || bgra.len() < n * 4 {
        return None;
    }
    let pixels = bgra[..n * 4].as_chunks::<4>().0;
    let has_alpha = pixels.iter().any(|p| p[3] != 0);
    let mask = mask.filter(|(m, stride)| stride * 8 >= width && m.len() >= stride * height);
    let mut out = Vec::with_capacity(n * 4);
    for (i, p) in pixels.iter().enumerate() {
        let alpha = match (has_alpha, mask) {
            (true, _) => p[3],
            (false, Some((m, stride))) if bit(m, (i / width) * stride, i % width) && p[..3] == [0, 0, 0] => 0,
            (false, _) => 255,
        };
        out.extend_from_slice(&[p[2], p[1], p[0], alpha]);
    }
    Some(out)
}

/// FNV-1a, for cursor identity.
#[derive(Debug, Clone, Copy)]
pub struct Fnv(pub u64);

impl Default for Fnv {
    fn default() -> Self {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    pub fn write(&mut self, bytes: &[u8]) -> &mut Self {
        for &b in bytes {
            self.0 = (self.0 ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self
    }
}

/// Identity of a cursor image (pixels, size and hot spot).
pub fn cursor_key(rgba: &[u8], width: u32, height: u32, hotspot: (u32, u32)) -> u64 {
    Fnv::default().write(&width.to_le_bytes()).write(&height.to_le_bytes()).write(&hotspot.0.to_le_bytes()).write(&hotspot.1.to_le_bytes()).write(rgba).0
}

const CRC32_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

fn crc32(parts: &[&[u8]]) -> u32 {
    let mut crc = !0u32;
    for part in parts {
        for &b in *part {
            crc = (crc >> 8) ^ CRC32_TABLE[((crc ^ b as u32) & 0xff) as usize];
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &v in chunk {
            a += v as u32;
            b += a;
        }
        (a, b) = (a % 65_521, b % 65_521);
    }
    (b << 16) | a
}

/// An 8-bit RGBA PNG with stored (uncompressed) deflate blocks: cursor images are small, so a
/// real compressor isn't worth a dependency. None if `rgba` is shorter than the size says.
pub fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let row = width as usize * 4;
    if width == 0 || height == 0 || rgba.len() < row * height as usize {
        return None;
    }
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks_exact(row).take(height as usize) {
        raw.push(0); // filter: none
        raw.extend_from_slice(line);
    }
    let mut z = vec![0x78, 0x01];
    let blocks = raw.len().div_ceil(65_535);
    for (i, block) in raw.chunks(65_535).enumerate() {
        let len = block.len() as u16;
        z.push((i + 1 == blocks) as u8);
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    z.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8..13].copy_from_slice(&[8, 6, 0, 0, 0]); // 8-bit, RGBA, deflate, adaptive filters, no interlace
    let mut png = Vec::with_capacity(8 + 12 + 13 + 12 + z.len() + 12);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    for (kind, data) in [(b"IHDR", &ihdr[..]), (b"IDAT", &z[..]), (b"IEND", &[][..])] {
        png.extend_from_slice(&(data.len() as u32).to_be_bytes());
        png.extend_from_slice(kind);
        png.extend_from_slice(data);
        png.extend_from_slice(&crc32(&[kind, data]).to_be_bytes());
    }
    Some(png)
}

// ---- keys ----

const F_KEYS: [&str; 24] = [
    "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23",
    "F24",
];

/// Names for keys that don't type text (virtual-key codes), matching the macOS backend's labels.
pub fn special_key_name(vk: u16) -> Option<&'static str> {
    Some(match vk {
        0x0D => "Enter",
        0x09 => "Tab",
        0x20 => "Space",
        0x08 => "Backspace",
        0x1B => "Escape",
        0x2E => "Delete",
        0x24 => "Home",
        0x23 => "End",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x25 => "Left",
        0x27 => "Right",
        0x26 => "Up",
        0x28 => "Down",
        0x70..=0x87 => F_KEYS[(vk - 0x70) as usize],
        0x2D => "Insert",
        0x2C => "PrintScreen",
        0x13 => "Pause",
        _ => return None,
    })
}

/// Shift, Ctrl, Alt, Windows and the lock keys: pressed on their own they aren't key presses.
pub fn is_modifier_key(vk: u16) -> bool {
    matches!(vk, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0x91 | 0xA0..=0xA5)
}

/// `VK_PACKET`: a character sent by software (emoji panel, IMEs) rather than a key.
pub const VK_PACKET: u16 = 0xE7;

/// US-layout characters for keys whose layout mapping came back empty.
fn fallback_key_char(vk: u16) -> Option<char> {
    Some(match vk {
        0x30..=0x39 | 0x41..=0x5A => vk as u8 as char,
        0x60..=0x69 => (b'0' + (vk - 0x60) as u8) as char,
        0x6A => '*',
        0x6B => '+',
        0x6D => '-',
        0x6E => '.',
        0x6F => '/',
        0xBA => ';',
        0xBB => '=',
        0xBC => ',',
        0xBD => '-',
        0xBE => '.',
        0xBF => '/',
        0xC0 => '`',
        0xDB => '[',
        0xDC => '\\',
        0xDD => ']',
        0xDE => '\'',
        _ => return None,
    })
}

/// The label for a key pressed with Ctrl, Alt or Windows (or that typed nothing): the key's
/// unshifted character in the active layout, as `MapVirtualKeyExW(MAPVK_VK_TO_CHAR)` returned it
/// (`mapped`; bit 31 marks a dead key), uppercase — like the macOS backend's US key names.
pub fn base_key_label(vk: u16, mapped: u32) -> Option<String> {
    let mapped = char::from_u32(mapped & 0xFFFF).filter(|c| *c != '\0' && !c.is_control());
    let c = mapped.or_else(|| fallback_key_char(vk))?;
    Some(c.to_uppercase().collect())
}

/// The text a key press typed: `ToUnicodeEx`'s result `n` over `buf` (negative for a dead key,
/// whose accent is then in `buf[0]`). None when nothing printable was typed.
pub fn typed_label(buf: &[u16], n: i32) -> Option<String> {
    let len = if n < 0 { 1 } else { n as usize };
    let s = String::from_utf16(buf.get(..len)?).ok()?;
    (!s.is_empty() && !s.chars().any(char::is_control)).then_some(s)
}

/// The character a `VK_PACKET` event carries in its scan code (lone surrogate halves are skipped).
pub fn packet_label(scan: u32) -> Option<String> {
    char::from_u32(scan & 0xFFFF).filter(|c| !c.is_control()).map(String::from)
}

// ---- mouse buttons ----

/// Button bits for [`crate::input::Probe::buttons`] (0 primary, 1 secondary, 2 middle) from the
/// physical left/right/middle buttons; `swapped` is Windows' "switch primary and secondary".
pub fn button_bits(left: bool, right: bool, middle: bool, swapped: bool) -> u8 {
    let (primary, secondary) = if swapped { (right, left) } else { (left, right) };
    (primary as u8) | ((secondary as u8) << 1) | ((middle as u8) << 2)
}

// ---- permissions ----

/// Privacy consent from the `Value` strings in `CapabilityAccessManager\ConsentStore\<capability>`
/// (device-wide, the user's, and the user's "let desktop apps access" switch, each if present):
/// any "Deny" wins, and access is granted when every value present says "Allow".
pub fn consent(values: &[Option<&str>]) -> Permission {
    let present: Vec<&str> = values.iter().flatten().map(|v| v.trim()).collect();
    if present.iter().any(|v| v.eq_ignore_ascii_case("Deny")) {
        Permission::Denied
    } else if !present.is_empty() && present.iter().all(|v| v.eq_ignore_ascii_case("Allow")) {
        Permission::Granted
    } else {
        Permission::Unknown
    }
}

/// The Settings page for a permission.
pub fn settings_uri(which: &str) -> &'static str {
    match which {
        "microphone" => "ms-settings:privacy-microphone",
        "camera" => "ms-settings:privacy-webcam",
        _ => "ms-settings:privacy",
    }
}

// ---- names ----

/// A NUL-terminated UTF-16 buffer as a string.
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// An executable's name without folder or extension (`C:\Apps\Code.exe` → `Code`).
pub fn exe_stem(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    match file.rfind('.') {
        Some(i) if i > 0 => file[..i].to_string(),
        _ => file.to_string(),
    }
}

/// Display names in enumeration order from each monitor's (friendly name, is a laptop panel):
/// "Built-in Display" for the panel (as on macOS), else the monitor's own name, else
/// "Display N"; names that repeat get a number.
pub fn display_names(monitors: &[(Option<String>, bool)]) -> Vec<String> {
    let base: Vec<String> = monitors
        .iter()
        .enumerate()
        .map(|(i, (friendly, internal))| match friendly.as_deref().map(str::trim) {
            _ if *internal => "Built-in Display".to_string(),
            Some(f) if !f.is_empty() => f.to_string(),
            _ => format!("Display {}", i + 1),
        })
        .collect();
    let mut totals: HashMap<&str, usize> = HashMap::with_capacity(base.len());
    for name in &base {
        *totals.entry(name.as_str()).or_insert(0) += 1;
    }
    let mut seen: HashMap<&str, usize> = HashMap::with_capacity(totals.len());
    base.iter()
        .map(|name| {
            if totals[name.as_str()] > 1 {
                let n = seen.entry(name.as_str()).or_insert(0);
                *n += 1;
                format!("{name} ({n})")
            } else {
                name.clone()
            }
        })
        .collect()
}

/// Window classes of the shell itself (desktop, taskbars, shell flyouts), never offered as
/// capture targets.
pub fn is_shell_window_class(class: &str) -> bool {
    matches!(class, "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "Windows.UI.Core.CoreWindow")
}

/// Smallest window offered for capture (as on macOS).
pub fn big_enough(width: f64, height: f64) -> bool {
    width >= 80.0 && height >= 60.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit_and_stay_even() {
        assert_eq!(fit(3840.0, 2160.0, 1920), (1920, 1080));
        assert_eq!(fit(2560.0, 1440.0, 1920), (1920, 1080));
        assert_eq!(fit(1366.0, 768.0, 1280), (1280, 720));
        assert_eq!(fit(1920.0, 1080.0, 0), (1920, 1080));
        assert_eq!(fit(1000.0, 700.0, 4000), (1000, 700));
        assert_eq!(even(1.0), 2);
        assert_eq!((even_floor(1001), even_floor(1000), even_floor(1)), (1000, 1000, 0));
        assert_eq!(dpi_scale(144), 1.5);
        assert_eq!(dpi_scale(0), 1.0);
    }

    #[test]
    fn area_is_clipped_normalized_and_even() {
        assert_eq!(area_region(1920, 1080, [100.4, 50.6, 801.0, 401.0]), Some(Region { x: 100, y: 51, w: 800, h: 400 }));
        // Dragged up and to the left.
        assert_eq!(area_region(1920, 1080, [500.0, 500.0, -100.0, -100.0]), Some(Region { x: 400, y: 400, w: 100, h: 100 }));
        // Hanging off the bottom-right corner.
        assert_eq!(area_region(1920, 1080, [1900.0, 1000.0, 100.0, 100.0]), Some(Region { x: 1900, y: 1000, w: 20, h: 80 }));
        assert_eq!(area_region(1920, 1080, [10.0, 10.0, 1.0, 50.0]), None);
        assert_eq!(area_region(1920, 1080, [f64::NAN, 0.0, 10.0, 10.0]), None);
        assert_eq!(area_region(1920, 1080, [3000.0, 0.0, 10.0, 10.0]), None);
        // A display that got smaller mid-recording.
        assert_eq!(Region { x: 100, y: 100, w: 800, h: 600 }.clip(500, 400), Some(Region { x: 100, y: 100, w: 400, h: 300 }));
        assert_eq!(Region::full(1921, 1081).clip(1921, 1081), Some(Region { x: 0, y: 0, w: 1920, h: 1080 }));
    }

    #[test]
    fn letterbox_keeps_aspect_and_maps_the_pointer() {
        assert_eq!(letterbox(1920, 1080, 1920, 1080), Placement { x: 0, y: 0, w: 1920, h: 1080 });
        assert_eq!(letterbox(1000, 500, 800, 800), Placement { x: 0, y: 200, w: 800, h: 400 });
        assert_eq!(letterbox(500, 1000, 800, 800), Placement { x: 200, y: 0, w: 400, h: 800 });
        // Within rounding of the frame: fill it.
        assert_eq!(letterbox(1000, 563, 640, 360), Placement { x: 0, y: 0, w: 640, h: 360 });

        let g = letterbox_geometry(100.0, 50.0, 1000, 500, 800, 800);
        assert_eq!(g.map(100.0, 50.0), (0.0, 200.0));
        assert_eq!(g.map(1100.0, 550.0), (800.0, 600.0));
        let g = letterbox_geometry(-1920.0, 0.0, 3840, 2160, 1920, 1080);
        assert_eq!(g.map(-1920.0, 0.0), (0.0, 0.0));
        assert_eq!(g.map(0.0, 1080.0), (960.0, 540.0));
    }

    #[test]
    fn frame_times_are_qpc_seconds() {
        assert!((qpc_ticks_to_seconds(12_345_678_901) - 1234.5678901).abs() < 1e-9);
        assert!((frame_time(12_345_678_901, 1234.6) - 1234.5678901).abs() < 1e-9);
        assert_eq!(frame_time(0, 5.0), 5.0);
        assert_eq!(frame_time(100_000_000, 100.0), 100.0, "10 s is implausibly far from now");
    }

    #[test]
    fn pacer_holds_the_rate() {
        let kept = |source_hz: f64, fps: u32| {
            let mut p = Pacer::new(fps);
            (0..(source_hz * 10.0) as usize).filter(|&i| p.admit(i as f64 / source_hz)).count()
        };
        assert_eq!(kept(60.0, 30), 300);
        assert_eq!(kept(60.0, 60), 600);
        assert_eq!(kept(30.0, 60), 300, "slower sources keep every frame");
        let k = kept(144.0, 60);
        assert!((595..=605).contains(&k), "{k}");

        // Timestamps jitter around vsync: still every frame at a matching rate.
        let mut p = Pacer::new(60);
        let jitter = (1..600).filter(|&i| p.admit(i as f64 / 60.0 + if i % 2 == 0 { 0.0012 } else { -0.0012 })).count();
        assert_eq!(jitter, 599);

        // After a still screen, the next frame starts a new schedule.
        let mut p = Pacer::new(30);
        assert!(p.admit(0.0));
        assert!(p.admit(5.0));
        assert!(!p.admit(5.0 + 1.0 / 60.0));
        assert!(p.admit(5.0 + 2.0 / 60.0));
    }

    fn picture(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
        let f = &f;
        (0..h).flat_map(|y| (0..w).flat_map(move |x| f(x, y))).collect()
    }

    #[test]
    fn halving_averages_2x2_blocks() {
        let src = vec![
            0, 0, 0, 255, 4, 8, 12, 255, 100, 100, 100, 255, 200, 200, 200, 255, //
            8, 16, 24, 255, 12, 24, 36, 255, 0, 0, 0, 255, 100, 100, 100, 255,
        ];
        let mut c = Composer::default();
        let out = c.compose(Bgra { data: &src, stride: 16, width: 4, height: 2 }, 2, 1).unwrap();
        assert_eq!(out, &[6, 12, 18, 255, 100, 100, 100, 255]);
    }

    #[test]
    fn bilinear_scales_gradients_and_ignores_row_padding() {
        // 3×2 → 2×1 (ratio 1.5 across, 2 down; no box step as only one axis halves): samples at
        // source x = 0.25 and 1.75, both rows blended (the padding between them is never read).
        let mut src = vec![0, 0, 0, 255, 100, 100, 100, 255, 200, 200, 200, 255];
        src.extend_from_slice(&[9; 4]); // row padding
        src.extend_from_slice(&[0, 0, 0, 255, 100, 100, 100, 255, 200, 200, 200, 255]);
        let mut c = Composer::default();
        let out = c.compose(Bgra { data: &src, stride: 16, width: 3, height: 2 }, 2, 1).unwrap().to_vec();
        assert_eq!(out, vec![25, 25, 25, 255, 175, 175, 175, 255]);

        // Upscale 2×2 → 4×4: corners keep their colour, values stay monotonic.
        let src = picture(2, 2, |x, _| if x == 0 { [0, 0, 0, 255] } else { [200, 200, 200, 255] });
        let out = c.compose(Bgra { data: &src, stride: 8, width: 2, height: 2 }, 4, 4).unwrap();
        let row: Vec<u8> = out[..16].chunks(4).map(|p| p[0]).collect();
        assert_eq!(row, vec![0, 50, 150, 200]);
    }

    #[test]
    fn letterboxed_frames_have_black_bars() {
        let src = picture(4, 2, |_, _| [10, 20, 30, 255]);
        let mut c = Composer::default();
        let out = c.compose(Bgra { data: &src, stride: 16, width: 4, height: 2 }, 4, 4).unwrap().to_vec();
        let rows: Vec<&[u8]> = out.chunks(16).collect();
        assert!(rows[0].chunks(4).all(|p| p == [0, 0, 0, 255]));
        assert!(rows[1].chunks(4).all(|p| p == [10, 20, 30, 255]));
        assert!(rows[2].chunks(4).all(|p| p == [10, 20, 30, 255]));
        assert!(rows[3].chunks(4).all(|p| p == [0, 0, 0, 255]));
        // The bars stay when only the picture changes.
        let src = picture(4, 2, |_, _| [1, 2, 3, 255]);
        let out = c.compose(Bgra { data: &src, stride: 16, width: 4, height: 2 }, 4, 4).unwrap();
        assert_eq!(&out[..4], &[0, 0, 0, 255]);
        assert_eq!(&out[16..20], &[1, 2, 3, 255]);
    }

    #[test]
    fn large_frames_scale_on_several_threads_like_on_one() {
        let (w, h) = (2400, 1350);
        let src = picture(w, h, |x, y| [(x % 251) as u8, (y % 241) as u8, ((x + y) % 239) as u8, 255]);
        let mut c = Composer::default();
        // 2400×1350 → 1600×900: no box step, bilinear only, banded across threads.
        let out = c.compose(Bgra { data: &src, stride: w * 4, width: w, height: h }, 1600, 900).unwrap().to_vec();
        let reference = {
            let xs = taps(w, 1600);
            let ys = taps(h, 900);
            let mut tmp = vec![0u8; w * 4];
            let mut out = vec![0u8; 1600 * 900 * 4];
            let src = Bgra { data: &src, stride: w * 4, width: w, height: h };
            for (y, ty) in ys.iter().enumerate() {
                bilinear_row(src, &xs, *ty, &mut tmp, &mut out[y * 6400..(y + 1) * 6400]);
            }
            out
        };
        assert!(out == reference);
        // 3840×2160 → 1920×1080: one box step, nothing else.
        let src = picture(3840, 2160, |x, _| [(x / 2 % 256) as u8, 0, 0, 255]);
        let out = c.compose(Bgra { data: &src, stride: 3840 * 4, width: 3840, height: 2160 }, 1920, 1080).unwrap();
        assert!(out.chunks(4).take(1920).enumerate().all(|(x, p)| p[0] == (x % 256) as u8));
    }

    #[test]
    fn malformed_pictures_are_refused() {
        let mut c = Composer::default();
        assert!(c.compose(Bgra { data: &[0; 15], stride: 8, width: 2, height: 2 }, 2, 2).is_none());
        assert!(c.compose(Bgra { data: &[0; 16], stride: 4, width: 2, height: 2 }, 2, 2).is_none());
        assert!(c.compose(Bgra { data: &[0; 16], stride: 8, width: 2, height: 2 }, 0, 2).is_none());
        // The last row may end right after its last pixel.
        assert!(c.compose(Bgra { data: &[0; 24], stride: 16, width: 2, height: 2 }, 2, 2).is_some());
    }

    #[test]
    fn monochrome_cursors_map_and_xor_masks() {
        let stride = mono_stride(4);
        assert_eq!((mono_stride(1), mono_stride(32), mono_stride(33)), (4, 4, 8));
        // Pixels: (AND, XOR) = (0,0) black, (0,1) white, (1,0) transparent, (1,1) invert.
        let mut bits = vec![0u8; stride * 2];
        bits[0] = 0b0011_0000;
        bits[stride] = 0b0101_0000;
        let rgba = mono_cursor_rgba(&bits, stride, 4, 1).unwrap();
        assert_eq!(rgba, vec![0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 255]);
        assert!(mono_cursor_rgba(&bits[..stride], stride, 4, 1).is_none());
    }

    #[test]
    fn colour_cursors_keep_alpha_or_use_the_mask() {
        assert_eq!(color_cursor_rgba(&[10, 20, 30, 128, 0, 0, 0, 0], 2, 1, None).unwrap(), vec![30, 20, 10, 128, 0, 0, 0, 0]);
        // No alpha channel: AND bit set over black is transparent; over colour it stays (XOR).
        let mut mask = vec![0u8; 4];
        mask[0] = 0b0110_0000;
        let px = [10, 20, 30, 0, 0, 0, 0, 0, 5, 5, 5, 0];
        assert_eq!(color_cursor_rgba(&px, 3, 1, Some((&mask, 4))).unwrap(), vec![30, 20, 10, 255, 0, 0, 0, 0, 5, 5, 5, 255]);
        assert!(color_cursor_rgba(&px, 4, 1, None).is_none());
        let a = cursor_key(&[1, 2, 3, 4], 1, 1, (0, 0));
        assert_eq!(a, cursor_key(&[1, 2, 3, 4], 1, 1, (0, 0)));
        assert_ne!(a, cursor_key(&[1, 2, 3, 5], 1, 1, (0, 0)));
        assert_ne!(a, cursor_key(&[1, 2, 3, 4], 1, 1, (1, 0)));
    }

    /// Reads back the PNG this module writes: chunk CRCs, IHDR and the stored deflate blocks.
    fn decode_png(png: &[u8]) -> (u32, u32, Vec<u8>) {
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let (mut i, mut size, mut idat) = (8, (0, 0), Vec::new());
        while i < png.len() {
            let len = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
            let (kind, data) = (&png[i + 4..i + 8], &png[i + 8..i + 8 + len]);
            let crc = u32::from_be_bytes(png[i + 8 + len..i + 12 + len].try_into().unwrap());
            assert_eq!(crc, crc32(&[kind, data]), "chunk CRC");
            match kind {
                b"IHDR" => {
                    size = (u32::from_be_bytes(data[..4].try_into().unwrap()), u32::from_be_bytes(data[4..8].try_into().unwrap()));
                    assert_eq!(&data[8..], &[8, 6, 0, 0, 0]);
                }
                b"IDAT" => idat.extend_from_slice(data),
                b"IEND" => assert_eq!(len, 0),
                _ => panic!("unexpected chunk"),
            }
            i += 12 + len;
        }
        assert_eq!((idat[0], idat[1]), (0x78, 0x01));
        assert_eq!((((idat[0] as u16) << 8) | idat[1] as u16) % 31, 0, "zlib header check");
        let (mut p, mut raw) = (2, Vec::new());
        loop {
            let last = idat[p] & 1 == 1;
            assert_eq!(idat[p] >> 1, 0, "stored block");
            let len = u16::from_le_bytes([idat[p + 1], idat[p + 2]]);
            assert_eq!(!len, u16::from_le_bytes([idat[p + 3], idat[p + 4]]));
            raw.extend_from_slice(&idat[p + 5..p + 5 + len as usize]);
            p += 5 + len as usize;
            if last {
                break;
            }
        }
        assert_eq!(u32::from_be_bytes(idat[p..p + 4].try_into().unwrap()), adler32(&raw));
        let row = size.0 as usize * 4 + 1;
        assert!(raw.chunks(row).all(|r| r[0] == 0), "filter bytes");
        (size.0, size.1, raw.chunks(row).flat_map(|r| r[1..].to_vec()).collect())
    }

    #[test]
    fn png_round_trips() {
        assert_eq!(crc32(&[b"IEND"]), 0xAE42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        let rgba = picture(3, 2, |x, y| [x as u8 * 80, y as u8 * 90, 7, 200]);
        assert_eq!(decode_png(&encode_png(3, 2, &rgba).unwrap()), (3, 2, rgba));
        // More than one 64 KiB stored block.
        let big = picture(200, 100, |x, y| [x as u8, y as u8, (x ^ y) as u8, 255]);
        assert_eq!(decode_png(&encode_png(200, 100, &big).unwrap()), (200, 100, big));
        assert!(encode_png(2, 2, &[0; 15]).is_none());
        assert!(encode_png(0, 2, &[]).is_none());
    }

    #[test]
    fn keys_are_named_like_on_macos() {
        for (vk, name) in [
            (0x0D, "Enter"),
            (0x09, "Tab"),
            (0x20, "Space"),
            (0x08, "Backspace"),
            (0x1B, "Escape"),
            (0x2E, "Delete"),
            (0x24, "Home"),
            (0x23, "End"),
            (0x21, "PageUp"),
            (0x22, "PageDown"),
            (0x25, "Left"),
            (0x27, "Right"),
            (0x26, "Up"),
            (0x28, "Down"),
            (0x70, "F1"),
            (0x7B, "F12"),
            (0x87, "F24"),
        ] {
            assert_eq!(special_key_name(vk), Some(name), "{vk:#x}");
        }
        assert_eq!(special_key_name(0x41), None);
        for vk in [0x10, 0x11, 0x12, 0x14, 0x5B, 0x5C, 0xA0, 0xA3, 0xA5] {
            assert!(is_modifier_key(vk), "{vk:#x}");
        }
        assert!(!is_modifier_key(0x41) && !is_modifier_key(0x0D));
    }

    #[test]
    fn key_labels_follow_the_layout() {
        assert_eq!(base_key_label(0x41, 'A' as u32).as_deref(), Some("A"));
        assert_eq!(base_key_label(0x41, 0).as_deref(), Some("A"), "US fallback");
        assert_eq!(base_key_label(0x31, '1' as u32).as_deref(), Some("1"));
        assert_eq!(base_key_label(0xBA, 'ö' as u32).as_deref(), Some("Ö"), "German layout");
        assert_eq!(base_key_label(0xDD, 0x8000_0000 | '´' as u32).as_deref(), Some("´"), "dead key");
        assert_eq!(base_key_label(0x63, 0).as_deref(), Some("3"), "numpad");
        assert_eq!(base_key_label(0xAD, 0), None, "volume mute");

        assert_eq!(typed_label(&['a' as u16, 0], 1).as_deref(), Some("a"));
        assert_eq!(typed_label(&['A' as u16], 1).as_deref(), Some("A"));
        assert_eq!(typed_label(&['^' as u16], -1).as_deref(), Some("^"), "dead key");
        assert_eq!(typed_label(&['\r' as u16], 1), None);
        assert_eq!(typed_label(&[0x1B], 1), None);
        assert_eq!(typed_label(&[0; 4], 0), None);
        assert_eq!(typed_label(&[0xD83D], 1), None, "lone surrogate");

        assert_eq!(packet_label('é' as u32).as_deref(), Some("é"));
        assert_eq!(packet_label(0xD83D), None);
    }

    #[test]
    fn buttons_respect_swapped_mice() {
        assert_eq!(button_bits(true, false, false, false), 0b001);
        assert_eq!(button_bits(false, true, false, false), 0b010);
        assert_eq!(button_bits(true, false, false, true), 0b010, "left is secondary when swapped");
        assert_eq!(button_bits(false, true, true, true), 0b101);
    }

    #[test]
    fn consent_reads_the_privacy_switches() {
        assert_eq!(consent(&[Some("Allow"), Some("Allow"), Some("Allow")]), Permission::Granted);
        assert_eq!(consent(&[None, Some("Allow"), None]), Permission::Granted);
        assert_eq!(consent(&[Some("Allow"), Some("Allow"), Some("Deny")]), Permission::Denied, "desktop apps off");
        assert_eq!(consent(&[Some("Deny"), Some("Allow"), Some("Allow")]), Permission::Denied, "device-wide off");
        assert_eq!(consent(&[None, Some("Prompt"), None]), Permission::Unknown);
        assert_eq!(consent(&[None, None, None]), Permission::Unknown);
        assert_eq!(settings_uri("microphone"), "ms-settings:privacy-microphone");
        assert_eq!(settings_uri("camera"), "ms-settings:privacy-webcam");
        assert_eq!(settings_uri("screen"), "ms-settings:privacy");
    }

    #[test]
    fn names_from_the_system() {
        assert_eq!(from_wide(&[72, 105, 0, 65]), "Hi");
        assert_eq!(from_wide(&[72, 105]), "Hi");
        assert_eq!(exe_stem(r"C:\Program Files\Mozilla Firefox\firefox.exe"), "firefox");
        assert_eq!(exe_stem("Code.exe"), "Code");
        assert_eq!(exe_stem(r"C:\tools.d\run"), "run");
        assert_eq!(exe_stem(".hidden"), ".hidden");
        let names = display_names(&[(Some("DELL U2720Q".into()), false), (None, true), (Some("DELL U2720Q".into()), false), (Some(" ".into()), false)]);
        assert_eq!(names, vec!["DELL U2720Q (1)", "Built-in Display", "DELL U2720Q (2)", "Display 4"]);
        assert!(is_shell_window_class("Progman") && !is_shell_window_class("Chrome_WidgetWin_1"));
        assert!(big_enough(80.0, 60.0) && !big_enough(79.0, 600.0));
    }
}
