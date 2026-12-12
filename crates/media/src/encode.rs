//! MP4 writing: H.264/HEVC from the OS or GPU encoder (or Cisco's OpenH264 once the person has
//! downloaded it, see [`crate::openh264`]), Motion JPEG as the always-available recording
//! fallback, plus AAC audio.

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::OnceLock;

use ffmpeg_sys_next as sys;
use parking_lot::Mutex;

use crate::color::{self, Matrix, YuvMap, YuvSpace};
use crate::ff::packet::Mut as _;
use crate::{Context, MediaError, Result, ff, hw, init, openh264};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    Hevc,
    /// Motion JPEG: every frame a baseline JPEG, from FFmpeg's own royalty-free encoder. Always
    /// available, so recordings fall back to it on computers without an H.264 encoder; the files
    /// are several times larger. Exports never use it.
    Mjpeg,
}

impl Codec {
    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
            Codec::Mjpeg => "Motion JPEG",
        }
    }

    /// The short name recording metadata stores: `h264`, `hevc` or `mjpeg`.
    pub fn id(self) -> &'static str {
        match self {
            Codec::H264 => "h264",
            Codec::Hevc => "hevc",
            Codec::Mjpeg => "mjpeg",
        }
    }

    /// The codec an encoder (`h264_videotoolbox`, `openh264`, `mjpeg`, …) produces.
    pub fn of_encoder(name: &str) -> Codec {
        if name == "mjpeg" {
            Codec::Mjpeg
        } else if name.starts_with("hevc") {
            Codec::Hevc
        } else {
            Codec::H264
        }
    }
}

/// A debug and test override of encoder choice: `DOLLYSCOPE_FORCE_ENCODER=mjpeg|openh264|none`,
/// read once. Every Mac has VideoToolbox, so this is how the fallbacks get exercised there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForcedEncoder {
    /// Recordings use Motion JPEG; exports keep their usual encoders.
    Mjpeg,
    /// OpenH264 is the only H.264 encoder (and there's no HEVC), as on a computer without a
    /// hardware encoder that has downloaded it.
    OpenH264,
    /// No OS/GPU encoder at all, as on a computer without one. OpenH264 still counts once it's
    /// installed and turned on.
    None,
}

impl ForcedEncoder {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mjpeg" => Some(Self::Mjpeg),
            "openh264" => Some(Self::OpenH264),
            "none" => Some(Self::None),
            _ => None,
        }
    }
}

/// The override from `DOLLYSCOPE_FORCE_ENCODER`, if set.
pub fn forced_encoder() -> Option<ForcedEncoder> {
    static FORCED: OnceLock<Option<ForcedEncoder>> = OnceLock::new();
    *FORCED.get_or_init(|| {
        let v = std::env::var("DOLLYSCOPE_FORCE_ENCODER").ok().filter(|v| !v.is_empty())?;
        let forced = ForcedEncoder::parse(&v);
        match forced {
            Some(f) => log::warn!("encoder choice forced by DOLLYSCOPE_FORCE_ENCODER: {f:?}"),
            None => log::warn!("ignoring DOLLYSCOPE_FORCE_ENCODER={v:?} (expected mjpeg, openh264 or none)"),
        }
        forced
    })
}

/// The encoders that come with the OS or the GPU driver, most preferred first.
fn platform_candidates(codec: Codec) -> &'static [&'static str] {
    match codec {
        Codec::H264 => {
            if cfg!(target_os = "macos") {
                &["h264_videotoolbox"]
            } else if cfg!(target_os = "windows") {
                &["h264_nvenc", "h264_amf", "h264_mf_hw", "h264_mf"]
            } else {
                &["h264_vaapi", "h264_nvenc"]
            }
        }
        Codec::Hevc => {
            if cfg!(target_os = "macos") {
                &["hevc_videotoolbox"]
            } else if cfg!(target_os = "windows") {
                &["hevc_nvenc", "hevc_amf", "hevc_mf_hw", "hevc_mf"]
            } else {
                &["hevc_vaapi", "hevc_nvenc"]
            }
        }
        Codec::Mjpeg => &[],
    }
}

/// Video encoders to try for `codec`, most preferred first: the OS/GPU encoders, then for H.264
/// Cisco's OpenH264 ([`openh264::ENCODER`], usable only once downloaded and turned on). Motion
/// JPEG is FFmpeg's `mjpeg`.
pub fn encoder_candidates(codec: Codec) -> Vec<&'static str> {
    candidates(codec, platform_candidates(codec), forced_encoder())
}

