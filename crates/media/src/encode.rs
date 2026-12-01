//! MP4 writing: hardware H.264/HEVC video plus AAC audio.

use std::path::Path;
use std::sync::OnceLock;

use ffmpeg_sys_next as sys;

use crate::{Context, MediaError, Result, ff, hw, init};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    Hevc,
}

impl Codec {
    pub fn label(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
        }
    }
}

/// Video encoders to try, most preferred first. Every one is an OS or GPU encoder.
pub fn encoder_candidates(codec: Codec) -> &'static [&'static str] {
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
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VideoConfig {
    pub width: u32,
    pub height: u32,
    /// Nominal frame rate (timestamps may be variable).
    pub fps: f64,
    pub codec: Codec,
    /// Bits per second.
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

/// A frame in system memory.
pub enum Frame<'a> {
    /// 4:2:0, luma plane plus interleaved chroma plane.
    Nv12 { y: &'a [u8], y_stride: usize, uv: &'a [u8], uv_stride: usize },
    Bgra { data: &'a [u8], stride: usize },
    Rgba { data: &'a [u8], stride: usize },
}

/// Encoders that opened and encoded a test frame on this computer, per codec (probed once).
pub fn working_encoders(codec: Codec) -> &'static [&'static str] {
    static H264: OnceLock<Vec<&'static str>> = OnceLock::new();
    static HEVC: OnceLock<Vec<&'static str>> = OnceLock::new();
    let cell = match codec {
        Codec::H264 => &H264,
        Codec::Hevc => &HEVC,
    };
    cell.get_or_init(|| {
        init();
        encoder_candidates(codec).iter().copied().filter(|name| probe(name, codec)).collect()
    })
}

fn probe(name: &'static str, codec: Codec) -> bool {
    let cfg = VideoConfig { width: 640, height: 360, fps: 30.0, codec, bitrate: 2_000_000, keyint_secs: 1.0, realtime: true };
    let Ok((mut enc, upload)) = open_video_encoder(name, &cfg) else { return false };
    let mut frame = ff::frame::Video::new(ff::format::Pixel::NV12, 640, 360);
    fill_black(&mut frame);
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

fn fill_black(frame: &mut ff::frame::Video) {
    let h = frame.height() as usize;
    for (plane, value, rows) in [(0usize, 16u8, h), (1, 128, h / 2)] {
        let stride = frame.stride(plane);
        let data = frame.data_mut(plane);
        for row in 0..rows {
            data[row * stride..row * stride + stride].fill(value);
        }
    }
}

fn set_bt709(ctx: *mut sys::AVCodecContext) {
    unsafe {
        (*ctx).color_primaries = sys::AVColorPrimaries::AVCOL_PRI_BT709;
        (*ctx).color_trc = sys::AVColorTransferCharacteristic::AVCOL_TRC_BT709;
        (*ctx).colorspace = sys::AVColorSpace::AVCOL_SPC_BT709;
        (*ctx).color_range = sys::AVColorRange::AVCOL_RANGE_MPEG;
    }
}

fn open_video_encoder(candidate: &'static str, cfg: &VideoConfig) -> Result<(ff::encoder::Video, Option<hw::UploadPool>)> {
    // "*_mf_hw" is h264_mf/hevc_mf with hardware MFTs forced.
    let (name, mf_hw) = match candidate.strip_suffix("_hw") {
        Some(base) => (base, true),
        None => (candidate, false),
    };
    let codec = ff::encoder::find_by_name(name).ok_or(MediaError::NoEncoder("video"))?;
    let mut enc = ff::codec::context::Context::new_with_codec(codec).encoder().video().ctx("video encoder context")?;
    enc.set_width(cfg.width);
    enc.set_height(cfg.height);
    enc.set_time_base(ff::Rational(1, 90_000));
    let fps = cfg.fps.clamp(1.0, 240.0);
    enc.set_frame_rate(Some(ff::Rational((fps * 1000.0).round() as i32, 1000)));
    enc.set_bit_rate(cfg.bitrate as usize);
    enc.set_max_bit_rate((cfg.bitrate as usize).saturating_mul(3) / 2);
    enc.set_gop((cfg.keyint_secs * fps).round().max(1.0) as u32);
    enc.set_max_b_frames(0);
    enc.set_flags(ff::codec::Flags::GLOBAL_HEADER);
    set_bt709(unsafe { enc.as_mut_ptr() });

    let mut upload = None;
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

    let mut opts = ff::Dictionary::new();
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

struct AudioOut {
    enc: ff::encoder::Audio,
    index: usize,
    tb: ff::Rational,
    stream_tb: ff::Rational,
    frame_size: usize,
    channels: usize,
    fifo: Vec<f32>,
    next_pts: i64,
}

/// Writes an MP4 with one video stream and optionally one AAC audio stream.
pub struct Mp4Writer {
    octx: ff::format::context::Output,
    venc: ff::encoder::Video,
    upload: Option<hw::UploadPool>,
    v_index: usize,
    v_tb: ff::Rational,
    v_stream_tb: ff::Rational,
    frame: ff::frame::Video,
    scaler: Option<(ff::software::scaling::Context, ff::format::Pixel)>,
    audio: Option<AudioOut>,
    encoder: &'static str,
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
    pub fn create(path: &Path, video: &VideoConfig, audio: Option<AudioConfig>, options: WriterOptions) -> Result<Self> {
        init();
        if !video.width.is_multiple_of(2) || !video.height.is_multiple_of(2) || video.width < 16 || video.height < 16 {
            return Err(MediaError::Other(format!("video size {}×{} must be even and at least 16", video.width, video.height)));
        }
        let mut last_err = None;
        let mut opened = None;
        for &name in working_encoders(video.codec) {
            match open_video_encoder(name, video) {
                Ok(e) => {
                    opened = Some((name, e));
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let Some((encoder, (venc, upload))) = opened else {
            return Err(last_err.unwrap_or(MediaError::NoEncoder(video.codec.label())));
        };

        let mut octx = ff::format::output_as(&path, "mp4").ctx(format!("create {}", path.display()))?;
        let codec = ff::encoder::find_by_name(encoder.trim_end_matches("_hw"));
        let mut ost = octx.add_stream(codec).ctx("add video stream")?;
        ost.set_parameters(&venc);
        ost.set_time_base(ff::Rational(1, 90_000));
        if video.codec == Codec::Hevc {
            // QuickTime and most phones only play HEVC in MP4 tagged `hvc1`.
            unsafe { (*(*ost.as_mut_ptr()).codecpar).codec_tag = u32::from_le_bytes(*b"hvc1") };
        }
        let v_index = ost.index();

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
                Some(AudioOut {
                    index: ost.index(),
                    tb: ff::Rational(1, a.sample_rate as i32),
                    stream_tb: ff::Rational(1, a.sample_rate as i32),
                    frame_size,
                    channels: a.channels as usize,
                    fifo: Vec::with_capacity(frame_size * a.channels as usize * 4),
                    next_pts: 0,
                    enc,
                })
            }
        };

        let mut muxer_opts = ff::Dictionary::new();
        if options.fragmented {
            muxer_opts.set("movflags", "+frag_keyframe+empty_moov+default_base_moof");
        } else {
            muxer_opts.set("movflags", "+faststart");
        }
        octx.write_header_with(muxer_opts).ctx("write MP4 header")?;
        let v_stream_tb = octx.stream(v_index).map(|s| s.time_base()).unwrap_or(ff::Rational(1, 90_000));
        let mut audio = audio;
        if let Some(a) = audio.as_mut() {
            a.stream_tb = octx.stream(a.index).map(|s| s.time_base()).unwrap_or(a.tb);
        }
        log::info!("recording {}×{} with {encoder}", video.width, video.height);
        Ok(Self {
            octx,
            venc,
            upload,
            v_index,
            v_tb: ff::Rational(1, 90_000),
            v_stream_tb,
            frame: ff::frame::Video::new(ff::format::Pixel::NV12, video.width, video.height),
            scaler: None,
            audio,
            encoder,
            last_pts: -1,
            frames: 0,
            finished: false,
            frame_ticks: (90_000.0 / video.fps.clamp(1.0, 240.0)).round() as i64,
        })
    }

    /// The encoder in use (e.g. `h264_videotoolbox`).
    pub fn encoder_name(&self) -> &'static str {
        self.encoder
    }

    pub fn frames_written(&self) -> u64 {
        self.frames
    }

    /// Encodes one frame shown at `pts` seconds. Frames must come in presentation order; a pts at
    /// or before the previous one is nudged forward by one tick.
    pub fn write_video(&mut self, pts: f64, frame: Frame<'_>) -> Result<()> {
        unsafe {
            if sys::av_frame_make_writable(self.frame.as_mut_ptr()) < 0 {
                return Err(MediaError::Other("frame buffer unavailable".into()));
            }
        }
        let (w, h) = (self.frame.width() as usize, self.frame.height() as usize);
        match frame {
            Frame::Nv12 { y, y_stride, uv, uv_stride } => {
                copy_plane(&mut self.frame, 0, y, y_stride, w, h)?;
                copy_plane(&mut self.frame, 1, uv, uv_stride, w, h / 2)?;
            }
            Frame::Bgra { data, stride } => self.convert(ff::format::Pixel::BGRA, data, stride)?,
            Frame::Rgba { data, stride } => self.convert(ff::format::Pixel::RGBA, data, stride)?,
        }
        let mut ticks = (pts.max(0.0) * 90_000.0).round() as i64;
        if ticks <= self.last_pts {
            ticks = self.last_pts + 1;
        }
        self.last_pts = ticks;
        self.frame.set_pts(Some(ticks));
        match &self.upload {
            Some(pool) => send_uploaded(&mut self.venc, pool, &self.frame)?,
            None => self.venc.send_frame(&self.frame).ctx("encode video frame")?,
        }
        self.frames += 1;
        self.drain_video()
    }

    fn convert(&mut self, fmt: ff::format::Pixel, data: &[u8], stride: usize) -> Result<()> {
        let (w, h) = (self.frame.width(), self.frame.height());
        if self.scaler.as_ref().is_none_or(|(_, f)| *f != fmt) {
            let ctx = ff::software::scaling::Context::get(fmt, w, h, ff::format::Pixel::NV12, w, h, ff::software::scaling::Flags::BILINEAR)
                .ctx("create colour converter")?;
            unsafe {
                // RGB → BT.709 limited-range YUV, matching the stream's colour tags.
                let coefs = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
                sys::sws_setColorspaceDetails(ctx.as_ptr() as *mut _, coefs, 1, coefs, 0, 0, 1 << 16, 1 << 16);
            }
            self.scaler = Some((ctx, fmt));
        }
        let mut src = ff::frame::Video::new(fmt, w, h);
        copy_plane(&mut src, 0, data, stride, w as usize * 4, h as usize)?;
        let (scaler, _) = self.scaler.as_mut().unwrap();
        scaler.run(&src, &mut self.frame).ctx("convert to NV12")?;
        Ok(())
    }

    fn drain_video(&mut self) -> Result<()> {
        let mut pkt = ff::Packet::empty();
        while self.venc.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(self.v_index);
            // Variable frame rate: give every packet the nominal duration so the muxer knows how
            // long the last frame lasts (otherwise the edit list cuts it off).
            if pkt.duration() <= 0 {
                pkt.set_duration(self.frame_ticks);
            }
            pkt.rescale_ts(self.v_tb, self.v_stream_tb);
            pkt.write_interleaved(&mut self.octx).ctx("write video packet")?;
        }
        Ok(())
    }

    /// Appends interleaved float samples at the configured rate and channel count.
    pub fn write_audio(&mut self, samples: &[f32]) -> Result<()> {
        let Some(a) = self.audio.as_mut() else { return Ok(()) };
        a.fifo.extend_from_slice(samples);
        while a.fifo.len() >= a.frame_size * a.channels {
            Self::encode_audio_frame(a, &mut self.octx, a.frame_size)?;
        }
        Ok(())
    }

    fn encode_audio_frame(a: &mut AudioOut, octx: &mut ff::format::context::Output, n: usize) -> Result<()> {
        let mut frame = ff::frame::Audio::new(ff::format::Sample::F32(ff::format::sample::Type::Planar), n, ff::ChannelLayout::default(a.channels as i32));
        let take = (n * a.channels).min(a.fifo.len());
        for ch in 0..a.channels {
            let plane = frame.plane_mut::<f32>(ch);
            for (i, s) in plane.iter_mut().enumerate().take(n) {
                let idx = i * a.channels + ch;
                *s = if idx < take { a.fifo[idx] } else { 0.0 };
            }
        }
        a.fifo.drain(..take);
        frame.set_pts(Some(a.next_pts));
        frame.set_rate(a.enc.rate());
        a.next_pts += n as i64;
        a.enc.send_frame(&frame).ctx("encode audio frame")?;
        let mut pkt = ff::Packet::empty();
        while a.enc.receive_packet(&mut pkt).is_ok() {
            pkt.set_stream(a.index);
            pkt.rescale_ts(a.tb, a.stream_tb);
            pkt.write_interleaved(octx).ctx("write audio packet")?;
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
        self.venc.send_eof().ctx("flush video")?;
        self.drain_video()?;
        if let Some(a) = self.audio.as_mut() {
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

fn copy_plane(frame: &mut ff::frame::Video, plane: usize, src: &[u8], src_stride: usize, row_bytes: usize, rows: usize) -> Result<()> {
    let dst_stride = frame.stride(plane);
    if src.len() < src_stride * (rows.saturating_sub(1)) + row_bytes || row_bytes > dst_stride {
        return Err(MediaError::Other(format!("plane {plane}: {} bytes is too small for {rows} rows of {row_bytes}", src.len())));
    }
    let dst = frame.data_mut(plane);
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
    loop {
        let mut pkt = ff::Packet::empty();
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
