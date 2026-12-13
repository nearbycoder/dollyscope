//! The pointer, click and key log. A sampler thread polls the pointer position and button state
//! at 240 Hz (no special permission needed on any OS) and the cursor shape at 10 Hz; keys come
//! from a platform listener when the user allowed it. Everything is stamped on the recording clock
//! through [`TimeMap`] so pauses cut cleanly.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use model::{Click, CursorKind, CursorSample, CursorShape, InputLog, KeyDetail, KeyPress, Mods};

use crate::{Geometry, clock};

/// Maps capture-clock time to recording time, skipping paused spans.
#[derive(Debug)]
pub struct TimeMap {
    paused: AtomicBool,
    inner: Mutex<TimeMapInner>,
}

#[derive(Debug)]
struct TimeMapInner {
    t0: f64,
    paused_since: Option<f64>,
    paused_total: f64,
    /// Completed `(pause_start, pause_end)` intervals on the capture clock so delayed in-flight
    /// callbacks from before or during a pause still map accurately.
    pauses: Vec<(f64, f64)>,
}

impl TimeMap {
    pub fn new(t0: f64) -> Self {
        Self {
            paused: AtomicBool::new(false),
            inner: Mutex::new(TimeMapInner { t0, paused_since: None, paused_total: 0.0, pauses: Vec::new() }),
        }
    }

    /// Recording time for capture-clock time `t`, or None while paused (or before the start).
    pub fn map(&self, t: f64) -> Option<f64> {
        let i = self.inner.lock().unwrap();
        if i.paused_since.is_some_and(|p| t >= p) {
            return None;
        }
        let mut paused_before = 0.0;
        for &(start, end) in &i.pauses {
            if t >= start && t < end {
                return None;
            }
            if end <= t {
                paused_before += end - start;
            }
        }
        let r = t - i.t0 - paused_before;
        (r >= -0.05).then_some(r.max(0.0))
    }

    /// Moves the start to `t0` (capture clock), forgetting pauses. Used when starting the stream
    /// waited on the person (the Wayland screen-share picker), so that wait isn't recorded.
    pub fn rebase(&self, t0: f64) {
        let mut i = self.inner.lock().unwrap();
        *i = TimeMapInner { t0, paused_since: None, paused_total: 0.0, pauses: Vec::new() };
        self.paused.store(false, Ordering::Release);
    }

    pub fn now(&self) -> Option<f64> {
        self.map(clock::now())
    }

    /// Elapsed recording time (frozen while paused).
    pub fn elapsed(&self) -> f64 {
        let i = self.inner.lock().unwrap();
        let end = i.paused_since.unwrap_or_else(clock::now);
        (end - i.t0 - i.paused_total).max(0.0)
    }

    pub fn pause(&self) {
        let mut i = self.inner.lock().unwrap();
        if i.paused_since.is_none() {
            i.paused_since = Some(clock::now());
            self.paused.store(true, Ordering::Release);
        }
    }

    pub fn resume(&self) {
        let mut i = self.inner.lock().unwrap();
        if let Some(p) = i.paused_since.take() {
            let now = clock::now();
            if now > p {
                i.paused_total += now - p;
                i.pauses.push((p, now));
            }
            self.paused.store(false, Ordering::Release);
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }
}

/// A cursor shape seen by the platform probe.
#[derive(Debug, Clone)]
pub struct ShapeSample {
    /// Identity for deduplication (e.g. a hash of the image).
    pub key: u64,
    pub kind: CursorKind,
    pub png: Option<Vec<u8>>,
    pub hotspot: [f32; 2],
    pub size: [u32; 2],
    pub scale: f32,
}

/// What a platform reports when polled.
pub trait Probe: Send {
    /// Pointer position in global desktop coordinates.
    fn pointer(&mut self) -> Option<(f64, f64)>;
    /// Pressed buttons: bit 0 primary, bit 1 secondary, bit 2 middle.
    fn buttons(&mut self) -> u8;
    /// The current cursor shape (called ~10×/s).
    fn shape(&mut self) -> Option<ShapeSample> {
        None
    }
}

/// A key press from a platform key listener (capture-clock time).
#[derive(Debug, Clone)]
pub struct RawKey {
    pub time: f64,
    /// Display label ("A", "Enter", "←", "F5") — None if unknown.
    pub label: Option<String>,
    pub mods: Mods,
    /// Whether this is a special (non-text) key.
    pub special: bool,
}

pub type GeometryFn = Arc<dyn Fn() -> Geometry + Send + Sync>;

struct Shared {
    log: InputLog,
}

pub struct InputTracker {
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<Shared>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    keys: Mutex<Option<Box<dyn KeyListener>>>,
}

/// A running key listener; dropping or stopping it ends the listening.
pub trait KeyListener: Send {
    fn stop(self: Box<Self>);
}

impl InputTracker {
    /// Starts sampling. `cursor_dir` receives captured cursor images (`cursors/` in the project).
    pub fn start(time: Arc<TimeMap>, geometry: GeometryFn, detail: KeyDetail, cursor_dir: PathBuf, clicks_observable: bool) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let mut log = InputLog { key_detail: detail, has_clicks: clicks_observable, ..Default::default() };
        log.shapes.push(model::CursorShape::default());
        let shared = Arc::new(Mutex::new(Shared { log }));
        let mut threads = Vec::new();

