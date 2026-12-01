//! Playback for the editor: the audio mix plays through the default output device and its sample
//! count is the clock the video follows. Without an output device it falls back to the wall clock.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use media::audio::{MIX_CHANNELS, MIX_RATE};

use crate::{Mixer, OpenProject};

pub struct Playback {
    start_t: f64,
    end_t: f64,
    frames: Arc<AtomicU64>,
    rate: u32,
    started: std::time::Instant,
    stream: Option<cpal::Stream>,
    feeder: Option<std::thread::JoinHandle<()>>,
    stop: Arc<AtomicBool>,
}

impl Playback {
    /// Starts playing the project's mix from output time `t`.
    pub fn start(op: &OpenProject, t: f64, end: f64) -> Self {
        let frames = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let mut pb = Self {
            start_t: t,
            end_t: end,
            frames: frames.clone(),
            rate: MIX_RATE,
            started: std::time::Instant::now(),
            stream: None,
            feeder: None,
            stop: stop.clone(),
        };
        let mut mixer = Mixer::new(op);
        if mixer.is_silent() {
            return pb;
        }
        let host = cpal::default_host();
        let Some(dev) = host.default_output_device() else { return pb };
        let Ok(cfg) = dev.default_output_config() else { return pb };
        let rate = cfg.sample_rate();
        let dev_channels = cfg.channels() as usize;
        // A ring of mixed audio, filled ahead by a feeder thread.
        let ring = Arc::new(parking_lot::Mutex::new(std::collections::VecDeque::<f32>::with_capacity(MIX_RATE as usize)));
        let (ring2, stop2) = (ring.clone(), stop.clone());
        let feeder = std::thread::spawn(move || {
            let mut t = t;
            let chunk = 2048usize;
            let mut buf = vec![0f32; chunk * MIX_CHANNELS];
            while !stop2.load(Ordering::Relaxed) && t < end {
                if ring2.lock().len() > MIX_RATE as usize / 2 * MIX_CHANNELS {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                }
                mixer.render(t, &mut buf);
                ring2.lock().extend(buf.iter().copied());
                t += chunk as f64 / MIX_RATE as f64;
            }
        });
        // Resample 48 kHz → device rate by stepping (devices are almost always 48 or 44.1 kHz).
        let step = MIX_RATE as f64 / rate as f64;
        let mut phase = 0.0f64;
        let mut cur = [0f32; MIX_CHANNELS];
        let frames2 = frames.clone();
        let stream_cfg: cpal::StreamConfig = cfg.config();
        let stream = dev.build_output_stream(
            stream_cfg,
            move |out: &mut [f32], _: &cpal::OutputCallbackInfo| {
                let mut ring = ring.lock();
                for frame in out.chunks_mut(dev_channels) {
                    phase += step;
                    while phase >= 1.0 {
                        phase -= 1.0;
                        if ring.len() >= MIX_CHANNELS {
                            cur[0] = ring.pop_front().unwrap_or(0.0);
                            cur[1] = ring.pop_front().unwrap_or(0.0);
                        } else {
                            cur = [0.0; MIX_CHANNELS];
                        }
                        frames2.fetch_add(1, Ordering::Relaxed);
                    }
                    for (c, s) in frame.iter_mut().enumerate() {
                        *s = cur[c.min(MIX_CHANNELS - 1)];
                    }
                }
            },
            |e| log::warn!("playback: {e}"),
            None,
        );
        if let Ok(s) = stream
            && s.play().is_ok()
        {
            pb.stream = Some(s);
            pb.feeder = Some(feeder);
            pb.started = std::time::Instant::now();
        } else {
            stop.store(true, Ordering::Relaxed);
            let _ = feeder.join();
        }
        pb
    }

    /// Current output time.
    pub fn now(&self) -> f64 {
        let t = if self.stream.is_some() {
            // Audio clock: mixed frames consumed by the device.
            self.start_t + self.frames.load(Ordering::Relaxed) as f64 / self.rate as f64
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
            let _ = f.join();
        }
    }
}
