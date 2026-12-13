//! Media I/O on FFmpeg's libraries (an LGPL-2.1+ build, dynamically linked; see
//! `scripts/ffmpeg/build-ffmpeg.sh`). H.264 and HEVC are only ever *encoded* by the operating
//! system's or the GPU's encoder (VideoToolbox, Media Foundation, NVENC, AMF, VA-API); no software
//! H.264/HEVC encoder ships in the app. Computers without one record Motion JPEG (FFmpeg's own,
//! royalty-free) and can export H.264 through Cisco's OpenH264, which the person downloads from
//! Cisco when they ask for it ([`openh264`], `docs/openh264.md`).
//!
//! - [`encode::Mp4Writer`]: NV12/BGRA frames + float audio in, MP4 out.
//! - [`decode::VideoDecoder`]: seekable, hardware-accelerated where available, NV12 out.
//! - [`audio`]: streaming audio reader (any format FFmpeg reads → 48 kHz float) and WAV writer.
//! - [`gif::GifWriter`]: palette-quantized animated GIFs.
//! - [`color`]: YCbCr conversions between JPEG's colour space and the compositor's.

pub mod audio;
pub mod color;
pub mod decode;
pub mod encode;
pub mod gif;
mod hw;
pub mod openh264;

pub use ffmpeg_next as ff;

#[derive(Debug, thiserror::Error)]
pub enum MediaError {
    #[error("ffmpeg: {context}: {source}")]
    Ffmpeg { context: String, source: ff::Error },
    #[error("no working {0} encoder on this computer")]
    NoEncoder(&'static str),
    #[error("{0}")]
    Other(String),
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, MediaError>;

pub(crate) trait Context<T> {
    fn ctx(self, what: impl Into<String>) -> Result<T>;
}

impl<T> Context<T> for std::result::Result<T, ff::Error> {
    fn ctx(self, what: impl Into<String>) -> Result<T> {
        self.map_err(|source| MediaError::Ffmpeg { context: what.into(), source })
    }
}

/// Initializes FFmpeg once and quiets its logging (errors still surface as `Result`s).
pub fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let _ = ff::init();
        let level = if std::env::var_os("DOLLYSCOPE_FFMPEG_LOG").is_some() { ff::log::Level::Verbose } else { ff::log::Level::Error };
        ff::log::set_level(level);
    });
}

/// FFmpeg version string, for the About box and the third-party notices.
pub fn ffmpeg_version() -> String {
    init();
    let v = unsafe { ffmpeg_sys_next::avcodec_version() };
    format!("libavcodec {}.{}.{}", v >> 16, (v >> 8) & 0xff, v & 0xff)
}

/// Owned `SwsContext` supporting FFmpeg slice multithreading (`threads > 1`) for fast 4K colour
/// conversions without intermediate `AVFrame` allocations.
pub(crate) struct SwsScaler(*mut ffmpeg_sys_next::SwsContext);

unsafe impl Send for SwsScaler {}

impl Drop for SwsScaler {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ffmpeg_sys_next::sws_freeContext(self.0) };
        }
    }
}

impl SwsScaler {
    pub(crate) fn new(
        src_fmt: ff::format::Pixel,
        src_w: u32,
        src_h: u32,
        dst_fmt: ff::format::Pixel,
        dst_w: u32,
        dst_h: u32,
        flags: i32,
        threads: usize,
    ) -> Result<Self> {
        use ffmpeg_sys_next as sys;
        let try_init = |n_threads: usize| -> *mut sys::SwsContext {
            unsafe {
                let ctx = sys::sws_alloc_context();
                if ctx.is_null() {
                    return std::ptr::null_mut();
                }
                let src_av: sys::AVPixelFormat = src_fmt.into();
                let dst_av: sys::AVPixelFormat = dst_fmt.into();
                sys::av_opt_set_int(ctx.cast(), c"srcw".as_ptr(), src_w as i64, 0);
                sys::av_opt_set_int(ctx.cast(), c"srch".as_ptr(), src_h as i64, 0);
                sys::av_opt_set_int(ctx.cast(), c"src_format".as_ptr(), src_av as i64, 0);
                sys::av_opt_set_int(ctx.cast(), c"dstw".as_ptr(), dst_w as i64, 0);
                sys::av_opt_set_int(ctx.cast(), c"dsth".as_ptr(), dst_h as i64, 0);
                sys::av_opt_set_int(ctx.cast(), c"dst_format".as_ptr(), dst_av as i64, 0);
                sys::av_opt_set_int(ctx.cast(), c"sws_flags".as_ptr(), flags as i64, 0);
                if n_threads > 1 {
                    sys::av_opt_set_int(ctx.cast(), c"threads".as_ptr(), n_threads as i64, 0);
                }
                if sys::sws_init_context(ctx, std::ptr::null_mut(), std::ptr::null_mut()) < 0 {
                    sys::sws_freeContext(ctx);
                    return std::ptr::null_mut();
                }
                ctx
            }
        };
        let mut ctx = try_init(threads);
        if ctx.is_null() && threads > 1 {
            ctx = try_init(1);
        }
        if ctx.is_null() {
            return Err(MediaError::Other("create colour converter failed".into()));
        }
        Ok(Self(ctx))
    }

    #[inline]
    pub(crate) fn as_mut_ptr(&mut self) -> *mut ffmpeg_sys_next::SwsContext {
        self.0
    }
}

pub(crate) fn sws_threads_for(w: u32, h: u32) -> usize {
    if (w as u64) * (h as u64) >= 640 * 360 {
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).clamp(2, 4)
    } else {
        1
    }
}
