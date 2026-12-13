//! Hardware device contexts: decode acceleration (VideoToolbox, D3D11VA/DXVA2, VA-API, CUDA) and
//! upload for encoders that only take GPU frames (VA-API).

use std::ffi::c_void;
use std::ptr;

use ffmpeg_sys_next as sys;
use sys::{AVHWDeviceType, AVPixelFormat};

/// Device types to try for decoding, most preferred first.
pub(crate) fn decode_device_types() -> &'static [AVHWDeviceType] {
    #[cfg(target_os = "macos")]
    {
        &[AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX]
    }
    #[cfg(target_os = "windows")]
    {
        &[AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA, AVHWDeviceType::AV_HWDEVICE_TYPE_DXVA2]
    }
    #[cfg(target_os = "linux")]
    {
        &[AVHWDeviceType::AV_HWDEVICE_TYPE_VAAPI, AVHWDeviceType::AV_HWDEVICE_TYPE_CUDA]
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        &[]
    }
}

/// An owned `AVBufferRef` (device or frames context).
pub(crate) struct BufferRef(pub *mut sys::AVBufferRef);

unsafe impl Send for BufferRef {}

impl Drop for BufferRef {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { sys::av_buffer_unref(&mut self.0) };
        }
    }
}

pub(crate) fn create_device(kind: AVHWDeviceType) -> Option<BufferRef> {
    let mut dev: *mut sys::AVBufferRef = ptr::null_mut();
    let r = unsafe { sys::av_hwdevice_ctx_create(&mut dev, kind, ptr::null(), ptr::null_mut(), 0) };
    if r < 0 || dev.is_null() { None } else { Some(BufferRef(dev)) }
}

/// The pixel format a decoder outputs on `kind`, if the codec supports it.
pub(crate) fn hw_pix_fmt(codec: *const sys::AVCodec, kind: AVHWDeviceType) -> Option<AVPixelFormat> {
    let mut i = 0;
    loop {
        let cfg = unsafe { sys::avcodec_get_hw_config(codec, i) };
        if cfg.is_null() {
            return None;
        }
        let cfg = unsafe { &*cfg };
        if cfg.methods & (sys::AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32) != 0 && cfg.device_type == kind {
            return Some(cfg.pix_fmt);
        }
        i += 1;
    }
}

/// `get_format` callback: picks the hardware format stored in `opaque`, else FFmpeg's default
/// (software) choice so decoding still works when the hardware declines a stream.
pub(crate) unsafe extern "C" fn get_hw_format(ctx: *mut sys::AVCodecContext, fmts: *const AVPixelFormat) -> AVPixelFormat {
    unsafe {
        let want = (*ctx).opaque as isize as i32;
        let mut p = fmts;
        while *p != AVPixelFormat::AV_PIX_FMT_NONE {
            if *p as i32 == want {
                return *p;
            }
            p = p.add(1);
        }
        sys::avcodec_default_get_format(ctx, fmts)
    }
}

/// Attaches the first working hardware device to a decoder context before it's opened. Returns
/// the device (kept alive by the decoder) and the hardware pixel format.
pub(crate) fn attach_decoder(ctx: *mut sys::AVCodecContext, codec: *const sys::AVCodec) -> Option<(BufferRef, AVPixelFormat)> {
    if std::env::var_os("DOLLYSCOPE_NO_HWDEC").is_some() {
        return None;
    }
    for &kind in decode_device_types() {
        let Some(fmt) = hw_pix_fmt(codec, kind) else { continue };
        let Some(dev) = create_device(kind) else { continue };
        unsafe {
            (*ctx).hw_device_ctx = sys::av_buffer_ref(dev.0);
            (*ctx).opaque = fmt as i32 as isize as *mut c_void;
            (*ctx).get_format = Some(get_hw_format);
        }
        return Some((dev, fmt));
    }
    None
}

/// A frames pool for encoders that take GPU frames (VA-API): upload NV12 then encode.
pub(crate) struct UploadPool {
    pub frames: BufferRef,
    pub _device: BufferRef,
    pub hw_format: AVPixelFormat,
    /// Reusable hardware frame wrapper so `send_uploaded` never allocates/frees an AVFrame per frame.
    pub hw_frame: crate::ff::frame::Video,
}

pub(crate) fn upload_pool(kind: AVHWDeviceType, hw_format: AVPixelFormat, width: u32, height: u32) -> Option<UploadPool> {
    let device = create_device(kind)?;
    unsafe {
        let frames = sys::av_hwframe_ctx_alloc(device.0);
        if frames.is_null() {
            return None;
        }
        let fc = (*frames).data as *mut sys::AVHWFramesContext;
        (*fc).format = hw_format;
        (*fc).sw_format = AVPixelFormat::AV_PIX_FMT_NV12;
        (*fc).width = width as i32;
        (*fc).height = height as i32;
        // No B-frames (`max_b_frames = 0`), so 6 GPU surfaces suffice (saves ~125 MB VRAM at 4K).
        (*fc).initial_pool_size = 6;
        let frames = BufferRef(frames);
        if sys::av_hwframe_ctx_init(frames.0) < 0 {
            return None;
        }
        Some(UploadPool { frames, _device: device, hw_format, hw_frame: crate::ff::frame::Video::empty() })
    }
}
