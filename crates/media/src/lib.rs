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
