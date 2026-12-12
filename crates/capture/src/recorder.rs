//! One recording session: screen → encoder thread, microphone and system audio → WAVs, pointer
//! and keys → input log, then a finished project folder.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender, bounded};
use media::encode::{Codec, Frame as EncFrame, Mp4Writer, VideoConfig, WriterOptions};
use model::{AudioTrackMeta, InputLog, KeyDetail, Project, ProjectDir, RecordingMeta, VideoTrackMeta};

use crate::activity::ActivityAnalyzer;
use crate::input::{InputTracker, TimeMap};
use crate::mic::{AudioCapture, SystemAudioWriter};
use crate::{CaptureError, Frame, FrameData, Result, ScreenStream, Sink, StreamConfig, Target, clock};

#[derive(Debug, Clone)]
pub struct RecordingRequest {
    pub target: Target,
    pub fps: u32,
    pub max_long_side: u32,
    /// Microphone device name (`Some("")` = default device; None = no microphone).
    pub mic: Option<String>,
    pub system_audio: bool,
    /// Camera name (`Some("")` = the first camera; None = no camera).
    pub camera: Option<String>,
    pub key_detail: KeyDetail,
    /// The codec wanted. Without an OS/GPU encoder for it the recording falls back to OpenH264
    /// (when installed, up to 1440p30) or Motion JPEG; see [`media::encode::recording_codec`].
    pub codec: Codec,
    pub dir: ProjectDir,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct RecorderStatus {
    pub elapsed: f64,
    pub paused: bool,
    pub frames: u64,
    pub dropped: u64,
    pub mic_level: f32,
    pub encoder: String,
    pub errors: Vec<String>,
}

enum Msg {
    Frame { t: f64, w: u32, h: u32, nv12: bool, data: Vec<u8>, stride: usize, uv_offset: usize, uv_stride: usize },
    End(f64),
}

struct RecSink {
    time: Arc<TimeMap>,
    tx: Mutex<Option<Sender<Msg>>>,
    pool: Arc<Mutex<Vec<Vec<u8>>>>,
    frames: AtomicU64,
    dropped: AtomicU64,
    system: Mutex<Option<(SystemAudioWriter, JoinHandle<Result<(u64, f64)>>, u32, u16)>>,
    system_path: PathBuf,
    errors: Mutex<Vec<String>>,
    input: Mutex<Option<Arc<InputTracker>>>,
}

const MAX_FRAME_POOL: usize = 8;

fn recycle_frame_buf(pool: &Mutex<Vec<Vec<u8>>>, buf: Vec<u8>) {
    let mut p = pool.lock().unwrap();
    if p.len() < MAX_FRAME_POOL {
        p.push(buf);
    }
}

impl Sink for RecSink {
    fn frame(&self, f: Frame<'_>) {
        let Some(t) = self.time.map(f.time) else { return };
        let tx = self.tx.lock().unwrap().clone();
        let Some(tx) = tx else { return };
        let mut buf = self.pool.lock().unwrap().pop().unwrap_or_default();
        buf.clear();
        let msg = match f.data {
            FrameData::Nv12 { y, y_stride, uv, uv_stride } => {
                // Pack tightly: the encoder copies rows anyway and this keeps buffers reusable.
                let (w, h) = (f.width as usize, f.height as usize);
                let y_bytes = w * h;
                let uv_bytes = w * (h / 2);
                buf.reserve(y_bytes + uv_bytes);
                if y_stride == w {
                    buf.extend_from_slice(&y[..y_bytes]);
                } else {
                    for r in 0..h {
                        buf.extend_from_slice(&y[r * y_stride..r * y_stride + w]);
                    }
                }
                let uv_offset = buf.len();
                if uv_stride == w {
                    buf.extend_from_slice(&uv[..uv_bytes]);
                } else {
                    for r in 0..h / 2 {
                        buf.extend_from_slice(&uv[r * uv_stride..r * uv_stride + w]);
                    }
                }
                Msg::Frame { t, w: f.width, h: f.height, nv12: true, data: buf, stride: w, uv_offset, uv_stride: w }
            }
            FrameData::Bgra { data, stride } => {
                let (w, h) = (f.width as usize, f.height as usize);
                let row = w * 4;
                buf.reserve(row * h);
                if stride == row {
                    buf.extend_from_slice(&data[..row * h]);
                } else {
                    for r in 0..h {
                        buf.extend_from_slice(&data[r * stride..r * stride + row]);
                    }
                }
                Msg::Frame { t, w: f.width, h: f.height, nv12: false, data: buf, stride: row, uv_offset: 0, uv_stride: 0 }
            }
        };
        match tx.try_send(msg) {
            Ok(()) => {
                self.frames.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                if let Msg::Frame { data, .. } = e.into_inner() {
                    recycle_frame_buf(&self.pool, data);
                }
            }
        }
    }

