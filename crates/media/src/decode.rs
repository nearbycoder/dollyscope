//! Seekable video decoding to NV12, hardware-accelerated where the OS offers it. Whatever the
//! source's colour space (Motion JPEG is full-range BT.601), frames come out as the BT.709
//! limited-range NV12 the compositor samples.

use std::path::Path;

use ffmpeg_sys_next as sys;

use crate::color::{self, Matrix, YuvMap, YuvSpace};
use crate::{Context, MediaError, Result, ff, hw, init};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    /// Seconds (0 when unknown).
    pub duration: f64,
    /// Average frame rate (0 when unknown).
    pub fps: f64,
}

/// A decoded picture: tightly packed NV12 planes.
#[derive(Debug, Clone, Default)]
pub struct DecodedFrame {
    pub pts: f64,
    pub width: u32,
    pub height: u32,
    /// `width × height` luma bytes.
    pub y: Vec<u8>,
    /// `width × height / 2` interleaved chroma bytes (Cb, Cr).
    pub uv: Vec<u8>,
}

impl DecodedFrame {
    /// A solid black frame (for gaps).
    pub fn black(width: u32, height: u32) -> Self {
        Self { pts: 0.0, width, height, y: vec![16; (width * height) as usize], uv: vec![128; (width * height / 2) as usize] }
    }
}

pub struct VideoDecoder {
    ictx: ff::format::context::Input,
    stream: usize,
    tb: f64,
    start: f64,
    dec: ff::decoder::Video,
    _hw: Option<hw::BufferRef>,
    hw_fmt: Option<sys::AVPixelFormat>,
    info: VideoInfo,
    scaler: Option<(ff::software::scaling::Context, ff::format::Pixel, u32, u32, YuvSpace)>,
    eof: bool,
    position: f64,
    /// `frame_at` state: the frame on screen and the first frame after it.
    current: Option<DecodedFrame>,
    ahead: Option<DecodedFrame>,
    hw_used: bool,
}

unsafe impl Send for VideoDecoder {}

