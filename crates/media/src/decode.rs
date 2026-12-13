//! Seekable video decoding to NV12, hardware-accelerated where the OS offers it. Whatever the
//! source's colour space (Motion JPEG is full-range BT.601), frames come out as the BT.709
//! limited-range NV12 the compositor samples.

use std::path::Path;

use ffmpeg_sys_next as sys;

use crate::color::{self, Matrix, YuvMap, YuvSpace};
use crate::ff::packet::Mut as _;
use crate::{Context, MediaError, Result, SwsScaler, ff, hw, init, sws_threads_for};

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
    scaler: Option<(SwsScaler, ff::format::Pixel, u32, u32, YuvSpace)>,
    decoded_scratch: ff::frame::Video,
    best_raw: ff::frame::Video,
    sw_scratch: ff::frame::Video,
    pkt_scratch: ff::Packet,
    spares: Vec<DecodedFrame>,
    eof: bool,
    position: f64,
    /// `frame_at` state: `(generation_id, frame)` on screen and the first frame after it.
    current: Option<(u64, DecodedFrame)>,
    ahead: Option<(u64, DecodedFrame)>,
    next_gen: u64,
    hw_used: bool,
}

unsafe impl Send for VideoDecoder {}

impl VideoDecoder {
    pub fn open(path: &Path) -> Result<Self> {
        match Self::open_with(path, true) {
            Ok(dec) => Ok(dec),
            Err(hw_err) => {
                log::warn!("hardware decoder open failed for {} ({hw_err}); falling back to software", path.display());
                Self::open_with(path, false)
            }
        }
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
            decoded_scratch: ff::frame::Video::empty(),
            best_raw: ff::frame::Video::empty(),
            sw_scratch: ff::frame::Video::empty(),
            pkt_scratch: ff::Packet::empty(),
            spares: Vec::with_capacity(2),
            eof: false,
            position: f64::NEG_INFINITY,
            current: None,
            ahead: None,
            next_gen: 1,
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
        let t = t.max(0.0);
        let stream_ts = if self.tb > 0.0 { ((t + self.start) / self.tb).round() as i64 } else { ((t + self.start) * sys::AV_TIME_BASE as f64) as i64 };
        let stream_idx = if self.tb > 0.0 { self.stream as i32 } else { -1 };
        let max_ts = if t <= 0.0 { i64::MAX } else { stream_ts };
        let r = unsafe { sys::avformat_seek_file(self.ictx.as_mut_ptr(), stream_idx, i64::MIN, stream_ts, max_ts, 0) };
        if r < 0 {
            let r2 = unsafe { sys::avformat_seek_file(self.ictx.as_mut_ptr(), stream_idx, i64::MIN, stream_ts, i64::MAX, 0) };
            if r2 < 0 {
                return Err(MediaError::Ffmpeg { context: "seek".into(), source: ff::Error::from(r2) });
            }
        }
        self.dec.flush();
        self.eof = false;
        self.position = f64::NEG_INFINITY;
        Ok(())
    }

    fn recycle(&mut self, frame: DecodedFrame) {
        if self.spares.len() < 2 {
            self.spares.push(frame);
        }
    }