    fn system_audio(&self, samples: &[f32], channels: u16, rate: u32, time: f64) {
        let mut sys = self.system.lock().unwrap();
        if sys.is_none() {
            match crate::mic::sender_for(&self.system_path, rate, channels, self.time.clone()) {
                Ok((w, h)) => *sys = Some((w, h, rate, channels)),
                Err(e) => {
                    self.errors.lock().unwrap().push(format!("system audio: {e}"));
                    return;
                }
            }
        }
        if let Some((w, ..)) = sys.as_ref() {
            w.push(samples.to_vec(), time);
        }
    }

    fn cursor(&self, time: f64, x: f32, y: f32) {
        if let Some(t) = self.time.map(time)
            && let Some(input) = self.input.lock().unwrap().as_ref()
        {
            input.push_cursor(t, x, y);
        }
    }

    fn error(&self, message: String) {
        log::warn!("capture: {message}");
        self.errors.lock().unwrap().push(message);
    }
}

struct EncoderResult {
    frames: u64,
    activity: Vec<model::ActivityRegion>,
    /// What the recording metadata stores, e.g. `mjpeg (mjpeg)`.
    codec: String,
}

fn encoder_loop(rx: Receiver<Msg>, pool: Arc<Mutex<Vec<Vec<u8>>>>, path: PathBuf, cfg: VideoConfig, encoder_name: Arc<Mutex<String>>) -> Result<EncoderResult> {
    let mut writer = Mp4Writer::create(&path, &cfg, None, WriterOptions { fragmented: true })?;
    *encoder_name.lock().unwrap() = writer.encoder_name().to_string();
    let mut analyzer = ActivityAnalyzer::new(cfg.width, cfg.height, 0.15);
    let mut last: Option<(Vec<u8>, bool, usize, usize, usize)> = None;
    let mut last_t = -1.0;
    for msg in rx {
        match msg {
            Msg::Frame { t, w, h, nv12, data, stride, uv_offset, uv_stride } => {
                if w != cfg.width || h != cfg.height {
                    // A window was resized mid-recording: the capture keeps its size, so frames
                    // of another size are dropped rather than corrupting the stream.
                    recycle_frame_buf(&pool, data);
                    continue;
                }
                if nv12 {
                    writer.write_video(t, EncFrame::Nv12 { y: &data[..uv_offset], y_stride: stride, uv: &data[uv_offset..], uv_stride })?;
                    if analyzer.wants(t) {
                        analyzer.feed_luma(t, &data[..uv_offset], stride);
                    }
                } else {
                    writer.write_video(t, EncFrame::Bgra { data: &data, stride })?;
                    if analyzer.wants(t) {
                        analyzer.feed_bgra(t, &data, stride);
                    }
                }
                last_t = t;
                if let Some((old, ..)) = last.replace((data, nv12, stride, uv_offset, uv_stride)) {
                    recycle_frame_buf(&pool, old);
                }
            }
            Msg::End(t) => {
                // Repeat the last picture at the stop time so the video lasts as long as the
                // recording (screen capture only delivers frames when something changes).
                if let Some((data, nv12, stride, uv_offset, uv_stride)) = &last
                    && t > last_t + 0.02
                {
                    let f = if *nv12 {
                        EncFrame::Nv12 { y: &data[..*uv_offset], y_stride: *stride, uv: &data[*uv_offset..], uv_stride: *uv_stride }
                    } else {
                        EncFrame::Bgra { data, stride: *stride }
                    };
                    writer.write_video(t, f)?;
                }
                break;
            }
        }
    }
    let frames = writer.frames_written();
    let codec = writer.codec_description();
    writer.finish()?;
    Ok(EncoderResult { frames, activity: analyzer.regions, codec })
}

pub struct Recorder {
    req: RecordingRequest,
    time: Arc<TimeMap>,
    sink: Arc<RecSink>,
    stream: Option<Box<dyn ScreenStream>>,
    encoder: Option<JoinHandle<Result<EncoderResult>>>,
    encoder_name: Arc<Mutex<String>>,
    input: Option<Arc<InputTracker>>,
    mic: Option<AudioCapture>,
    loopback: Option<AudioCapture>,
    camera: Option<crate::camera::CameraCapture>,
    size: (u32, u32),
    /// The screen's codec, after any fallback.
    codec: Codec,
    display_scale: f64,
    created_at: String,
}

/// What a finished audio capture produced.
struct AudioResult {
    rate: u32,
    channels: u16,
    device: String,
    frames: u64,
    offset: f64,
}

const SCREEN_REC: &str = "screen.rec.mp4";
const SCREEN: &str = "screen.mp4";

impl Recorder {
    pub fn start(req: RecordingRequest) -> Result<Self> {
        media::init();
        let dir = req.dir.clone();
        std::fs::create_dir_all(dir.path())?;
        let t0 = clock::now();
        let time = Arc::new(TimeMap::new(t0));
        let (tx, rx) = bounded::<Msg>(6);
        let pool = Arc::new(Mutex::new(Vec::new()));
        // System audio: ScreenCaptureKit delivers it with the screen on macOS; elsewhere it's a
        // loopback capture of the default output.
        let native_system_audio = cfg!(target_os = "macos");
        let sink = Arc::new(RecSink {
            time: time.clone(),
            tx: Mutex::new(Some(tx)),
            pool: pool.clone(),
            frames: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            system: Mutex::new(None),
            system_path: dir.file("system.wav"),
            errors: Mutex::new(Vec::new()),
            input: Mutex::new(None),
        });
        let cfg =
            StreamConfig { target: req.target.clone(), fps: req.fps, max_long_side: req.max_long_side, system_audio: req.system_audio && native_system_audio };
        let stream = crate::start_screen(&cfg, sink.clone())?;
        // On Wayland, starting waits while the person picks what to share; start the clock now
        // so that wait isn't dead time at the head of the video.
        let started = clock::now();
        if started - t0 > 0.25 {
            time.rebase(started);
        }
        let (w, h) = stream.size();
        // No OS/GPU encoder: OpenH264 if the person installed it (and it can keep up), else
        // Motion JPEG.
        let codec = media::encode::recording_codec(req.codec, w, h, req.fps as f64);
        let vcfg = VideoConfig {
            width: w,
            height: h,
            fps: req.fps as f64,
            codec,
            bitrate: VideoConfig::bitrate_for(w, h, req.fps as f64, 1.0, true),
            keyint_secs: 1.0,
            realtime: true,
        };
        let encoder_name = Arc::new(Mutex::new(String::new()));
        let (path, en) = (dir.file(SCREEN_REC), encoder_name.clone());
        let encoder =
            std::thread::Builder::new().name("dollyscope-encoder".into()).spawn(move || encoder_loop(rx, pool, path, vcfg, en)).map_err(CaptureError::Io)?;

        // The stream's geometry can change (window capture follows the window), so the input
        // sampler reads it on every sample.
        let geo = stream.geometry();
        let clicks = stream.clicks_observable();
        let display_scale = stream.display_scale();
        let input = Arc::new(InputTracker::start(time.clone(), Arc::new(move || *geo.lock().unwrap()), req.key_detail, dir.file("cursors"), clicks));
        *sink.input.lock().unwrap() = Some(input.clone());

        let mic = match &req.mic {
            Some(name) => match AudioCapture::start(Some(name.as_str()), false, &dir.file("mic.wav"), time.clone()) {
                Ok(m) => Some(m),
                Err(e) => {
                    sink.error(format!("microphone: {e}"));
                    None
                }
            },
            None => None,
        };
        let loopback = if req.system_audio && !native_system_audio {
            match AudioCapture::start_system(&dir.file("system.wav"), time.clone()) {
                Ok(m) => Some(m),
                Err(e) => {
                    sink.error(format!("system audio: {e}"));
                    None
                }
            }
        } else {
            None
        };

        let camera = match &req.camera {
            Some(name) => match crate::camera::CameraCapture::start(Some(name.as_str()), &dir.file("camera.mp4"), time.clone()) {
                Ok(c) => Some(c),
                Err(e) => {
                    sink.error(format!("camera: {e}"));
                    None
                }
            },
            None => None,
        };
        Ok(Self {
            req,
            time,
            sink,
            stream: Some(stream),
            encoder: Some(encoder),
            encoder_name,
            input: Some(input),
            mic,
            loopback,
            camera,
            size: (w, h),
            codec,
            display_scale,
            created_at: RecordingMeta::now_rfc3339(),
        })
    }

