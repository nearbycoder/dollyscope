//! Playback for the editor: the audio mix plays through the default output device via a
//! lock-free SPSC ring buffer, and its consumed sample count (smoothly interpolated between audio
//! callbacks) drives the video clock. Without an output device it falls back to the wall clock.

use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use media::audio::{MIX_CHANNELS, MIX_RATE};

use crate::{Mixer, OpenProject};

/// Power-of-two capacity in `f32` samples (32,768 stereo frames ≈ 682 ms at 48 kHz).
const RING_CAP: usize = 65_536;
const RING_MASK: usize = RING_CAP - 1;
const FEED_CHUNK_FRAMES: usize = 2048;

/// Lock-free single-producer / single-consumer ring buffer for realtime audio output.
struct SpscRing {
    buf: Box<[UnsafeCell<f32>]>,
    read: AtomicUsize,
    write: AtomicUsize,
}

unsafe impl Sync for SpscRing {}
unsafe impl Send for SpscRing {}

impl SpscRing {
    fn new() -> Self {
        let buf: Vec<UnsafeCell<f32>> = (0..RING_CAP).map(|_| UnsafeCell::new(0.0)).collect();
        Self { buf: buf.into_boxed_slice(), read: AtomicUsize::new(0), write: AtomicUsize::new(0) }
    }

    #[inline]
    fn len(&self) -> usize {
        self.write.load(Ordering::Acquire).wrapping_sub(self.read.load(Ordering::Acquire))
    }

    #[inline]
    fn free(&self) -> usize {
        RING_CAP.saturating_sub(self.len())
    }

    /// Producer-only bulk push. Returns how many samples were written.
    fn push_slice(&self, src: &[f32]) -> usize {
        let w = self.write.load(Ordering::Relaxed);
        let r = self.read.load(Ordering::Acquire);
        let avail = RING_CAP.saturating_sub(w.wrapping_sub(r));
        let n = src.len().min(avail);
        for (i, &v) in src[..n].iter().enumerate() {
            unsafe { *self.buf[w.wrapping_add(i) & RING_MASK].get() = v };
        }
        self.write.store(w.wrapping_add(n), Ordering::Release);
        n
    }

    /// Consumer-only stereo frame pop. Returns `None` on underrun.
    #[inline]
    fn pop_stereo(&self) -> Option<[f32; 2]> {
        let r = self.read.load(Ordering::Relaxed);
        let w = self.write.load(Ordering::Acquire);
        if w.wrapping_sub(r) < MIX_CHANNELS {
            return None;
        }
        let l = unsafe { *self.buf[r & RING_MASK].get() };
        let r_ch = unsafe { *self.buf[r.wrapping_add(1) & RING_MASK].get() };
        self.read.store(r.wrapping_add(MIX_CHANNELS), Ordering::Release);
        Some([l, r_ch])
    }
}

struct ClockSync {
    frames: AtomicU64,
    /// Nanoseconds since `Playback::started` when `frames` was last updated by an audio callback.
    last_cb_ns: AtomicU64,
    started: Instant,
}

impl ClockSync {
    fn new(started: Instant) -> Self {
        Self { frames: AtomicU64::new(0), last_cb_ns: AtomicU64::new(0), started }
    }

    #[inline]
    fn record(&self, consumed: u64) {
        if consumed > 0 {
            self.frames.fetch_add(consumed, Ordering::Relaxed);
        }
        let ns = self.started.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        self.last_cb_ns.store(ns, Ordering::Release);
    }
}

struct AudioPump {
    ring: Arc<SpscRing>,
    clock: Arc<ClockSync>,
    dev_channels: usize,
    exact_rate: bool,
    step: f64,
    phase: f64,
    prev: [f32; MIX_CHANNELS],
    next: [f32; MIX_CHANNELS],
    primed: bool,
}

impl AudioPump {
    fn fill<T: cpal::SizedSample + cpal::FromSample<f32>>(&mut self, out: &mut [T]) {
        let mut consumed = 0u64;
        if self.exact_rate {
            for frame in out.chunks_mut(self.dev_channels) {
                let sample = match self.ring.pop_stereo() {
                    Some(s) => {
                        consumed += 1;
                        s
                    }
                    None => [0.0; MIX_CHANNELS],
                };
                write_frame(frame, self.dev_channels, sample[0], sample[1]);
            }
        } else {
            if !self.primed
                && let Some(s) = self.ring.pop_stereo()
            {
                self.next = s;
                self.prev = s;
                consumed += 1;
                self.primed = true;
            }
            for frame in out.chunks_mut(self.dev_channels) {
                self.phase += self.step;
                while self.phase >= 1.0 {
                    self.phase -= 1.0;
                    self.prev = self.next;
                    match self.ring.pop_stereo() {
                        Some(s) => {
                            self.next = s;
                            consumed += 1;
                        }
                        None => {
                            self.next = [0.0; MIX_CHANNELS];
                        }
                    }
                }
                let f = self.phase as f32;
                let l = self.prev[0] + (self.next[0] - self.prev[0]) * f;
                let r = self.prev[1] + (self.next[1] - self.prev[1]) * f;
                write_frame(frame, self.dev_channels, l, r);
            }
        }
        self.clock.record(consumed);
    }
}

#[inline]
fn write_frame<T: cpal::SizedSample + cpal::FromSample<f32>>(frame: &mut [T], dev_channels: usize, l: f32, r: f32) {
    if dev_channels == 1 {
        frame[0] = T::from_sample((l + r) * 0.5);
    } else {
        if let Some(s) = frame.get_mut(0) {
            *s = T::from_sample(l);
        }
        if let Some(s) = frame.get_mut(1) {
            *s = T::from_sample(r);
        }
        for s in frame.iter_mut().skip(2) {
            *s = T::from_sample(0.0f32);
        }
    }
}