fn candidates(codec: Codec, platform: &[&'static str], forced: Option<ForcedEncoder>) -> Vec<&'static str> {
    if codec == Codec::Mjpeg {
        return vec!["mjpeg"];
    }
    let mut v = if matches!(forced, Some(ForcedEncoder::None | ForcedEncoder::OpenH264)) { Vec::new() } else { platform.to_vec() };
    if codec == Codec::H264 {
        v.push(openh264::ENCODER);
    }
    v
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoConfig {
    pub width: u32,
    pub height: u32,
    /// Nominal frame rate (timestamps may be variable).
    pub fps: f64,
    pub codec: Codec,
    /// Bits per second (Motion JPEG encodes at a fixed quality instead).
    pub bitrate: u64,
    pub keyint_secs: f64,
    /// Recording (fast, low latency) rather than export (best quality per bit).
    pub realtime: bool,
}

impl VideoConfig {
    /// A bitrate for screen content: `quality` 0–1 maps to 0.05–0.16 bits per pixel per frame
    /// (recording uses the top of the range), capped at 150 Mbit/s.
    pub fn bitrate_for(width: u32, height: u32, fps: f64, quality: f32, realtime: bool) -> u64 {
        let bpp = if realtime { 0.16 } else { 0.05 + 0.11 * quality.clamp(0.0, 1.0) as f64 };
        let fps = fps.clamp(10.0, 60.0);
        ((width as f64 * height as f64 * fps * bpp) as u64).clamp(1_000_000, 150_000_000)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioConfig {
    pub sample_rate: u32,
    pub channels: u16,
    pub bitrate: u64,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self { sample_rate: 48_000, channels: 2, bitrate: 192_000 }
    }
}

/// A frame in system memory. NV12 is BT.709 limited range; RGB is sRGB.
pub enum Frame<'a> {
    /// 4:2:0, luma plane plus interleaved chroma plane.
    Nv12 {
        y: &'a [u8],
        y_stride: usize,
        uv: &'a [u8],
        uv_stride: usize,
    },
    Bgra {
        data: &'a [u8],
        stride: usize,
    },
    Rgba {
        data: &'a [u8],
        stride: usize,
    },
}

/// Encoders for `codec` that work on this computer, most preferred first. OS/GPU encoders and
/// Motion JPEG are probed once (opened and fed a test frame); OpenH264 counts while it's active.
pub fn working_encoders(codec: Codec) -> Vec<&'static str> {
    init();
    encoder_candidates(codec).into_iter().filter(|&name| works(name, codec)).collect()
}

/// The OS/GPU encoders that work for `codec` (neither OpenH264 nor Motion JPEG).
pub fn hardware_encoders(codec: Codec) -> Vec<&'static str> {
    if codec == Codec::Mjpeg {
        return Vec::new();
    }
    working_encoders(codec).into_iter().filter(|&n| n != openh264::ENCODER).collect()
}

fn works(name: &'static str, codec: Codec) -> bool {
    if name == openh264::ENCODER {
        return openh264::is_active();
    }
    static PROBED: OnceLock<Mutex<HashMap<&'static str, bool>>> = OnceLock::new();
    let mut probed = PROBED.get_or_init(Default::default).lock();
    *probed.entry(name).or_insert_with(|| probe(name, codec))
}

/// The largest recording OpenH264 is asked to encode live (it runs on the CPU): 1440p, 30 fps.
pub const OPENH264_LIVE_MAX: (u32, u32, f64) = (2560, 1440, 30.0);

/// The codec to record a `width × height` screen at `fps` with: `preferred` (or H.264) when an
/// OS/GPU encoder can do it; else H.264 through OpenH264 when it's turned on and the video is
/// within [`OPENH264_LIVE_MAX`]; else Motion JPEG.
pub fn recording_codec(preferred: Codec, width: u32, height: u32, fps: f64) -> Codec {
    let mjpeg = !working_encoders(Codec::Mjpeg).is_empty();
    if preferred == Codec::Mjpeg || (forced_encoder() == Some(ForcedEncoder::Mjpeg) && mjpeg) {
        return Codec::Mjpeg;
    }
    for codec in [preferred, Codec::H264] {
        if !hardware_encoders(codec).is_empty() {
            return codec;
        }
    }
    let (mw, mh, mfps) = OPENH264_LIVE_MAX;
    if openh264::is_active() && width.max(height) <= mw && width.min(height) <= mh && fps <= mfps + 0.5 {
        return Codec::H264;
    }
    if mjpeg { Codec::Mjpeg } else { preferred }
}

fn probe(name: &'static str, codec: Codec) -> bool {
    let cfg = VideoConfig { width: 640, height: 360, fps: 30.0, codec, bitrate: 2_000_000, keyint_secs: 1.0, realtime: true };
    let Ok((mut enc, upload)) = open_video_encoder(name, &cfg) else { return false };
    let (fmt, space) = ff_input(name);
    let mut frame = ff::frame::Video::new(fmt, 640, 360);
    fill_black(&mut frame, space);
    frame.set_pts(Some(0));
    let sent = match &upload {
        Some(pool) => send_uploaded(&mut enc, pool, &frame).is_ok(),
        None => enc.send_frame(&frame).is_ok(),
    };
    if !sent || enc.send_eof().is_err() {
        return false;
    }
    let mut pkt = ff::Packet::empty();
    let mut got = false;
    while enc.receive_packet(&mut pkt).is_ok() {
        got = true;
    }
    log::info!("encoder probe {name}: {}", if got { "ok" } else { "no output" });
    got
}

fn fill_black(frame: &mut ff::frame::Video, space: YuvSpace) {
    let black = if space.full_range { 0 } else { 16 };
    for plane in 0..frame.planes() {
        frame.data_mut(plane).fill(if plane == 0 { black } else { 128 });
    }
}

/// The picture format and colour space an FFmpeg encoder is fed.
fn ff_input(name: &str) -> (ff::format::Pixel, YuvSpace) {
    if name == "mjpeg" { (ff::format::Pixel::YUV420P, YuvSpace::JPEG) } else { (ff::format::Pixel::NV12, YuvSpace::VIDEO) }
}

/// Tags a codec context with the colour space its pictures are in.
fn set_colour(ctx: *mut sys::AVCodecContext, space: YuvSpace) {
    unsafe {
        (*ctx).color_primaries = sys::AVColorPrimaries::AVCOL_PRI_BT709;
        (*ctx).color_trc = sys::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
        (*ctx).colorspace = match space.matrix {
            Matrix::Bt709 => sys::AVColorSpace::AVCOL_SPC_BT709,
            Matrix::Bt601 => sys::AVColorSpace::AVCOL_SPC_BT470BG,
        };
        (*ctx).color_range = if space.full_range { sys::AVColorRange::AVCOL_RANGE_JPEG } else { sys::AVColorRange::AVCOL_RANGE_MPEG };
    }
}

/// Motion JPEG quantizer scale (2 is near-lossless, 31 the coarsest). 3 keeps screen text crisp
/// at a few bits per pixel.
const MJPEG_QSCALE: i32 = 3;
const FF_QP2LAMBDA: i32 = 118;

fn mjpeg_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8)
}

/// Opens `candidate` tuned for `cfg`. Some OS encoders reject a tuning option on some machines
/// (e.g. a Media Foundation scenario a driver doesn't implement), so a failed open is retried once
/// with the encoder's own defaults before giving up.
fn open_video_encoder(candidate: &'static str, cfg: &VideoConfig) -> Result<(ff::encoder::Video, Option<hw::UploadPool>)> {
    match open_video_encoder_tuned(candidate, cfg, true) {
        Ok(opened) => Ok(opened),
        Err(e) if candidate != "mjpeg" => {
            log::warn!("{candidate} rejected the tuned settings ({e}); retrying with its defaults");
            open_video_encoder_tuned(candidate, cfg, false)
        }
        Err(e) => Err(e),
    }
}

