//! Microphone capture with cpal, and system audio where the screen capture doesn't deliver it
//! (Windows: WASAPI loopback through cpal; Linux: the default output's PipeWire monitor), written
//! to WAV on a worker thread.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, bounded};

use crate::input::TimeMap;
use crate::{CaptureError, Result, clock};

/// Names of input devices (for the recording panel's microphone picker).
pub fn input_devices() -> Vec<String> {
    let host = cpal::default_host();
    let mut names: Vec<String> = host.input_devices().map(|it| it.filter_map(|d| device_name(&d)).collect()).unwrap_or_default();
    names.dedup();
    names
}

fn device_name(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|x| x.name().to_string())
}

pub fn default_input_name() -> Option<String> {
    cpal::default_host().default_input_device().and_then(|d| device_name(&d))
}

pub(crate) enum Msg {
    Samples(Vec<f32>, f64),
}

/// A running audio capture writing `path`.
pub struct AudioCapture {
    stream: Option<cpal::Stream>,
    /// System audio on Linux (stops when dropped).
    #[cfg(all(target_os = "linux", feature = "pipewire"))]
    monitor: Option<crate::linux::system_audio::SystemAudio>,
    tx: Option<Sender<Msg>>,
    writer: Option<std::thread::JoinHandle<Result<(u64, f64)>>>,
    pub path: PathBuf,
    pub sample_rate: u32,
    pub channels: u16,
    pub device: String,
    level: Arc<AtomicU32>,
}

impl AudioCapture {
    /// Starts capturing from the named input device (None = default). With `loopback`, opens the
    /// default *output* device for loopback recording (Windows WASAPI) instead.
    pub fn start(device: Option<&str>, loopback: bool, path: &Path, time: Arc<TimeMap>) -> Result<Self> {
        if loopback && cfg!(target_os = "linux") {
            // ALSA has no loopback: its default device would record the microphone instead.
            return Err(CaptureError::Unavailable("system audio needs PipeWire on Linux; an ALSA device would record the microphone".into()));
        }
        let host = cpal::default_host();
        let dev = if loopback {
            host.default_output_device()
        } else {
            match device.filter(|d| !d.is_empty()) {
                Some(name) => {
                    host.input_devices().ok().and_then(|mut it| it.find(|d| device_name(d).as_deref() == Some(name))).or_else(|| host.default_input_device())
                }
                None => host.default_input_device(),
            }
        }
        .ok_or_else(|| CaptureError::Unavailable("no audio device".into()))?;
        let name = device_name(&dev).unwrap_or_else(|| "Microphone".into());
        let config =
            if loopback { dev.default_output_config() } else { dev.default_input_config() }.map_err(|e| CaptureError::Unavailable(format!("{name}: {e}")))?;
        let sample_rate = config.sample_rate();
        let channels = config.channels().clamp(1, 2);
        let device_channels = config.channels() as usize;
        let (tx, rx): (Sender<Msg>, Receiver<Msg>) = bounded(256);
        let (pool_tx, pool_rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = bounded(32);
        // Pre-warm the buffer pool before starting the real-time audio callback so startup never
        // allocates on the audio thread.
        for _ in 0..16 {
            let _ = pool_tx.try_send(Vec::with_capacity(2048 * channels as usize));
        }
        let level = Arc::new(AtomicU32::new(0));
        let lvl = level.clone();

        let stream_cfg: cpal::StreamConfig = config.into();
        let tx2 = tx.clone();
        let pool_tx_cb = pool_tx.clone();
        let err_fn = |e: cpal::Error| log::warn!("audio stream error: {e}");
        let push_converted = move |len: usize, get: &dyn Fn(usize) -> f32| {
            let now = clock::now();
            let dev_ch = device_channels.max(1);
            let frames = len / dev_ch;
            let need = frames * channels as usize;
            let mut out = pool_rx.try_recv().unwrap_or_else(|_| Vec::with_capacity(need));
            out.clear();
            out.reserve(need);
            let mut peak = 0f32;
            const SQRT_HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
            for f in 0..frames {
                let base = f * dev_ch;
                if channels == 1 {
                    let mut sum = 0.0f32;
                    for c in 0..dev_ch {
                        sum += get(base + c);
                    }
                    let s = sum / dev_ch as f32;
                    peak = peak.max(s.abs());
                    out.push(s);
                } else if dev_ch == 2 {
                    let (l, r) = (get(base), get(base + 1));
                    peak = peak.max(l.abs()).max(r.abs());
                    out.push(l);
                    out.push(r);
                } else if dev_ch == 1 {
                    let s = get(base);
                    peak = peak.max(s.abs());
                    out.push(s);
                    out.push(s);
                } else {
                    // ITU-R BS.775 stereo downmix for 3+/5.1/7.1 sources so Center dialogue and
                    // surround channels aren't dropped.
                    let c = get(base + 2) * SQRT_HALF;
                    let mut l = get(base) + c;
                    let mut r = get(base + 1) + c;
                    if dev_ch >= 6 {
                        l += get(base + 4) * SQRT_HALF;
                        r += get(base + 5) * SQRT_HALF;
                    }
                    if dev_ch >= 8 {
                        l += get(base + 6) * SQRT_HALF;
                        r += get(base + 7) * SQRT_HALF;
                    }
                    l = l.clamp(-1.0, 1.0);
                    r = r.clamp(-1.0, 1.0);
                    peak = peak.max(l.abs()).max(r.abs());
                    out.push(l);
                    out.push(r);
                }
            }
            lvl.store(peak.to_bits(), Ordering::Relaxed);
            // The first sample in this buffer was captured `frames / rate` seconds ago.
            let first = now - frames as f64 / sample_rate as f64;
            if let Err(e) = tx2.try_send(Msg::Samples(out, first)) {
                let Msg::Samples(b, _) = e.into_inner();
                let _ = pool_tx_cb.try_send(b);
            }
        };
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => dev.build_input_stream(stream_cfg, move |d: &[f32], _: &_| push_converted(d.len(), &|i| d[i]), err_fn, None),
            cpal::SampleFormat::I16 => {
                dev.build_input_stream(stream_cfg, move |d: &[i16], _: &_| push_converted(d.len(), &|i| d[i] as f32 * (1.0 / 32768.0)), err_fn, None)
            }
            cpal::SampleFormat::I32 => {
                dev.build_input_stream(stream_cfg, move |d: &[i32], _: &_| push_converted(d.len(), &|i| d[i] as f32 * (1.0 / 2147483648.0)), err_fn, None)
            }
            other => return Err(CaptureError::Unavailable(format!("{name}: unsupported sample format {other:?}"))),
        }
        .map_err(|e| CaptureError::Unavailable(format!("{name}: {e}")))?;
        stream.play().map_err(|e| CaptureError::Unavailable(format!("{name}: {e}")))?;

        let out_path = path.to_path_buf();
        let writer = std::thread::Builder::new()
            .name("dollyscope-audio".into())
            .spawn(move || write_loop(rx, Some(pool_tx), &out_path, sample_rate, channels, time))
            .map_err(CaptureError::Io)?;
        Ok(Self {
            stream: Some(stream),
            #[cfg(all(target_os = "linux", feature = "pipewire"))]
            monitor: None,
            tx: Some(tx),
            writer: Some(writer),
            path: path.to_path_buf(),
            sample_rate,
            channels,
            device: name,
            level,
        })
    }