fn build_output_stream(dev: &cpal::Device, cfg: cpal::SupportedStreamConfig, mut pump: AudioPump) -> Option<cpal::Stream> {
    let err_fn = |e| log::warn!("playback: {e}");
    let sample_format = cfg.sample_format();
    let stream_cfg: cpal::StreamConfig = cfg.config();
    match sample_format {
        cpal::SampleFormat::F32 => dev.build_output_stream(stream_cfg, move |out: &mut [f32], _| pump.fill(out), err_fn, None).ok(),
        cpal::SampleFormat::I16 => dev.build_output_stream(stream_cfg, move |out: &mut [i16], _| pump.fill(out), err_fn, None).ok(),
        cpal::SampleFormat::U16 => dev.build_output_stream(stream_cfg, move |out: &mut [u16], _| pump.fill(out), err_fn, None).ok(),
        _ => dev.build_output_stream(stream_cfg, move |out: &mut [f32], _| pump.fill(out), err_fn, None).ok(),
    }
}

pub struct Playback {
    start_t: f64,
    end_t: f64,
    clock: Arc<ClockSync>,
    rate: u32,
    started: Instant,
    stream: Option<cpal::Stream>,
    feeder: Option<std::thread::JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl Playback {
    /// Starts playing the project's mix from output time `t`.
    pub fn start(op: &OpenProject, t: f64, end: f64) -> Self {
        let started = Instant::now();
        let clock = Arc::new(ClockSync::new(started));
        let stop = Arc::new(AtomicBool::new(false));
        let mut pb = Self { start_t: t, end_t: end, clock: clock.clone(), rate: MIX_RATE, started, stream: None, feeder: None, stop: stop.clone() };
        let mut mixer = Mixer::new(op);
        if mixer.is_silent() {
            return pb;
        }
        let host = cpal::default_host();
        let Some(dev) = host.default_output_device() else { return pb };
        let Ok(cfg) = dev.default_output_config() else { return pb };
        let dev_rate = cfg.sample_rate();
        let dev_channels = (cfg.channels() as usize).max(1);
        let ring = Arc::new(SpscRing::new());

        // Pre-prime 2 chunks (~85 ms) before starting the hardware stream so callback #0 plays
        // real audio immediately with zero startup A/V offset.
        let mut buf = vec![0f32; FEED_CHUNK_FRAMES * MIX_CHANNELS];
        let mut fed_frames: u64 = 0;
        for _ in 0..2 {
            let cur_t = t + fed_frames as f64 / MIX_RATE as f64;
            if cur_t >= end {
                break;
            }
            mixer.render(cur_t, &mut buf);
            ring.push_slice(&buf);
            fed_frames += FEED_CHUNK_FRAMES as u64;
        }

        let (ring2, stop2) = (ring.clone(), stop.clone());
        let feeder = std::thread::Builder::new()
            .name("dollyscope-audio-feed".into())
            .spawn(move || {
                let mut cur_buf = buf;
                while !stop2.load(Ordering::Relaxed) {
                    let cur_t = t + fed_frames as f64 / MIX_RATE as f64;
                    if cur_t >= end {
                        break;
                    }
                    if ring2.free() < FEED_CHUNK_FRAMES * MIX_CHANNELS {
                        std::thread::park_timeout(Duration::from_millis(10));
                        continue;
                    }
                    mixer.render(cur_t, &mut cur_buf);
                    let mut pushed = 0;
                    while pushed < cur_buf.len() && !stop2.load(Ordering::Relaxed) {
                        let n = ring2.push_slice(&cur_buf[pushed..]);
                        if n == 0 {
                            std::thread::park_timeout(Duration::from_millis(5));
                        } else {
                            pushed += n;
                        }
                    }
                    fed_frames += FEED_CHUNK_FRAMES as u64;
                }
            })
            .ok();

        let pump = AudioPump {
            ring,
            clock: clock.clone(),
            dev_channels,
            exact_rate: dev_rate == MIX_RATE,
            step: MIX_RATE as f64 / dev_rate as f64,
            phase: 0.0,
            prev: [0.0; MIX_CHANNELS],
            next: [0.0; MIX_CHANNELS],
            primed: false,
        };
        if let Some(s) = build_output_stream(&dev, cfg, pump)
            && s.play().is_ok()
        {
            pb.stream = Some(s);
            pb.feeder = feeder;
            pb.started = Instant::now();
        } else {
            stop.store(true, Ordering::Relaxed);
            if let Some(f) = feeder {
                f.thread().unpark();
                let _ = f.join();
            }
        }
        pb
    }

    /// Current output time, smoothly interpolated between hardware audio callbacks.
    pub fn now(&self) -> f64 {
        let t = if self.stream.is_some() {
            let frames = self.clock.frames.load(Ordering::Relaxed);
            let base = self.start_t + frames as f64 / self.rate as f64;
            let last_ns = self.clock.last_cb_ns.load(Ordering::Acquire);
            let interp = if last_ns > 0 && frames > 0 {
                let now_ns = self.clock.started.elapsed().as_nanos().min(u64::MAX as u128) as u64;
                let dt = now_ns.saturating_sub(last_ns) as f64 * 1e-9;
                // Cap sub-callback interpolation to ~40 ms so an underrun cannot drift ahead.
                dt.min(0.04)
            } else {
                0.0
            };
            base + interp
        } else {
            self.start_t + self.started.elapsed().as_secs_f64()
        };
        t.min(self.end_t)
    }

    pub fn finished(&self) -> bool {
        self.now() >= self.end_t - 1e-3
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        drop(self.stream.take());
        if let Some(f) = self.feeder.take() {
            f.thread().unpark();
            let _ = f.join();
        }
    }
}