fn open_video_encoder_tuned(candidate: &'static str, cfg: &VideoConfig, tuned: bool) -> Result<(ff::encoder::Video, Option<hw::UploadPool>)> {
    // "*_mf_hw" is h264_mf/hevc_mf with hardware MFTs forced.
    let (name, mf_hw) = match candidate.strip_suffix("_hw") {
        Some(base) => (base, true),
        None => (candidate, false),
    };
    let codec = ff::encoder::find_by_name(name).ok_or(MediaError::NoEncoder("video"))?;
    let mut ctx = ff::codec::context::Context::new_with_codec(codec);
    let mjpeg = name == "mjpeg";
    if mjpeg {
        // Every frame stands alone, so frames encode in parallel with identical output.
        ctx.set_threading(ff::threading::Config { kind: ff::threading::Type::Frame, count: mjpeg_threads() });
    }
    let mut enc = ctx.encoder().video().ctx("video encoder context")?;
    enc.set_width(cfg.width);
    enc.set_height(cfg.height);
    enc.set_time_base(ff::Rational(1, 90_000));
    let fps = cfg.fps.clamp(1.0, 240.0);
    enc.set_frame_rate(Some(ff::Rational((fps * 1000.0).round() as i32, 1000)));

    let mut upload = None;
    if mjpeg {
        // A fixed quality rather than a bitrate, in standard JFIF colour (full-range BT.601).
        enc.set_format(ff::format::Pixel::YUV420P);
        enc.set_flags(ff::codec::Flags::QSCALE);
        enc.set_global_quality(MJPEG_QSCALE * FF_QP2LAMBDA);
        set_colour(unsafe { enc.as_mut_ptr() }, YuvSpace::JPEG);
    } else {
        enc.set_bit_rate(cfg.bitrate as usize);
        enc.set_max_bit_rate((cfg.bitrate as usize).saturating_mul(3) / 2);
        enc.set_gop((cfg.keyint_secs * fps).round().max(1.0) as u32);
        enc.set_max_b_frames(0);
        enc.set_flags(ff::codec::Flags::GLOBAL_HEADER);
        set_colour(unsafe { enc.as_mut_ptr() }, YuvSpace::VIDEO);
        if name.ends_with("_vaapi") {
            let pool = hw::upload_pool(sys::AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI, sys::AVPixelFormat::AV_PIX_FMT_VAAPI, cfg.width, cfg.height)
                .ok_or_else(|| MediaError::Other("no VA-API device".into()))?;
            unsafe {
                (*enc.as_mut_ptr()).hw_frames_ctx = sys::av_buffer_ref(pool.frames.0);
                (*enc.as_mut_ptr()).pix_fmt = pool.hw_format;
            }
            upload = Some(pool);
        } else {
            enc.set_format(ff::format::Pixel::NV12);
        }
    }

    let mut opts = ff::Dictionary::new();
    if !tuned {
        // Defaults, except what selects the encoder itself.
        if name.ends_with("_videotoolbox") {
            opts.set("allow_sw", "1");
        }
        if mf_hw {
            opts.set("hw_encoding", "1");
        }
        let opened = enc.open_with(opts).ctx(format!("open {candidate} (defaults)"))?;
        return Ok((opened, upload));
    }
    match name {
        "h264_videotoolbox" | "hevc_videotoolbox" => {
            opts.set("allow_sw", "1");
            if cfg.realtime {
                opts.set("realtime", "1");
                opts.set("prio_speed", "1");
            }
            if name.starts_with("h264") {
                opts.set("profile", "high");
            }
        }
        "h264_nvenc" | "hevc_nvenc" => {
            opts.set("preset", if cfg.realtime { "p2" } else { "p5" });
            opts.set("tune", if cfg.realtime { "ll" } else { "hq" });
            opts.set("rc", "vbr");
            if name.starts_with("h264") {
                opts.set("profile", "high");
            }
        }
        "h264_amf" | "hevc_amf" => {
            opts.set("usage", if cfg.realtime { "lowlatency" } else { "transcoding" });
            opts.set("quality", if cfg.realtime { "speed" } else { "quality" });
            opts.set("rc", "vbr_peak");
        }
        "h264_mf" | "hevc_mf" => {
            opts.set("rate_control", "u_vbr");
            opts.set("scenario", if cfg.realtime { "display_remoting" } else { "archive" });
            if mf_hw {
                opts.set("hw_encoding", "1");
            }
        }
        "h264_vaapi" | "hevc_vaapi" => {
            opts.set("rc_mode", "VBR");
        }
        "mjpeg" => {
            // Optimal Huffman tables cost a second pass over every frame; not while recording.
            opts.set("huffman", if cfg.realtime { "default" } else { "optimal" });
        }
        _ => {}
    }
    let opened = enc.open_with(opts).ctx(format!("open {candidate}"))?;
    Ok((opened, upload))
}

fn send_uploaded(enc: &mut ff::encoder::Video, pool: &hw::UploadPool, sw: &ff::frame::Video) -> Result<()> {
    unsafe {
        let mut hwf = sys::av_frame_alloc();
        if hwf.is_null() {
            return Err(MediaError::Other("out of memory".into()));
        }
        let mut r = sys::av_hwframe_get_buffer(pool.frames.0, hwf, 0);
        if r >= 0 {
            r = sys::av_hwframe_transfer_data(hwf, sw.as_ptr(), 0);
        }
        if r >= 0 {
            (*hwf).pts = (*sw.as_ptr()).pts;
            r = sys::avcodec_send_frame(enc.as_mut_ptr(), hwf);
        }
        sys::av_frame_free(&mut hwf);
        if r < 0 {
            return Err(MediaError::Ffmpeg { context: "upload frame".into(), source: ff::Error::from(r) });
        }
    }
    Ok(())
}

/// The video encoder behind an [`Mp4Writer`].
enum VideoEnc {
    /// One of FFmpeg's: an OS/GPU encoder or `mjpeg`.
    Ff { enc: ff::encoder::Video, upload: Option<hw::UploadPool> },
    /// Cisco's OpenH264, which hands back H.264 NAL units we packetize ourselves.
    OpenH264(Box<openh264::H264Encoder>),
}