    pub fn status(&self) -> RecorderStatus {
        RecorderStatus {
            elapsed: self.time.elapsed(),
            paused: self.time.is_paused(),
            frames: self.sink.frames.load(Ordering::Relaxed),
            dropped: self.sink.dropped.load(Ordering::Relaxed),
            mic_level: self.mic.as_ref().map_or(0.0, |m| m.level()),
            encoder: self.encoder_name.lock().unwrap().clone(),
            errors: self.sink.errors.lock().unwrap().clone(),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The screen's codec: the requested one, or the fallback this computer needs.
    pub fn codec(&self) -> Codec {
        self.codec
    }

    pub fn is_paused(&self) -> bool {
        self.time.is_paused()
    }

    pub fn pause(&self) {
        self.time.pause();
    }

    pub fn resume(&self) {
        self.time.resume();
    }

    /// Discards the recording and deletes its folder.
    pub fn cancel(mut self) {
        let dir = self.req.dir.clone();
        let _ = self.shutdown();
        let _ = std::fs::remove_dir_all(dir.path());
    }

    fn shutdown(&mut self) -> Result<(EncoderResult, InputLog, Option<AudioResult>, Option<AudioResult>, String, Option<(u64, f64, u32, u32, String)>)> {
        let end = self.time.elapsed();
        let mut describe = String::new();
        if let Some(s) = self.stream.take() {
            describe = serde_json::to_string(&s.describe()).unwrap_or_default();
            s.stop()?;
        }
        if let Some(tx) = self.sink.tx.lock().unwrap().take() {
            let _ = tx.send(Msg::End(end));
        }
        let enc = self
            .encoder
            .take()
            .ok_or_else(|| CaptureError::Failed("already stopped".into()))?
            .join()
            .map_err(|_| CaptureError::Failed("encoder thread panicked".into()))??;
        *self.sink.input.lock().unwrap() = None;
        let mut log = self.input.take().and_then(|i| Arc::try_unwrap(i).ok()).map(InputTracker::finish).unwrap_or_default();
        log.activity = enc.activity.clone();
        log.normalize();
        let finish = |c: AudioCapture| {
            let (rate, channels, device) = (c.sample_rate, c.channels, c.device.clone());
            c.finish().ok().map(|(frames, offset)| AudioResult { rate, channels, device, frames, offset })
        };
        let mic = self.mic.take().and_then(finish);
        let system = if let Some(lb) = self.loopback.take() {
            finish(lb)
        } else if let Some((w, h, rate, channels)) = self.sink.system.lock().unwrap().take() {
            drop(w);
            h.join().ok().and_then(|r| r.ok()).map(|(frames, offset)| AudioResult { rate, channels, device: "System audio".into(), frames, offset })
        } else {
            None
        };
        let camera = self
            .camera
            .take()
            .and_then(|c| {
                let codec = c.codec.clone();
                c.finish().ok().map(|(frames, offset, w, h)| (frames, offset, w, h, codec))
            })
            .filter(|c| c.0 > 0);
        Ok((enc, log, mic, system, describe, camera))
    }

    /// Stops and writes the finished project. Blocking (a second or two for long recordings).
    pub fn stop(mut self) -> Result<RecordingMeta> {
        let (enc, log, mic, system, describe, camera) = self.shutdown()?;
        let dir = self.req.dir.clone();
        if enc.frames == 0 {
            return Err(CaptureError::Failed("no frames were captured".into()));
        }
        media::encode::remux_to_mp4(&dir.file(SCREEN_REC), &dir.file(SCREEN))?;
        let _ = std::fs::remove_file(dir.file(SCREEN_REC));
        let info = media::decode::VideoDecoder::open(&dir.file(SCREEN))?.info();
        let duration = info.duration.max(0.1);
        let source: model::SourceKind = serde_json::from_str(&describe).unwrap_or(model::SourceKind::Display { name: "Screen".into() });
        let meta = RecordingMeta {
            version: model::RECORDING_VERSION,
            id: RecordingMeta::new_id(),
            created_at: self.created_at.clone(),
            app_version: env!("CARGO_PKG_VERSION").into(),
            platform: crate::platform_name().into(),
            source,
            screen: VideoTrackMeta {
                file: SCREEN.into(),
                width: self.size.0,
                height: self.size.1,
                fps: self.req.fps as f64,
                codec: enc.codec.clone(),
                start_offset: 0.0,
                duration,
                scale: self.display_scale,
            },
            camera: camera.map(|(frames, offset, w, h, codec)| VideoTrackMeta {
                file: "camera.mp4".into(),
                width: w,
                height: h,
                fps: 30.0,
                codec,
                start_offset: offset,
                duration: frames as f64 / 30.0,
                scale: 1.0,
            }),
            mic: mic.filter(|a| a.frames > 0).map(|a| AudioTrackMeta {
                file: "mic.wav".into(),
                sample_rate: a.rate,
                channels: a.channels,
                start_offset: a.offset,
                duration: a.frames as f64 / a.rate as f64,
                device: a.device,
            }),
            system_audio: system.filter(|a| a.frames > 0).map(|a| AudioTrackMeta {
                file: "system.wav".into(),
                sample_rate: a.rate,
                channels: a.channels,
                start_offset: a.offset,
                duration: a.frames as f64 / a.rate as f64,
                device: a.device,
            }),
            input: "input.json".into(),
            duration,
        };
        dir.save_input(&meta, &log)?;
        dir.save_recording(&meta)?;
        let mut project = Project { title: self.req.title.clone(), ..Project::default() };
        effects::regenerate_auto(&mut project.zoom, &log, meta.screen.width, meta.screen.height, duration);
        dir.save_project(&project)?;
        write_thumbnail(&dir, duration);
        Ok(meta)
    }
}

/// Saves a 640-px-wide thumbnail from the middle of the recording for the library grid.
pub fn write_thumbnail(dir: &ProjectDir, duration: f64) {
    let Ok((w, h, rgba)) = media::decode::thumbnail_rgba(&dir.file(SCREEN), duration * 0.5, 640, 400) else { return };
    let Ok(file) = std::fs::File::create(dir.thumbnail()) else { return };
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    if let Ok(mut wr) = enc.write_header() {
        let _ = wr.write_image_data(&rgba);
    }
}