    /// Starts capturing what the computer plays (system audio): a WASAPI loopback of the default
    /// output.
    #[cfg(target_os = "windows")]
    pub(crate) fn start_system(path: &Path, time: Arc<TimeMap>) -> Result<Self> {
        Self::start(None, true, path, time)
    }

    /// Starts capturing what the computer plays (system audio): the default output's monitor
    /// through PipeWire, on X11 and Wayland alike. Never an input device.
    #[cfg(all(target_os = "linux", feature = "pipewire"))]
    pub(crate) fn start_system(path: &Path, time: Arc<TimeMap>) -> Result<Self> {
        let (tx, rx): (Sender<Msg>, Receiver<Msg>) = bounded(256);
        let (pool_tx, pool_rx): (Sender<Vec<f32>>, Receiver<Vec<f32>>) = bounded(32);
        for _ in 0..16 {
            let _ = pool_tx.try_send(Vec::with_capacity(4096));
        }
        let level = Arc::new(AtomicU32::new(0));
        let (lvl, tx2, pool_tx_cb) = (level.clone(), tx.clone(), pool_tx.clone());
        let monitor = crate::linux::system_audio::SystemAudio::start(
            pool_rx,
            Box::new(move |samples: Vec<f32>, first: f64, peak: f32| {
                lvl.store(peak.to_bits(), Ordering::Relaxed);
                if let Err(e) = tx2.try_send(Msg::Samples(samples, first)) {
                    let Msg::Samples(b, _) = e.into_inner();
                    let _ = pool_tx_cb.try_send(b);
                }
            }),
        )?;
        let (sample_rate, channels) = (monitor.rate, monitor.channels);
        let out_path = path.to_path_buf();
        let writer = std::thread::Builder::new()
            .name("dollyscope-audio".into())
            .spawn(move || write_loop(rx, Some(pool_tx), &out_path, sample_rate, channels, time))
            .map_err(CaptureError::Io)?;
        Ok(Self {
            stream: None,
            monitor: Some(monitor),
            tx: Some(tx),
            writer: Some(writer),
            path: path.to_path_buf(),
            sample_rate,
            channels,
            device: "System audio".into(),
            level,
        })
    }