    /// Decodes the next raw `AVFrame` into `self.decoded_scratch` and returns its presentation time
    /// without transferring from GPU or color-converting (so skipped seek/speedup frames cost zero
    /// GPU→CPU downloads or pixel conversions).
    fn decode_raw(&mut self) -> Result<Option<f64>> {
        loop {
            if self.dec.receive_frame(&mut self.decoded_scratch).is_ok() {
                let pts_raw = self.decoded_scratch.timestamp().or(self.decoded_scratch.pts()).unwrap_or(0);
                let pts = pts_raw as f64 * self.tb - self.start;
                self.position = pts;
                return Ok(Some(pts));
            }
            if self.eof {
                return Ok(None);
            }
            unsafe { sys::av_packet_unref(self.pkt_scratch.as_mut_ptr()) };
            match self.pkt_scratch.read(&mut self.ictx) {
                Ok(()) => {
                    if self.pkt_scratch.stream() == self.stream {
                        // A corrupt packet (a crash mid-recording) shouldn't end decoding.
                        if let Err(e) = self.dec.send_packet(&self.pkt_scratch) {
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

    /// The next frame in presentation order, or None at the end.
    pub fn next_frame(&mut self) -> Result<Option<DecodedFrame>> {
        let Some(pts) = self.decode_raw()? else { return Ok(None) };
        let frame = self.convert_from_decoded(pts)?;
        Ok(Some(frame))
    }

    fn alloc_gen(&mut self) -> u64 {
        let g = self.next_gen;
        self.next_gen = self.next_gen.wrapping_add(1).max(1);
        g
    }

    /// Returns `true` if `frame_ref_at(t)` will return immediately from the cached `current` frame
    /// without decoding or seeking.
    pub fn is_cached_at(&self, t: f64) -> bool {
        let half = if self.info.fps > 0.0 { 0.25 / self.info.fps } else { 0.004 };
        let due_pts = |pts: f64| pts <= t + half;
        if let (Some((_, cur)), Some((_, next))) = (&self.current, &self.ahead)
            && due_pts(cur.pts)
            && !due_pts(next.pts)
        {
            return true;
        }
        self.eof && self.ahead.is_none() && self.current.as_ref().is_some_and(|(_, cur)| due_pts(cur.pts))
    }

    /// Borrows the frame showing at `t` (the last one with pts ≤ t) along with a monotonic frame
    /// ID that stays unchanged while the same decoded frame remains active. Decodes forward from
    /// the current position when `t` is a little ahead (playback, short scrubs) and seeks otherwise.
    pub fn frame_ref_at(&mut self, t: f64) -> Result<Option<(&DecodedFrame, u64)>> {
        let half = if self.info.fps > 0.0 { 0.25 / self.info.fps } else { 0.004 };
        let due_pts = |pts: f64| pts <= t + half;
        // Still showing the current frame: the next one isn't due yet.
        if let (Some((_, cur)), Some((_, next))) = (&self.current, &self.ahead)
            && due_pts(cur.pts)
            && !due_pts(next.pts)
        {
            return Ok(self.current.as_ref().map(|(g, f)| (f, *g)));
        }
        // Past EOF (e.g., shorter camera track or static tail): keep holding the final frame
        // instead of re-seeking and re-decoding the last GOP on every tick.
        if self.eof
            && self.ahead.is_none()
            && let Some((_, cur)) = &self.current
            && due_pts(cur.pts)
        {
            return Ok(self.current.as_ref().map(|(g, f)| (f, *g)));
        }
        let behind = self.current.as_ref().is_some_and(|(_, c)| !due_pts(c.pts));
        let far = self.current.as_ref().is_none_or(|(_, c)| t - c.pts > 1.5) && self.ahead.as_ref().is_none_or(|(_, a)| t - a.pts > 1.5);
        if behind || far {
            self.seek(t)?;
            if let Some((_, old)) = self.current.take() {
                self.recycle(old);
            }
            if let Some((_, old)) = self.ahead.take() {
                self.recycle(old);
            }
        }
        if let Some((ng, next)) = self.ahead.take() {
            if due_pts(next.pts) {
                if let Some((_, old)) = self.current.replace((ng, next)) {
                    self.recycle(old);
                }
            } else {
                self.ahead = Some((ng, next));
                return Ok(self.current.as_ref().or(self.ahead.as_ref()).map(|(g, f)| (f, *g)));
            }
        }
        // Decode raw frames until we pass `t`, moving only the latest due raw frame into `best_raw`
        // so intermediate skipped frames never trigger GPU downloads or pixel conversions.
        let mut best_pts: Option<f64> = None;
        let mut ahead_pts: Option<f64> = None;
        while let Some(pts) = self.decode_raw()? {
            if due_pts(pts) {
                unsafe {
                    sys::av_frame_unref(self.best_raw.as_mut_ptr());
                    sys::av_frame_move_ref(self.best_raw.as_mut_ptr(), self.decoded_scratch.as_mut_ptr());
                }
                best_pts = Some(pts);
            } else {
                ahead_pts = Some(pts);
                break;
            }
        }
        if let Some(pts) = ahead_pts {
            let f = self.convert_from_decoded(pts)?;
            let g = self.alloc_gen();
            if let Some((_, old)) = self.ahead.replace((g, f)) {
                self.recycle(old);
            }
        }
        if let Some(pts) = best_pts {
            unsafe {
                sys::av_frame_unref(self.decoded_scratch.as_mut_ptr());
                sys::av_frame_move_ref(self.decoded_scratch.as_mut_ptr(), self.best_raw.as_mut_ptr());
            }
            let f = self.convert_from_decoded(pts)?;
            let g = self.alloc_gen();
            if let Some((_, old)) = self.current.replace((g, f)) {
                self.recycle(old);
            }
        }
        Ok(self.current.as_ref().or(self.ahead.as_ref()).map(|(g, f)| (f, *g)))
    }

    /// Borrows the most recently selected frame and its monotonic ID without decoding.
    pub fn current_ref(&self) -> Option<(&DecodedFrame, u64)> {
        self.current.as_ref().or(self.ahead.as_ref()).map(|(g, f)| (f, *g))
    }

    /// The frame showing at `t` (the last one with pts ≤ t). Prefer [`VideoDecoder::frame_ref_at`]
    /// on hot paths to avoid cloning the frame buffers.
    pub fn frame_at(&mut self, t: f64) -> Result<Option<DecodedFrame>> {
        Ok(self.frame_ref_at(t)?.map(|(f, _)| f.clone()))
    }

    fn convert_from_decoded(&mut self, pts: f64) -> Result<DecodedFrame> {
        // Read colour metadata BEFORE hardware transfer (`av_hwframe_transfer_data` drops props).
        let src_range = self.decoded_scratch.color_range();
        let src_space = self.decoded_scratch.color_space();
        // Hardware frames come back to system memory first, reusing `sw_scratch` across frames.
        let frame: &ff::frame::Video = if self.hw_fmt.is_some_and(|f| unsafe { (*self.decoded_scratch.as_ptr()).format } == f as i32) {
            self.hw_used = true;
            unsafe {
                let sw = self.sw_scratch.as_mut_ptr();
                let hw = self.decoded_scratch.as_ptr();
                let mut r = if !(*sw).buf[0].is_null()
                    && (*sw).width == (*hw).width
                    && (*sw).height == (*hw).height
                    && sys::av_frame_is_writable(sw) != 0
                {
                    sys::av_hwframe_transfer_data(sw, hw, 0)
                } else {
                    -1
                };
                if r < 0 {
                    sys::av_frame_unref(sw);
                    r = sys::av_hwframe_transfer_data(sw, hw, 0);
                }
                if r < 0 {
                    return Err(MediaError::Ffmpeg { context: "download hardware frame".into(), source: ff::Error::from(r) });
                }
            }
            &self.sw_scratch
        } else {
            &self.decoded_scratch
        };
        let (w, h) = (frame.width(), frame.height());
        let (cw_bytes, ch) = ((w.div_ceil(2) * 2) as usize, h.div_ceil(2) as usize);
        let y_len = (w * h) as usize;
        let uv_len = cw_bytes * ch;
        let mut out = self.spares.pop().unwrap_or_default();
        out.pts = pts;
        out.width = w;
        out.height = h;
        out.y.resize(y_len, 0);
        out.uv.resize(uv_len, 0);

        let fmt = frame.format();
        let space = source_space_with_props(fmt, src_range, src_space, frame);
        let map = YuvMap::new(space, YuvSpace::VIDEO);
        let even = w % 2 == 0 && h % 2 == 0;
        if fmt == ff::format::Pixel::NV12 && even {
            if map.is_identity() {
                unpack(frame, 0, &mut out.y, w as usize, h as usize);
                unpack(frame, 1, &mut out.uv, w as usize, h as usize / 2);
            } else {
                color::nv12_to_nv12(&map, w as usize, h as usize, (frame.data(0), frame.stride(0)), (frame.data(1), frame.stride(1)), &mut out.y, &mut out.uv);
            }
        } else if matches!(fmt, ff::format::Pixel::YUV420P | ff::format::Pixel::YUVJ420P) && even {
            // Software H.264 (a plain re-interleave) and Motion JPEG (full-range BT.601).
            let src = [0, 1, 2].map(|i| (frame.data(i), frame.stride(i)));
            color::i420_to_nv12(&map, w as usize, h as usize, src, &mut out.y, &mut out.uv);
        } else {
            // Anything else (4:2:2 JPEG, 10-bit, odd sizes): multithreaded swscale directly into out.
            if self.scaler.as_ref().is_none_or(|(_, f, sw_, sh, sp)| *f != fmt || *sw_ != w || *sh != h || *sp != space) {
                let mut scaler =
                    SwsScaler::new(fmt, w, h, ff::format::Pixel::NV12, w, h, ff::software::scaling::Flags::BILINEAR.bits(), sws_threads_for(w, h))?;
                unsafe {
                    let src = sys::sws_getCoefficients(if space.matrix == Matrix::Bt601 { sys::SWS_CS_ITU601 } else { sys::SWS_CS_ITU709 });
                    let dst = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
                    sys::sws_setColorspaceDetails(scaler.as_mut_ptr(), src, i32::from(space.full_range), dst, 0, 0, 1 << 16, 1 << 16);
                }
                self.scaler = Some((scaler, fmt, w, h, space));
            }
            let scaler = &mut self.scaler.as_mut().unwrap().0;
            let r = unsafe {
                let src_f = frame.as_ptr();
                let dst_ptrs = [out.y.as_mut_ptr(), out.uv.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut()];
                let dst_strides = [w as i32, cw_bytes as i32, 0, 0];
                sys::sws_scale(
                    scaler.as_mut_ptr(),
                    (*src_f).data.as_ptr() as *const *const u8,
                    (*src_f).linesize.as_ptr(),
                    0,
                    h as i32,
                    dst_ptrs.as_ptr(),
                    dst_strides.as_ptr(),
                )
            };
            if r <= 0 {
                return Err(MediaError::Other("convert to NV12 failed".into()));
            }
        }
        Ok(out)
    }
}

/// The colour space a decoded picture is in. JPEG is full range, and BT.601 unless tagged
/// otherwise; untagged video is taken to be BT.709 (our recordings are, and always tagged).
fn source_space_with_props(fmt: ff::format::Pixel, range: ff::color::Range, space: ff::color::Space, sw_frame: &ff::frame::Video) -> YuvSpace {
    use ff::format::Pixel;
    let range = if range == ff::color::Range::Unspecified { sw_frame.color_range() } else { range };
    let space = if space == ff::color::Space::Unspecified { sw_frame.color_space() } else { space };
    let full = range == ff::color::Range::JPEG || matches!(fmt, Pixel::YUVJ420P | Pixel::YUVJ422P | Pixel::YUVJ444P | Pixel::YUVJ440P | Pixel::YUVJ411P);
    let matrix = match space {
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
    if stride == row_bytes {
        out[..row_bytes * rows].copy_from_slice(&data[..row_bytes * rows]);
        return;
    }
    for r in 0..rows {
        let src = &data[r * stride..r * stride + row_bytes];
        out[r * row_bytes..(r + 1) * row_bytes].copy_from_slice(src);
    }
}

/// Reads one frame near `t` as RGBA, scaled to fit `max_w × max_h` (thumbnails).
pub fn thumbnail_rgba(path: &Path, t: f64, max_w: u32, max_h: u32) -> Result<(u32, u32, Vec<u8>)> {
    let mut dec = VideoDecoder::open(path)?;
    if dec.frame_ref_at(t)?.is_none() {
        let _ = dec.frame_ref_at(0.0)?;
    }
    let (f, _) = dec.current_ref().ok_or_else(|| MediaError::Other("no frames".into()))?;
    let scale = (max_w as f64 / f.width as f64).min(max_h as f64 / f.height as f64).min(1.0);
    let (tw, th) = (((f.width as f64 * scale) as u32).max(2) & !1, ((f.height as f64 * scale) as u32).max(2) & !1);
    let mut ctx =
        ff::software::scaling::Context::get(ff::format::Pixel::NV12, f.width, f.height, ff::format::Pixel::RGBA, tw, th, ff::software::scaling::Flags::AREA)
            .ctx("thumbnail scaler")?;
    let mut rgba = vec![0u8; (tw * th * 4) as usize];
    unsafe {
        let coefs = sys::sws_getCoefficients(sys::SWS_CS_ITU709);
        sys::sws_setColorspaceDetails(ctx.as_mut_ptr(), coefs, 0, coefs, 1, 0, 1 << 16, 1 << 16);
        let src_ptrs = [f.y.as_ptr(), f.uv.as_ptr(), std::ptr::null(), std::ptr::null()];
        let src_strides = [f.width as i32, f.width as i32, 0, 0];
        let dst_ptrs = [rgba.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()];
        let dst_strides = [(tw * 4) as i32, 0, 0, 0];
        let r = sys::sws_scale(ctx.as_mut_ptr(), src_ptrs.as_ptr(), src_strides.as_ptr(), 0, f.height as i32, dst_ptrs.as_ptr(), dst_strides.as_ptr());
        if r <= 0 {
            return Err(MediaError::Other("scale thumbnail failed".into()));
        }
    }
    Ok((tw, th, rgba))
}