        if let Some(mut probe) = crate::platform::input_probe() {
            let (stop2, shared2, time2) = (stop.clone(), shared.clone(), time.clone());
            threads.push(
                std::thread::Builder::new()
                    .name("dollyscope-input".into())
                    .spawn(move || {
                        let _ = std::fs::create_dir_all(&cursor_dir);
                        let period = std::time::Duration::from_micros(4167);
                        let mut last_buttons = 0u8;
                        let mut open_clicks: [Option<usize>; 3] = [None; 3];
                        let mut last_pos: Option<(f32, f32)> = None;
                        let mut last_sample_t = f64::NEG_INFINITY;
                        let mut last_active_t = 0.0f64;
                        let mut tick = 0u64;
                        let mut shape_idx = 0u16;
                        let mut shapes: HashMap<u64, u16> = HashMap::new();
                        let mut next_shape_idx = 1u16;
                        while !stop2.load(Ordering::Relaxed) {
                            let now = clock::now();
                            let Some(t) = time2.map(now) else {
                                // Close any buttons held across a pause so releases during the
                                // pause don't leave stuck click spans.
                                if last_buttons != 0 {
                                    let mut sh = shared2.lock().unwrap();
                                    for slot in &mut open_clicks {
                                        if let Some(i) = slot.take() {
                                            sh.log.clicks[i].up = Some(last_active_t);
                                        }
                                    }
                                    last_buttons = 0;
                                }
                                std::thread::sleep(period);
                                continue;
                            };
                            last_active_t = t;
                            if tick.is_multiple_of(24)
                                && let Some(s) = probe.shape()
                            {
                                shape_idx = match shapes.get(&s.key) {
                                    Some(&i) => i,
                                    None if next_shape_idx < u16::MAX => {
                                        let idx = next_shape_idx;
                                        next_shape_idx += 1;
                                        // Write cursor PNG outside `shared2` so OS key hooks never wait on disk I/O.
                                        let image = s.png.as_ref().and_then(|png| {
                                            let name = format!("cursor-{idx}.png");
                                            std::fs::write(cursor_dir.join(&name), png).ok().map(|_| format!("cursors/{name}"))
                                        });
                                        let mut sh = shared2.lock().unwrap();
                                        let actual = sh.log.shapes.len() as u16;
                                        sh.log.shapes.push(CursorShape { kind: s.kind, image, hotspot: s.hotspot, size: s.size, scale: s.scale });
                                        shapes.insert(s.key, actual);
                                        actual
                                    }
                                    None => shape_idx,
                                };
                            }
                            tick += 1;
                            let g = geometry();
                            if let Some((gx, gy)) = probe.pointer() {
                                let (x, y) = g.map(gx, gy);
                                let moved = last_pos.is_none_or(|(px, py)| (px - x).abs() > 0.05 || (py - y).abs() > 0.05);
                                // Keep a sample at least every 100 ms even when still, so the
                                // path has anchors.
                                let record_cursor = moved || t - last_sample_t > 0.1;
                                let b = probe.buttons();
                                let buttons_changed = b != last_buttons;
                                if record_cursor || buttons_changed {
                                    let mut sh = shared2.lock().unwrap();
                                    if record_cursor {
                                        sh.log.cursor.push(CursorSample { t, x, y, shape: shape_idx });
                                        last_pos = Some((x, y));
                                        last_sample_t = t;
                                    }
                                    if buttons_changed {
                                        for bit in 0..3u8 {
                                            let (was, is) = (last_buttons & (1 << bit) != 0, b & (1 << bit) != 0);
                                            if is && !was {
                                                sh.log.clicks.push(Click { t, x, y, button: bit, up: None });
                                                open_clicks[bit as usize] = Some(sh.log.clicks.len() - 1);
                                            } else if was
                                                && !is
                                                && let Some(i) = open_clicks[bit as usize].take()
                                            {
                                                sh.log.clicks[i].up = Some(t);
                                            }
                                        }
                                        last_buttons = b;
                                    }
                                }
                            }
                            let spent = std::time::Duration::from_secs_f64((clock::now() - now).max(0.0));
                            std::thread::sleep(period.saturating_sub(spent));
                        }
                    })
                    .expect("spawn input thread"),
            );
        }