impl VideoEnc {
    fn open(name: &'static str, cfg: &VideoConfig) -> Result<Self> {
        if name == openh264::ENCODER {
            return Ok(VideoEnc::OpenH264(Box::new(openh264::H264Encoder::open(cfg)?)));
        }
        let (enc, upload) = open_video_encoder(name, cfg)?;
        Ok(VideoEnc::Ff { enc, upload })
    }
}

/// Turns caller frames into the encoder's picture: copied as is (NV12 encoders), rearranged
/// (OpenH264's I420), converted to JPEG's colour space (Motion JPEG) or from RGB (swscale).
struct Picture {
    frame: ff::frame::Video,
    space: YuvSpace,
    map: YuvMap,
    scaler: Option<(ff::software::scaling::Context, ff::format::Pixel)>,
}

impl Picture {
    fn new(fmt: ff::format::Pixel, space: YuvSpace, width: u32, height: u32) -> Self {
        Self { frame: ff::frame::Video::new(fmt, width, height), space, map: YuvMap::new(YuvSpace::VIDEO, space), scaler: None }
    }

    fn fill(&mut self, src: Frame<'_>) -> Result<()> {
        unsafe {
            if sys::av_frame_make_writable(self.frame.as_mut_ptr()) < 0 {
                return Err(MediaError::Other("frame buffer unavailable".into()));
            }
        }
        let (w, h) = (self.frame.width() as usize, self.frame.height() as usize);
        match src {
            Frame::Nv12 { y, y_stride, uv, uv_stride } if self.frame.format() == ff::format::Pixel::NV12 => {
                copy_plane(&mut self.frame, 0, y, y_stride, w, h)?;
                copy_plane(&mut self.frame, 1, uv, uv_stride, w, h / 2)?;
            }
            Frame::Nv12 { y, y_stride, uv, uv_stride } => {
                check_plane(0, y.len(), y_stride, w, h)?;
                check_plane(1, uv.len(), uv_stride, w, h / 2)?;
                color::nv12_to_i420(&self.map, w, h, (y, y_stride), (uv, uv_stride), planes_mut(&mut self.frame));
            }
            Frame::Bgra { data, stride } => self.convert(ff::format::Pixel::BGRA, data, stride)?,
            Frame::Rgba { data, stride } => self.convert(ff::format::Pixel::RGBA, data, stride)?,
        }
        Ok(())
    }

    fn convert(&mut self, fmt: ff::format::Pixel, data: &[u8], stride: usize) -> Result<()> {
        let (w, h) = (self.frame.width(), self.frame.height());
        check_plane(0, data.len(), stride, w as usize * 4, h as usize)?;
        if stride > i32::MAX as usize {
            return Err(MediaError::Other("frame stride out of range".into()));
        }
        if self.scaler.as_ref().is_none_or(|(_, f)| *f != fmt) {
            let ctx = ff::software::scaling::Context::get(fmt, w, h, self.frame.format(), w, h, ff::software::scaling::Flags::BILINEAR)
                .ctx("create colour converter")?;
            unsafe {
                // RGB → this picture's YUV matrix and range (matching the stream's colour tags).
                let cs = match self.space.matrix {
                    Matrix::Bt709 => sys::SWS_CS_ITU709,
                    Matrix::Bt601 => sys::SWS_CS_ITU601,
                };
                let coefs = sys::sws_getCoefficients(cs);
                sys::sws_setColorspaceDetails(ctx.as_ptr() as *mut _, coefs, 1, coefs, i32::from(self.space.full_range), 0, 1 << 16, 1 << 16);
            }
            self.scaler = Some((ctx, fmt));
        }
        let (scaler, _) = self.scaler.as_mut().unwrap();
        // Convert directly from the caller's slice without allocating/copying an intermediate RGB AVFrame.
        let src_ptrs = [data.as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null()];
        let src_strides = [stride as i32, 0, 0, 0];
        let r = unsafe {
            let dst = self.frame.as_mut_ptr();
            sys::sws_scale(scaler.as_mut_ptr(), src_ptrs.as_ptr(), src_strides.as_ptr(), 0, h as i32, (*dst).data.as_ptr(), (*dst).linesize.as_ptr())
        };
        if r <= 0 {
            return Err(MediaError::Other("convert colours failed".into()));
        }
        Ok(())
    }
}

/// The three planes of a planar 4:2:0 frame, writable at once.
fn planes_mut(frame: &mut ff::frame::Video) -> [color::PlaneMut<'_>; 3] {
    assert_eq!(frame.format(), ff::format::Pixel::YUV420P);
    let h = frame.height() as usize;
    let f = unsafe { frame.as_mut_ptr() };
    // Each plane is its own region of the frame's buffers, so the slices never overlap.
    [0usize, 1, 2].map(|i| unsafe {
        let rows = if i == 0 { h } else { h.div_ceil(2) };
        let stride = (*f).linesize[i] as usize;
        (std::slice::from_raw_parts_mut((*f).data[i], stride * rows), stride)
    })
}

struct AudioOut {
    enc: ff::encoder::Audio,
    index: usize,
    tb: ff::Rational,
    stream_tb: ff::Rational,
    frame_size: usize,
    channels: usize,
    fifo: VecDeque<f32>,
    frame: ff::frame::Audio,
    pkt: ff::Packet,
    next_pts: i64,
}

/// Writes an MP4 with one video stream and optionally one AAC audio stream.
pub struct Mp4Writer {
    octx: ff::format::context::Output,
    video: VideoEnc,
    picture: Picture,
    v_pkt: ff::Packet,
    v_index: usize,
    v_tb: ff::Rational,
    v_stream_tb: ff::Rational,
    audio: Option<AudioOut>,
    encoder: &'static str,
    codec: Codec,
    /// Muxer options until the header is written. With OpenH264 that waits for the first
    /// picture, whose parameter sets go into the header's `avcC`.
    muxer_opts: Option<ff::Dictionary<'static>>,
    header_written: bool,
    /// OpenH264's SPS and PPS as written in the header, so repeats in keyframes are left out.
    params: Option<(Vec<u8>, Vec<u8>)>,
    /// Motion JPEG's per-frame quality (lambda).
    quality: Option<i32>,
    last_pts: i64,
    frames: u64,
    finished: bool,
    /// One nominal frame in encoder ticks (1/90 000 s).
    frame_ticks: i64,
}