    /// System audio without a way to capture it here: on Linux it needs the `pipewire` feature
    /// (never an input device instead); on macOS it comes with the screen capture.
    #[cfg(not(any(target_os = "windows", all(target_os = "linux", feature = "pipewire"))))]
    pub(crate) fn start_system(_path: &Path, _time: Arc<TimeMap>) -> Result<Self> {
        Err(CaptureError::Unavailable(if cfg!(target_os = "linux") {
            "system audio needs PipeWire, and this build was made without it (the `pipewire` feature)".into()
        } else {
            "system audio comes with the screen capture on this platform".into()
        }))
    }

    /// Peak level of the latest buffer (0–1).
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    fn stop_inner(&mut self) -> Option<std::thread::JoinHandle<Result<(u64, f64)>>> {
        drop(self.stream.take());
        // Joins the PipeWire thread, which drops its sender.
        #[cfg(all(target_os = "linux", feature = "pipewire"))]
        drop(self.monitor.take());
        drop(self.tx.take());
        self.writer.take()
    }

    /// Stops and returns (frames written, start offset in recording seconds).
    pub fn finish(mut self) -> Result<(u64, f64)> {
        match self.stop_inner() {
            Some(w) => w.join().map_err(|_| CaptureError::Failed("audio writer panicked".into()))?,
            None => Ok((0, 0.0)),
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        if let Some(w) = self.stop_inner() {
            let _ = w.join();
        }
    }
}

/// Writes incoming buffers to a WAV, aligning the first buffer to recording time and filling
/// gaps (pauses are skipped; dropouts become silence) so the file stays in sync with the video.
pub(crate) fn write_loop(rx: Receiver<Msg>, pool: Option<Sender<Vec<f32>>>, path: &Path, rate: u32, channels: u16, time: Arc<TimeMap>) -> Result<(u64, f64)> {
    let mut sink: Option<media::audio::WavSink> = None;
    let mut start_offset = 0.0;
    let mut written: u64 = 0;
    let ch = channels.max(1) as usize;
    let drift_thresh = (rate as i64) / 20;
    for Msg::Samples(samples, first) in rx {
        let Some(t) = time.map(first) else {
            if let Some(p) = &pool {
                let _ = p.try_send(samples);
            }
            continue;
        };
        let frames = samples.len() / ch;
        let s = match sink.as_mut() {
            Some(s) => s,
            None => {
                start_offset = t;
                sink = Some(media::audio::WavSink::create(path, rate, channels)?);
                sink.as_mut().unwrap()
            }
        };
        // Where this buffer should start in the file vs. where the file currently ends.
        let expected = ((t - start_offset) * rate as f64).round() as i64;
        let gap = expected - written as i64;
        if gap > drift_thresh {
            s.write_silence(gap as usize)?;
            written += gap as u64;
            s.write(&samples[..frames * ch])?;
            written += frames as u64;
        } else if gap < -drift_thresh {
            let skip = (-gap) as usize;
            if skip < frames {
                s.write(&samples[skip * ch..frames * ch])?;
                written += (frames - skip) as u64;
            }
        } else {
            s.write(&samples[..frames * ch])?;
            written += frames as u64;
        }
        if let Some(p) = &pool {
            let _ = p.try_send(samples);
        }
    }
    if let Some(s) = sink {
        s.finish()?;
    }
    Ok((written, start_offset))
}

pub(crate) fn sender_for(
    path: &Path,
    rate: u32,
    channels: u16,
    time: Arc<TimeMap>,
) -> Result<(SystemAudioWriter, std::thread::JoinHandle<Result<(u64, f64)>>)> {
    let (tx, rx) = bounded(512);
    let (pool_tx, pool_rx) = bounded(32);
    for _ in 0..16 {
        let _ = pool_tx.try_send(Vec::with_capacity(2048 * channels.max(1) as usize));
    }
    let p = path.to_path_buf();
    let pool_writer = pool_tx.clone();
    let handle = std::thread::Builder::new()
        .name("dollyscope-system-audio".into())
        .spawn(move || write_loop(rx, Some(pool_writer), &p, rate, channels, time))
        .map_err(CaptureError::Io)?;
    Ok((SystemAudioWriter { tx, pool_tx, pool_rx }, handle))
}

/// Feeds system audio that arrives from the screen capture (macOS ScreenCaptureKit) into a WAV.
#[derive(Clone)]
pub struct SystemAudioWriter {
    tx: Sender<Msg>,
    pool_tx: Sender<Vec<f32>>,
    pool_rx: Receiver<Vec<f32>>,
}

impl SystemAudioWriter {
    pub fn push_slice(&self, samples: &[f32], time: f64) {
        let mut buf = self.pool_rx.try_recv().unwrap_or_else(|_| Vec::with_capacity(samples.len()));
        buf.clear();
        buf.extend_from_slice(samples);
        if let Err(e) = self.tx.try_send(Msg::Samples(buf, time)) {
            let Msg::Samples(b, _) = e.into_inner();
            let _ = self.pool_tx.try_send(b);
        }
    }
}