        let keys = if detail != KeyDetail::None {
            let (shared3, time3) = (shared.clone(), time.clone());
            crate::platform::key_listener(Box::new(move |k: RawKey| {
                let Some(t) = time3.map(k.time) else { return };
                let label = match detail {
                    KeyDetail::Full => k.label,
                    KeyDetail::Shortcuts if k.special || k.mods.any_command() => k.label,
                    _ => None,
                };
                shared3.lock().unwrap().log.keys.push(KeyPress { t, key: label, mods: k.mods });
            }))
        } else {
            None
        };
        if keys.is_none() {
            let mut sh = shared.lock().unwrap();
            if sh.log.key_detail != KeyDetail::None && crate::platform::key_listener_needs_permission() {
                sh.log.key_detail = KeyDetail::None;
            }
        }
        Self { stop, shared, threads: Mutex::new(threads), keys: Mutex::new(keys) }
    }

    /// Records a pointer position reported by the capture itself (Wayland).
    pub fn push_cursor(&self, t: f64, x: f32, y: f32) {
        self.shared.lock().unwrap().log.cursor.push(CursorSample { t, x, y, shape: 0 });
    }

    /// Stops the sampler thread and OS key listener; safe to call more than once.
    pub fn stop_threads(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(k) = self.keys.lock().unwrap().take() {
            k.stop();
        }
        for t in self.threads.lock().unwrap().drain(..) {
            let _ = t.join();
        }
    }

    /// Stops all sampling and returns the collected log without requiring exclusive `Arc` ownership.
    pub fn finish_log(&self) -> InputLog {
        self.stop_threads();
        let mut log = std::mem::take(&mut self.shared.lock().unwrap().log);
        log.normalize();
        log
    }

    pub fn finish(self) -> InputLog {
        self.finish_log()
    }
}

impl Drop for InputTracker {
    fn drop(&mut self) {
        self.stop_threads();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_map_skips_pauses() {
        let t0 = clock::now();
        let m = TimeMap::new(t0);
        assert!(m.map(t0 + 1.0).unwrap() - 1.0 < 1e-9);
        m.pause();
        assert!(m.map(clock::now()).is_none());
        std::thread::sleep(std::time::Duration::from_millis(30));
        m.resume();
        let after = m.map(clock::now()).unwrap();
        let real = clock::now() - t0;
        assert!(real - after >= 0.025, "the 30 ms pause was removed: real {real}, recorded {after}");
        assert!(m.map(t0 - 1.0).is_none(), "before the start");
    }

    #[test]
    fn time_map_handles_delayed_callbacks_across_pauses() {
        let m = TimeMap::new(100.0);
        {
            let mut i = m.inner.lock().unwrap();
            i.pauses.push((105.0, 110.0));
            i.paused_total = 5.0;
        }
        // Delayed callback captured BEFORE the pause must NOT have the pause subtracted.
        assert!((m.map(104.5).unwrap() - 4.5).abs() < 1e-9);
        // Delayed callback captured DURING the pause is dropped.
        assert!(m.map(107.0).is_none());
        // Callback AFTER the pause has the 5 s pause removed.
        assert!((m.map(112.0).unwrap() - 7.0).abs() < 1e-9);
    }
}