// FFmpeg contexts are only touched from the thread that owns the writer.
unsafe impl Send for Mp4Writer {}

#[derive(Debug, Clone, Copy, Default)]
pub struct WriterOptions {
    /// Fragmented MP4 (crash-safe while recording) instead of a single `moov` with faststart.
    pub fragmented: bool,
}

impl Mp4Writer {
    /// Opens the best working encoder for `video.codec` (see [`working_encoders`]).
    pub fn create(path: &Path, video: &VideoConfig, audio: Option<AudioConfig>, options: WriterOptions) -> Result<Self> {
        Self::open(path, video, audio, options, None)
    }

    /// Like [`Mp4Writer::create`], with one named encoder (`h264_videotoolbox`, `openh264`,
    /// `mjpeg`, …) instead of the best working one. `video.codec` is ignored.
    pub fn create_with_encoder(path: &Path, video: &VideoConfig, audio: Option<AudioConfig>, options: WriterOptions, encoder: &'static str) -> Result<Self> {
        Self::open(path, video, audio, options, Some(encoder))
    }

    fn open(path: &Path, video: &VideoConfig, audio: Option<AudioConfig>, options: WriterOptions, only: Option<&'static str>) -> Result<Self> {
        init();
        if !video.width.is_multiple_of(2) || !video.height.is_multiple_of(2) || video.width < 16 || video.height < 16 {
            return Err(MediaError::Other(format!("video size {}×{} must be even and at least 16", video.width, video.height)));
        }
        let names = match only {
            Some(name) => vec![name],
            None => working_encoders(video.codec),
        };
        let mut last_err = None;
        let mut opened = None;
        for name in names {
            match VideoEnc::open(name, video) {
                Ok(e) => {
                    opened = Some((name, e));
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        // A recording must not fail because the OS encoder refused this size or setting: fall back
        // to Motion JPEG (exports return the error, so the app can offer another encoder).
        if opened.is_none() && only.is_none() && video.realtime && video.codec != Codec::Mjpeg {
            let mjpeg = VideoConfig { codec: Codec::Mjpeg, ..video.clone() };
            match VideoEnc::open("mjpeg", &mjpeg) {
                Ok(e) => {
                    log::warn!(
                        "no {} encoder opened ({}); recording Motion JPEG instead",
                        video.codec.label(),
                        last_err.as_ref().map(ToString::to_string).unwrap_or_default()
                    );
                    opened = Some(("mjpeg", e));
                }
                Err(e) => last_err = Some(e),
            }
        }
        let Some((encoder, venc)) = opened else {
            return Err(last_err.unwrap_or(MediaError::NoEncoder(video.codec.label())));
        };
        let codec = Codec::of_encoder(encoder);

        let mut octx = ff::format::output_as(&path, "mp4").ctx(format!("create {}", path.display()))?;
        let v_index = match &venc {
            VideoEnc::Ff { enc, .. } => {
                let mut ost = octx.add_stream(ff::encoder::find_by_name(encoder.trim_end_matches("_hw"))).ctx("add video stream")?;
                ost.set_parameters(enc);
                ost.set_time_base(ff::Rational(1, 90_000));
                if codec == Codec::Hevc {
                    // QuickTime and most phones only play HEVC in MP4 tagged `hvc1`.
                    unsafe { (*(*ost.as_mut_ptr()).codecpar).codec_tag = u32::from_le_bytes(*b"hvc1") };
                }
                ost.index()
            }
            VideoEnc::OpenH264(_) => {
                let mut ost = octx.add_stream(ff::encoder::find(ff::codec::Id::None)).ctx("add video stream")?;
                unsafe { describe_h264((*ost.as_mut_ptr()).codecpar, video) };
                ost.set_time_base(ff::Rational(1, 90_000));
                ost.index()
            }
        };

        let audio = match audio {
            None => None,
            Some(a) => {
                let codec = ff::encoder::find_by_name("aac").ok_or(MediaError::NoEncoder("AAC"))?;
                let mut enc = ff::codec::context::Context::new_with_codec(codec).encoder().audio().ctx("audio encoder context")?;
                enc.set_rate(a.sample_rate as i32);
                enc.set_channel_layout(ff::ChannelLayout::default(a.channels as i32));
                enc.set_format(ff::format::Sample::F32(ff::format::sample::Type::Planar));
                enc.set_bit_rate(a.bitrate as usize);
                enc.set_time_base(ff::Rational(1, a.sample_rate as i32));
                enc.set_flags(ff::codec::Flags::GLOBAL_HEADER);
                let enc = enc.open().ctx("open AAC encoder")?;
                let mut ost = octx.add_stream(Some(codec)).ctx("add audio stream")?;
                ost.set_parameters(&enc);
                ost.set_time_base(ff::Rational(1, a.sample_rate as i32));
                let frame_size = (enc.frame_size() as usize).max(1);
                let frame =
                    ff::frame::Audio::new(ff::format::Sample::F32(ff::format::sample::Type::Planar), frame_size, ff::ChannelLayout::default(a.channels as i32));
                Some(AudioOut {
                    index: ost.index(),
                    tb: ff::Rational(1, a.sample_rate as i32),
                    stream_tb: ff::Rational(1, a.sample_rate as i32),
                    frame_size,
                    channels: a.channels as usize,
                    fifo: VecDeque::with_capacity(frame_size * a.channels as usize * 4),
                    frame,
                    pkt: ff::Packet::empty(),
                    next_pts: 0,
                    enc,
                })
            }
        };

        let mut muxer_opts = ff::Dictionary::new();
        if options.fragmented {
            muxer_opts.set("movflags", "+frag_keyframe+empty_moov+default_base_moof");
            if codec == Codec::Mjpeg {
                // Every Motion JPEG frame is a keyframe: cut a fragment about once a second, as
                // H.264's one-second keyframe interval does, not one per frame.
                muxer_opts.set("min_frag_duration", "1000000");
            }
        } else {
            muxer_opts.set("movflags", "+faststart");
        }
        let (fmt, space) = match &venc {
            VideoEnc::Ff { .. } => ff_input(encoder),
            VideoEnc::OpenH264(_) => (ff::format::Pixel::YUV420P, YuvSpace::VIDEO),
        };
        let lazy_header = matches!(venc, VideoEnc::OpenH264(_));
        let mut writer = Self {
            octx,
            video: venc,
            picture: Picture::new(fmt, space, video.width, video.height),
            v_pkt: ff::Packet::empty(),
            v_index,
            v_tb: ff::Rational(1, 90_000),
            v_stream_tb: ff::Rational(1, 90_000),
            audio,
            encoder,
            codec,
            muxer_opts: Some(muxer_opts),
            header_written: false,
            params: None,
            quality: (codec == Codec::Mjpeg).then_some(MJPEG_QSCALE * FF_QP2LAMBDA),
            last_pts: -1,
            frames: 0,
            finished: false,
            frame_ticks: (90_000.0 / video.fps.clamp(1.0, 240.0)).round() as i64,
        };
        if !lazy_header {
            let opts = writer.muxer_opts.take().unwrap_or_default();
            writer.write_header(opts)?;
        }
        log::info!("recording {}×{} with {encoder}", video.width, video.height);
        Ok(writer)
    }

    fn write_header(&mut self, opts: ff::Dictionary<'static>) -> Result<()> {
        self.octx.write_header_with(opts).ctx("write MP4 header")?;
        self.header_written = true;
        self.v_stream_tb = self.octx.stream(self.v_index).map(|s| s.time_base()).unwrap_or(self.v_tb);
        if let Some(a) = self.audio.as_mut() {
            a.stream_tb = self.octx.stream(a.index).map(|s| s.time_base()).unwrap_or(a.tb);
        }
        Ok(())
    }

    /// The encoder in use (e.g. `h264_videotoolbox`, `openh264`, `mjpeg`).
    pub fn encoder_name(&self) -> &'static str {
        self.encoder
    }

    /// The codec the file is in (Motion JPEG when that's what the encoder makes).
    pub fn codec(&self) -> Codec {
        self.codec
    }

    /// How recording metadata names what this file holds: the codec, then the encoder, as in
    /// `h264 (h264_videotoolbox)`, `h264 (openh264)` or `mjpeg (mjpeg)`.
    pub fn codec_description(&self) -> String {
        format!("{} ({})", self.codec.id(), self.encoder)
    }

    pub fn frames_written(&self) -> u64 {
        self.frames
    }

    /// Encodes one frame shown at `pts` seconds. Frames must come in presentation order; a pts at
    /// or before the previous one is nudged forward by one tick.
    pub fn write_video(&mut self, pts: f64, frame: Frame<'_>) -> Result<()> {
        self.picture.fill(frame)?;
        let mut ticks = (pts.max(0.0) * 90_000.0).round() as i64;
        if ticks <= self.last_pts {
            ticks = self.last_pts + 1;
        }
        self.last_pts = ticks;
        self.picture.frame.set_pts(Some(ticks));
        if let Some(q) = self.quality {
            unsafe { (*self.picture.frame.as_mut_ptr()).quality = q };
        }
        let picture = &self.picture.frame;
        let h264 = match &mut self.video {
            VideoEnc::Ff { enc, upload } => {
                match upload {
                    Some(pool) => send_uploaded(enc, pool, picture)?,
                    None => enc.send_frame(picture).ctx("encode video frame")?,
                }
                None
            }
            VideoEnc::OpenH264(enc) => Some(enc.encode(picture, (ticks / 90) as u64)?),
        };
        self.frames += 1;
        match h264 {
            None => self.drain_video(),
            Some((key, nals)) => self.write_h264(ticks, key, nals),
        }
    }

    fn drain_video(&mut self) -> Result<()> {
        let VideoEnc::Ff { enc, .. } = &mut self.video else { return Ok(()) };
        while enc.receive_packet(&mut self.v_pkt).is_ok() {
            self.v_pkt.set_stream(self.v_index);
            // Variable frame rate: give every packet the nominal duration so the muxer knows how
            // long the last frame lasts (otherwise the edit list cuts it off).
            if self.v_pkt.duration() <= 0 {
                self.v_pkt.set_duration(self.frame_ticks);
            }
            self.v_pkt.rescale_ts(self.v_tb, self.v_stream_tb);
            self.v_pkt.write_interleaved(&mut self.octx).ctx("write video packet")?;
        }
        Ok(())
    }

    /// Muxes one OpenH264 picture: the first one's SPS/PPS become the header's `avcC` (FFmpeg
    /// turns Annex B into length-prefixed NAL units), and the packet gets the same timing as an
    /// FFmpeg encoder's: pts = dts (no B-frames), the nominal duration.
    fn write_h264(&mut self, ticks: i64, key: bool, nals: Vec<Vec<u8>>) -> Result<()> {
        if nals.is_empty() {
            return Ok(());
        }
        if !self.header_written {
            let find = |t: u8| nals.iter().find(|n| n[0] & 0x1f == t).cloned();
            let (Some(sps), Some(pps)) = (find(7), find(8)) else {
                return Err(MediaError::Other("OpenH264's first picture has no SPS/PPS".into()));
            };
            let extradata = annex_b([sps.as_slice(), pps.as_slice()]);
            self.set_video_extradata(&extradata)?;
            let opts = self.muxer_opts.take().unwrap_or_default();
            self.write_header(opts)?;
            self.params = Some((sps, pps));
            // Audio that came before the first picture.
            self.drain_audio_fifo()?;
        }
        let params = self.params.as_ref();
        let au: Vec<&[u8]> = nals.iter().filter(|n| params.is_none_or(|(sps, pps)| *n != sps && *n != pps)).map(Vec::as_slice).collect();
        if au.is_empty() {
            return Ok(());
        }
        let mut pkt = ff::Packet::copy(&annex_b(au));
        pkt.set_pts(Some(ticks));
        pkt.set_dts(Some(ticks));
        pkt.set_duration(self.frame_ticks);
        if key {
            pkt.set_flags(ff::packet::Flags::KEY);
        }
        pkt.set_stream(self.v_index);
        pkt.rescale_ts(self.v_tb, self.v_stream_tb);
        pkt.write_interleaved(&mut self.octx).ctx("write video packet")?;
        Ok(())
    }

    fn set_video_extradata(&mut self, data: &[u8]) -> Result<()> {
        let mut st = self.octx.stream_mut(self.v_index).ok_or_else(|| MediaError::Other("no video stream".into()))?;
        unsafe {
            let par = (*st.as_mut_ptr()).codecpar;
            let buf = sys::av_mallocz(data.len() + sys::AV_INPUT_BUFFER_PADDING_SIZE as usize) as *mut u8;
            if buf.is_null() {
                return Err(MediaError::Other("out of memory".into()));
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), buf, data.len());
            sys::av_freep(&mut (*par).extradata as *mut *mut u8 as *mut std::ffi::c_void);
            (*par).extradata = buf;
            (*par).extradata_size = data.len() as i32;
        }
        Ok(())
    }

    /// Appends interleaved float samples at the configured rate and channel count.
    pub fn write_audio(&mut self, samples: &[f32]) -> Result<()> {
        let Some(a) = self.audio.as_mut() else { return Ok(()) };
        a.fifo.extend(samples.iter().copied());
        if self.header_written { self.drain_audio_fifo() } else { Ok(()) }
    }

    fn drain_audio_fifo(&mut self) -> Result<()> {
        let Some(a) = self.audio.as_mut() else { return Ok(()) };
        while a.fifo.len() >= a.frame_size * a.channels {
            Self::encode_audio_frame(a, &mut self.octx, a.frame_size)?;
        }
        Ok(())
    }

    fn encode_audio_frame(a: &mut AudioOut, octx: &mut ff::format::context::Output, n: usize) -> Result<()> {
        let mut short_frame;
        let frame = if n == a.frame_size {
            unsafe {
                if sys::av_frame_make_writable(a.frame.as_mut_ptr()) < 0 {
                    return Err(MediaError::Other("audio frame buffer unavailable".into()));
                }
            }
            &mut a.frame
        } else {
            short_frame = ff::frame::Audio::new(ff::format::Sample::F32(ff::format::sample::Type::Planar), n, ff::ChannelLayout::default(a.channels as i32));
            &mut short_frame
        };
        let take = (n * a.channels).min(a.fifo.len());
        let (front, back) = a.fifo.as_slices();
        let sample_at = |idx: usize| {
            if idx < front.len() { front[idx] } else { back[idx - front.len()] }
        };
        for ch in 0..a.channels {
            let plane = frame.plane_mut::<f32>(ch);
            for (i, s) in plane.iter_mut().enumerate().take(n) {
                let idx = i * a.channels + ch;
                *s = if idx < take { sample_at(idx) } else { 0.0 };
            }
        }
        a.fifo.drain(..take);
        frame.set_pts(Some(a.next_pts));
        frame.set_rate(a.enc.rate());
        a.next_pts += n as i64;
        a.enc.send_frame(frame).ctx("encode audio frame")?;
        while a.enc.receive_packet(&mut a.pkt).is_ok() {
            a.pkt.set_stream(a.index);
            a.pkt.rescale_ts(a.tb, a.stream_tb);
            a.pkt.write_interleaved(octx).ctx("write audio packet")?;
        }
        Ok(())
    }

    /// Flushes the encoders and writes the MP4 trailer.
    pub fn finish(mut self) -> Result<()> {
        self.finish_inner()
    }

    fn finish_inner(&mut self) -> Result<()> {
        if self.finished {
            return Ok(());
        }
        self.finished = true;
        if !self.header_written {
            return Err(MediaError::Other("no video frames were written".into()));
        }
        if let VideoEnc::Ff { enc, .. } = &mut self.video {
            enc.send_eof().ctx("flush video")?;
        }
        self.drain_video()?;
        if let Some(a) = self.audio.as_mut() {
            while a.fifo.len() >= a.frame_size * a.channels {
                Self::encode_audio_frame(a, &mut self.octx, a.frame_size)?;
            }
            if !a.fifo.is_empty() {
                let n = a.fifo.len() / a.channels;
                Self::encode_audio_frame(a, &mut self.octx, n.max(1))?;
            }
            a.enc.send_eof().ctx("flush audio")?;
            let mut pkt = ff::Packet::empty();
            while a.enc.receive_packet(&mut pkt).is_ok() {
                pkt.set_stream(a.index);
                pkt.rescale_ts(a.tb, a.stream_tb);
                pkt.write_interleaved(&mut self.octx).ctx("write audio packet")?;
            }
        }
        self.octx.write_trailer().ctx("write MP4 trailer")?;
        Ok(())
    }
}

impl Drop for Mp4Writer {
    fn drop(&mut self) {
        if !self.finished {
            // Best effort so an interrupted recording is still playable.
            if let Err(e) = self.finish_inner() {
                log::warn!("finishing MP4 on drop: {e}");
            }
        }
    }
}

/// Describes OpenH264's stream to the muxer (FFmpeg has no encoder context for it). The
/// parameter sets follow once the first picture is encoded.
unsafe fn describe_h264(par: *mut sys::AVCodecParameters, cfg: &VideoConfig) {
    unsafe {
        (*par).codec_type = sys::AVMediaType::AVMEDIA_TYPE_VIDEO;
        (*par).codec_id = sys::AVCodecID::AV_CODEC_ID_H264;
        (*par).codec_tag = 0;
        (*par).width = cfg.width as i32;
        (*par).height = cfg.height as i32;
        (*par).format = sys::AVPixelFormat::AV_PIX_FMT_YUV420P as i32;
        (*par).bit_rate = cfg.bitrate as i64;
        (*par).color_primaries = sys::AVColorPrimaries::AVCOL_PRI_BT709;
        (*par).color_trc = sys::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
        (*par).color_space = sys::AVColorSpace::AVCOL_SPC_BT709;
        (*par).color_range = sys::AVColorRange::AVCOL_RANGE_MPEG;
        (*par).video_delay = 0;
    }
}

/// NAL units (without start codes) as an Annex B byte stream.
fn annex_b<'a>(nals: impl IntoIterator<Item = &'a [u8]>) -> Vec<u8> {
    let slices: Vec<&'a [u8]> = nals.into_iter().collect();
    let cap: usize = slices.iter().map(|n| 4 + n.len()).sum();
    let mut out = Vec::with_capacity(cap);
    for n in slices {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(n);
    }
    out
}