impl VideoDecoder {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with(path, true)
    }

    pub fn open_with(path: &Path, hardware: bool) -> Result<Self> {
        init();
        let ictx = ff::format::input(&path).ctx(format!("open {}", path.display()))?;
        let st = ictx.streams().best(ff::media::Type::Video).ok_or_else(|| MediaError::Other(format!("{} has no video", path.display())))?;
        let stream = st.index();
        let tb = f64::from(st.time_base());
        let start = if st.start_time() == sys::AV_NOPTS_VALUE { 0.0 } else { st.start_time() as f64 * tb };
        let fps = {
            let r = st.avg_frame_rate();
            if r.denominator() != 0 { f64::from(r) } else { 0.0 }
        };
        let duration = if st.duration() > 0 {
            st.duration() as f64 * tb
        } else if ictx.duration() > 0 {
            ictx.duration() as f64 / sys::AV_TIME_BASE as f64
        } else {
            0.0
        };
        let mut ctx = ff::codec::context::Context::from_parameters(st.parameters()).ctx("decoder parameters")?;
        let codec = unsafe { sys::avcodec_find_decoder((*st.parameters().as_ptr()).codec_id) };
        let mut hwdev = None;
        let mut hw_fmt = None;
        if hardware
            && !codec.is_null()
            && let Some((dev, fmt)) = hw::attach_decoder(unsafe { ctx.as_mut_ptr() }, codec)
        {
            hwdev = Some(dev);
            hw_fmt = Some(fmt);
        }
        if hwdev.is_none() {
            ctx.set_threading(ff::threading::Config { kind: ff::threading::Type::Frame, count: 0 });
        }
        let dec = ctx.decoder().video().ctx("open video decoder")?;
        let info = VideoInfo { width: dec.width(), height: dec.height(), duration, fps };
        Ok(Self {
            ictx,
            stream,
            tb,
            start,
            dec,
            _hw: hwdev,
            hw_fmt,
            info,
            scaler: None,
            eof: false,
            position: f64::NEG_INFINITY,
            current: None,
            ahead: None,
            hw_used: false,
        })
    }

    pub fn info(&self) -> VideoInfo {
        self.info
    }

    /// Whether frames are coming from a hardware decoder.
    pub fn is_hardware(&self) -> bool {
        self.hw_used
    }

    /// Jumps to the keyframe at or before `t` seconds; the next frames decode from there.
    pub fn seek(&mut self, t: f64) -> Result<()> {
        let ts = ((t + self.start).max(0.0) * sys::AV_TIME_BASE as f64) as i64;
        self.ictx.seek(ts, ..ts).ctx("seek")?;
        self.dec.flush();
        self.eof = false;
        self.position = f64::NEG_INFINITY;
        Ok(())
    }

    /// The next frame in presentation order, or None at the end.
    pub fn next_frame(&mut self) -> Result<Option<DecodedFrame>> {
        let mut decoded = ff::frame::Video::empty();
        loop {
            if self.dec.receive_frame(&mut decoded).is_ok() {
                let frame = self.convert_nv12(&decoded)?;
                self.position = frame.pts;
                return Ok(Some(frame));
            }
            if self.eof {
                return Ok(None);
            }
            let mut pkt = ff::Packet::empty();
            match pkt.read(&mut self.ictx) {
                Ok(()) => {
                    if pkt.stream() == self.stream {
                        // A corrupt packet (a crash mid-recording) shouldn't end decoding.
                        if let Err(e) = self.dec.send_packet(&pkt) {
                            log::debug!("skipping bad packet: {e}");
                        }
                    }
                }
                Err(ff::Error::Eof) => {
                    self.eof = true;
                    let _ = self.dec.send_eof();
                }
                Err(e) => {
                    // Truncated files end in errors; treat as the end.
                    log::debug!("read error, treating as end: {e}");
                    self.eof = true;
                    let _ = self.dec.send_eof();
                }
            }
        }
    }

    /// The frame showing at `t` (the last one with pts ≤ t). Decodes forward from the current
    /// position when `t` is a little ahead (playback, short scrubs) and seeks otherwise.
    pub fn frame_at(&mut self, t: f64) -> Result<Option<DecodedFrame>> {
        let half = if self.info.fps > 0.0 { 0.25 / self.info.fps } else { 0.004 };
        let due = |f: &DecodedFrame| f.pts <= t + half;
        // Still showing the current frame: the next one isn't due yet.
        if let (Some(cur), Some(next)) = (&self.current, &self.ahead)
            && due(cur)
            && !due(next)
        {
            return Ok(Some(cur.clone()));
        }
        let behind = self.current.as_ref().is_some_and(|c| !due(c));
        let far = self.current.as_ref().is_none_or(|c| t - c.pts > 1.5) && self.ahead.as_ref().is_none_or(|a| t - a.pts > 1.5);
        if behind || far {
            self.seek(t)?;
            self.current = None;
            self.ahead = None;
        }
        if let Some(next) = self.ahead.take() {
            if due(&next) {
                self.current = Some(next);
            } else {
                self.ahead = Some(next);
                return Ok(self.current.clone().or_else(|| self.ahead.clone()));
            }
        }
        while let Some(f) = self.next_frame()? {
            if due(&f) {
                self.current = Some(f);
            } else {
                self.ahead = Some(f);
                break;
            }
        }
        Ok(self.current.clone().or_else(|| self.ahead.clone()))
    }

    fn convert_nv12(&mut self, src: &ff::frame::Video) -> Result<DecodedFrame> {
        let pts_raw = src.timestamp().or(src.pts()).unwrap_or(0);
        let pts = pts_raw as f64 * self.tb - self.start;
        // Hardware frames come back to system memory first.
        let mut sw;
        let frame: &ff::frame::Video = if self.hw_fmt.is_some_and(|f| unsafe { (*src.as_ptr()).format } == f as i32) {
            self.hw_used = true;
            sw = ff::frame::Video::empty();
            let r = unsafe { sys::av_hwframe_transfer_data(sw.as_mut_ptr(), src.as_ptr(), 0) };
            if r < 0 {
                return Err(MediaError::Ffmpeg { context: "download hardware frame".into(), source: ff::Error::from(r) });
            }
            &sw
        } else {
            src
        };
        let (w, h) = (frame.width(), frame.height());
        let mut out = DecodedFrame { pts, width: w, height: h, y: vec![0; (w * h) as usize], uv: vec![0; (w * h / 2) as usize] };
        let fmt = frame.format();
        let space = source_space(frame);
        let map = YuvMap::new(space, YuvSpace::VIDEO);
        let even = w % 2 == 0 && h % 2 == 0;
        if fmt == ff::format::Pixel::NV12 && map.is_identity() {
            unpack(frame, 0, &mut out.y, w as usize, h as usize);
            unpack(frame, 1, &mut out.uv, w as usize, h as usize / 2);
        } else if matches!(fmt, ff::format::Pixel::YUV420P | ff::format::Pixel::YUVJ420P) && even {
            // Software H.264 (a plain re-interleave) and Motion JPEG (full-range BT.601).
            let src = [0, 1, 2].map(|i| (frame.data(i), frame.stride(i)));
            color::i420_to_nv12(&map, w as usize, h as usize, src, &mut out.y, &mut out.uv);
        } else {
            // Anything else (4:2:2 JPEG, 10-bit, odd sizes): swscale, told both colour spaces.
            if self.scaler.as_ref().is_none_or(|(_, f, sw_, sh, sp)| *f != fmt || *sw_ != w || *sh != h || *sp != space) {
                let ctx = ff::software::scaling::Context::get(fmt, w, h, ff::format::Pixel::NV12, w, h, ff::software::scaling::Flags::POINT)
                    .ctx("create colour converter")?;
                unsafe {
                    let src = sys::sws_getCoefficients(if space.matrix == Matrix::Bt601 { sys::SWS_CS_ITU601 } else { sys::SWS_CS_ITU709 });
                    let dst = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
                    sys::sws_setColorspaceDetails(ctx.as_ptr() as *mut _, src, i32::from(space.full_range), dst, 0, 0, 1 << 16, 1 << 16);
                }
                self.scaler = Some((ctx, fmt, w, h, space));
            }
            let mut nv12 = ff::frame::Video::new(ff::format::Pixel::NV12, w, h);
            self.scaler.as_mut().unwrap().0.run(frame, &mut nv12).ctx("convert to NV12")?;
            unpack(&nv12, 0, &mut out.y, w as usize, h as usize);
            unpack(&nv12, 1, &mut out.uv, w as usize, h as usize / 2);
        }
        Ok(out)
    }
}