fn check_plane(plane: usize, len: usize, stride: usize, row_bytes: usize, rows: usize) -> Result<()> {
    if len < stride * rows.saturating_sub(1) + row_bytes || row_bytes > stride {
        return Err(MediaError::Other(format!("plane {plane}: {len} bytes is too small for {rows} rows of {row_bytes}")));
    }
    Ok(())
}

fn copy_plane(frame: &mut ff::frame::Video, plane: usize, src: &[u8], src_stride: usize, row_bytes: usize, rows: usize) -> Result<()> {
    let dst_stride = frame.stride(plane);
    if src.len() < src_stride * (rows.saturating_sub(1)) + row_bytes || row_bytes > dst_stride {
        return Err(MediaError::Other(format!("plane {plane}: {} bytes is too small for {rows} rows of {row_bytes}", src.len())));
    }
    let dst = frame.data_mut(plane);
    if src_stride == row_bytes && dst_stride == row_bytes {
        dst[..row_bytes * rows].copy_from_slice(&src[..row_bytes * rows]);
        return Ok(());
    }
    for r in 0..rows {
        dst[r * dst_stride..r * dst_stride + row_bytes].copy_from_slice(&src[r * src_stride..r * src_stride + row_bytes]);
    }
    Ok(())
}

/// Copies every audio and video stream of `src` into a regular (faststart) MP4 at `dst` without
/// re-encoding. Used when a recording stops: it's captured as fragmented MP4 so a crash can't lose
/// it, and the editor wants a single `moov` for exact seeking. A truncated source (a crash
/// mid-write) is copied up to its last complete packet.
pub fn remux_to_mp4(src: &Path, dst: &Path) -> Result<()> {
    init();
    let mut ictx = ff::format::input(&src).ctx(format!("open {}", src.display()))?;
    let mut octx = ff::format::output_as(&dst, "mp4").ctx(format!("create {}", dst.display()))?;
    let mut map: Vec<Option<usize>> = Vec::new();
    let mut in_tb = Vec::new();
    for ist in ictx.streams() {
        let medium = ist.parameters().medium();
        if medium != ff::media::Type::Video && medium != ff::media::Type::Audio {
            map.push(None);
            in_tb.push(ist.time_base());
            continue;
        }
        let mut ost = octx.add_stream(ff::encoder::find(ff::codec::Id::None)).ctx("add stream")?;
        ost.set_parameters(ist.parameters());
        ost.set_time_base(ist.time_base());
        map.push(Some(ost.index()));
        in_tb.push(ist.time_base());
    }
    let mut opts = ff::Dictionary::new();
    opts.set("movflags", "+faststart");
    octx.write_header_with(opts).ctx("write header")?;
    let out_tb: Vec<ff::Rational> = (0..octx.nb_streams()).map(|i| octx.stream(i as usize).map(|s| s.time_base()).unwrap_or(ff::Rational(1, 90_000))).collect();
    let mut pkt = ff::Packet::empty();
    loop {
        unsafe { sys::av_packet_unref(pkt.as_mut_ptr()) };
        match pkt.read(&mut ictx) {
            Ok(()) => {}
            Err(ff::Error::Eof) => break,
            Err(e) => {
                log::warn!("remux stopped at a damaged packet: {e}");
                break;
            }
        }
        let si = pkt.stream();
        let Some(Some(oi)) = map.get(si).copied() else { continue };
        pkt.rescale_ts(in_tb[si], out_tb[oi]);
        pkt.set_position(-1);
        pkt.set_stream(oi);
        pkt.write_interleaved(&mut octx).ctx("write packet")?;
    }
    octx.write_trailer().ctx("write trailer")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_follow_the_override() {
        let hw: &[&str] = &["h264_videotoolbox"];
        assert_eq!(candidates(Codec::H264, hw, None), vec!["h264_videotoolbox", "openh264"], "OpenH264 is the last resort");
        assert_eq!(candidates(Codec::Hevc, &["hevc_videotoolbox"], None), vec!["hevc_videotoolbox"], "no software HEVC");
        assert_eq!(candidates(Codec::H264, hw, Some(ForcedEncoder::None)), vec!["openh264"]);
        assert_eq!(candidates(Codec::H264, hw, Some(ForcedEncoder::OpenH264)), vec!["openh264"]);
        assert!(candidates(Codec::Hevc, &["hevc_nvenc"], Some(ForcedEncoder::None)).is_empty());
        assert_eq!(candidates(Codec::H264, hw, Some(ForcedEncoder::Mjpeg)), vec!["h264_videotoolbox", "openh264"], "exports keep their encoder");
        assert_eq!(candidates(Codec::Mjpeg, &[], Some(ForcedEncoder::None)), vec!["mjpeg"], "Motion JPEG is always there");
        assert_eq!(ForcedEncoder::parse(" MJPEG "), Some(ForcedEncoder::Mjpeg));
        assert_eq!(ForcedEncoder::parse("none"), Some(ForcedEncoder::None));
        assert_eq!(ForcedEncoder::parse("x264"), None);
    }

    #[test]
    fn codec_names() {
        assert_eq!(Codec::of_encoder("mjpeg"), Codec::Mjpeg);
        assert_eq!(Codec::of_encoder("openh264"), Codec::H264);
        assert_eq!(Codec::of_encoder("hevc_mf_hw"), Codec::Hevc);
        assert_eq!(Codec::of_encoder("h264_vaapi"), Codec::H264);
        assert_eq!([Codec::H264, Codec::Hevc, Codec::Mjpeg].map(Codec::id), ["h264", "hevc", "mjpeg"]);
    }

    #[test]
    fn annex_b_framing() {
        assert_eq!(annex_b([&[0x67u8, 1][..], &[0x68u8][..]]), vec![0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68]);
    }
}