/// The colour space a decoded picture is in. JPEG is full range, and BT.601 unless tagged
/// otherwise; untagged video is taken to be BT.709 (our recordings are, and always tagged).
fn source_space(frame: &ff::frame::Video) -> YuvSpace {
    use ff::format::Pixel;
    let full = frame.color_range() == ff::color::Range::JPEG
        || matches!(frame.format(), Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P | Pixel::YUVJ440P | Pixel::YUVJ411P);
    let matrix = match frame.color_space() {
        ff::color::Space::BT709 => Matrix::Bt709,
        ff::color::Space::BT470BG | ff::color::Space::SMPTE170M | ff::color::Space::FCC => Matrix::Bt601,
        ff::color::Space::Unspecified if full => Matrix::Bt601,
        _ => Matrix::Bt709,
    };
    YuvSpace { matrix, full_range: full }
}

fn unpack(frame: &ff::frame::Video, plane: usize, out: &mut [u8], row_bytes: usize, rows: usize) {
    let stride = frame.stride(plane);
    let data = frame.data(plane);
    for r in 0..rows {
        let src = &data[r * stride..r * stride + row_bytes];
        out[r * row_bytes..(r + 1) * row_bytes].copy_from_slice(src);
    }
}

/// Reads one frame near `t` as RGBA, scaled to fit `max_w × max_h` (thumbnails).
pub fn thumbnail_rgba(path: &Path, t: f64, max_w: u32, max_h: u32) -> Result<(u32, u32, Vec<u8>)> {
    let mut dec = VideoDecoder::open(path)?;
    let f = dec.frame_at(t)?.or_else(|| dec.frame_at(0.0).ok().flatten()).ok_or_else(|| MediaError::Other("no frames".into()))?;
    let scale = (max_w as f64 / f.width as f64).min(max_h as f64 / f.height as f64).min(1.0);
    let (tw, th) = (((f.width as f64 * scale) as u32).max(2) & !1, ((f.height as f64 * scale) as u32).max(2) & !1);
    let mut src = ff::frame::Video::new(ff::format::Pixel::NV12, f.width, f.height);
    let (w, h) = (f.width as usize, f.height as usize);
    for (plane, data, rows) in [(0usize, &f.y, h), (1, &f.uv, h / 2)] {
        let stride = src.stride(plane);
        let dst = src.data_mut(plane);
        for r in 0..rows {
            dst[r * stride..r * stride + w].copy_from_slice(&data[r * w..(r + 1) * w]);
        }
    }
    let mut ctx =
        ff::software::scaling::Context::get(ff::format::Pixel::NV12, f.width, f.height, ff::format::Pixel::RGBA, tw, th, ff::software::scaling::Flags::AREA)
            .ctx("thumbnail scaler")?;
    unsafe {
        let coefs = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
        sys::sws_setColorspaceDetails(ctx.as_mut_ptr(), coefs, 0, coefs, 1, 0, 1 << 16, 1 << 16);
    }
    let mut dst = ff::frame::Video::new(ff::format::Pixel::RGBA, tw, th);
    ctx.run(&src, &mut dst).ctx("scale thumbnail")?;
    let mut rgba = vec![0u8; (tw * th * 4) as usize];
    unpack(&dst, 0, &mut rgba, tw as usize * 4, th as usize);
    Ok((tw, th, rgba))
}
