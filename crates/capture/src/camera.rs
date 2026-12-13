//! Webcam capture (AVFoundation, Media Foundation or V4L2 through nokhwa) to `camera.mp4`, on the
//! recording clock. Frames arrive as YUYV, NV12 or MJPEG and are converted to NV12 here.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;

use media::encode::{Codec, Frame, Mp4Writer, VideoConfig, WriterOptions};
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};

use crate::input::TimeMap;
use crate::{CaptureError, Result, clock};

/// Names of the cameras the OS lists.
pub fn cameras() -> Vec<String> {
    nokhwa::query(nokhwa::utils::ApiBackend::Auto).map(|v| v.into_iter().map(|c| c.human_name()).collect()).unwrap_or_default()
}

/// YUYV (4:2:2 packed) → NV12. `w` and `h` must be even.
pub fn yuyv_to_nv12(src: &[u8], w: usize, h: usize, y: &mut Vec<u8>, uv: &mut Vec<u8>) {
    y.resize(w * h, 0);
    uv.resize(w * h / 2, 0);
    let src_row_bytes = w * 2;
    if src.len() < src_row_bytes * h {
        return;
    }
    for row_pair in 0..h / 2 {
        let r0 = row_pair * 2;
        let r1 = r0 + 1;
        let s0 = &src[r0 * src_row_bytes..(r0 + 1) * src_row_bytes];
        let s1 = &src[r1 * src_row_bytes..(r1 + 1) * src_row_bytes];
        let (y0_part, y1_part) = y[r0 * w..(r1 + 1) * w].split_at_mut(w);
        let uv_row = &mut uv[row_pair * w..(row_pair + 1) * w];
        for ((((yo0, yo1), uvo), p0), p1) in
            y0_part.chunks_exact_mut(2).zip(y1_part.chunks_exact_mut(2)).zip(uv_row.chunks_exact_mut(2)).zip(s0.chunks_exact(4)).zip(s1.chunks_exact(4))
        {
            yo0[0] = p0[0];
            yo0[1] = p0[2];
            yo1[0] = p1[0];
            yo1[1] = p1[2];
            uvo[0] = ((p0[1] as u16 + p1[1] as u16) >> 1) as u8;
            uvo[1] = ((p0[3] as u16 + p1[3] as u16) >> 1) as u8;
        }
    }
}

pub struct CameraCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<(u64, f64, f64, u32, u32)>>>,
    frames: Arc<AtomicU64>,
    pub path: PathBuf,
    pub name: String,
    /// What the track is encoded with, as recording metadata names it (`h264 (…)`, `mjpeg (mjpeg)`).
    pub codec: String,
}

impl CameraCapture {
    /// Opens the named camera (None/empty = the first) and starts writing `path`.
    pub fn start(name: Option<&str>, path: &Path, time: Arc<TimeMap>) -> Result<Self> {
        let index = match name.filter(|n| !n.is_empty()) {
            Some(n) => nokhwa::query(nokhwa::utils::ApiBackend::Auto)
                .ok()
                .and_then(|v| v.into_iter().find(|c| c.human_name() == n))
                .map(|c| c.index().clone())
                .unwrap_or(CameraIndex::Index(0)),
            None => CameraIndex::Index(0),
        };
        let stop = Arc::new(AtomicBool::new(false));
        let frames = Arc::new(AtomicU64::new(0));
        let (stop2, frames2, out) = (stop.clone(), frames.clone(), path.to_path_buf());
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("dollyscope-camera".into())
            .spawn(move || run(index, &out, time, stop2, frames2, ready_tx))
            .map_err(CaptureError::Io)?;
        match ready_rx.recv_timeout(std::time::Duration::from_secs(8)) {
            Ok(Ok((name, codec))) => Ok(Self { stop, thread: Some(thread), frames, path: path.to_path_buf(), name, codec }),
            Ok(Err(e)) => {
                stop.store(true, Ordering::Relaxed);
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err(CaptureError::Unavailable("the camera didn't start".into()))
            }
        }
    }

    pub fn frames(&self) -> u64 {
        self.frames.load(Ordering::Relaxed)
    }

    /// Stops; returns (frames, start offset in recording seconds, duration seconds, width, height).
    pub fn finish(mut self) -> Result<(u64, f64, f64, u32, u32)> {
        self.stop.store(true, Ordering::Relaxed);
        match self.thread.take() {
            Some(t) => t.join().map_err(|_| CaptureError::Failed("camera thread panicked".into()))?,
            None => Ok((0, 0.0, 0.0, 0, 0)),
        }
    }
}

impl Drop for CameraCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(
    index: CameraIndex,
    path: &Path,
    time: Arc<TimeMap>,
    stop: Arc<AtomicBool>,
    frames: Arc<AtomicU64>,
    ready: std::sync::mpsc::Sender<Result<(String, String)>>,
) -> Result<(u64, f64, f64, u32, u32)> {
    let want = RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(CameraFormat::new(Resolution::new(1280, 720), FrameFormat::YUYV, 30)));
    let mut cam = match nokhwa::Camera::new(index, want).and_then(|mut c| c.open_stream().map(|_| c)) {
        Ok(c) => c,
        Err(e) => {
            let err = CaptureError::Unavailable(format!("camera: {e}"));
            let _ = ready.send(Err(CaptureError::Unavailable(format!("camera: {e}"))));
            return Err(err);
        }
    };
    if stop.load(Ordering::Relaxed) {
        let _ = cam.stop_stream();
        return Ok((0, 0.0, 0.0, 0, 0));
    }
    let name = cam.info().human_name();
    let fmt = cam.camera_format();
    let (w, h) = ((fmt.width() & !1).max(2), (fmt.height() & !1).max(2));
    // Same fallback as the screen: OpenH264 or Motion JPEG without an OS/GPU encoder.
    let codec = media::encode::recording_codec(Codec::H264, w, h, 30.0);
    let cfg = VideoConfig { width: w, height: h, fps: 30.0, codec, bitrate: 4_000_000, keyint_secs: 1.0, realtime: true };
    let rec = path.with_extension("rec.mp4");
    let mut writer = match Mp4Writer::create(&rec, &cfg, None, WriterOptions { fragmented: true }) {
        Ok(w) => w,
        Err(e) => {
            let _ = cam.stop_stream();
            let _ = ready.send(Err(CaptureError::Unavailable(format!("camera: {e}"))));
            return Err(e.into());
        }
    };
    if ready.send(Ok((name, writer.codec_description()))).is_err() || stop.load(Ordering::Relaxed) {
        let _ = cam.stop_stream();
        writer.abort();
        let _ = std::fs::remove_file(&rec);
        return Ok((0, 0.0, 0.0, 0, 0));
    }
    let (mut y, mut uv) = (Vec::new(), Vec::new());
    let mut start: Option<f64> = None;
    let mut last = -1.0;
    let mut consec_err = 0u32;
    while !stop.load(Ordering::Relaxed) {
        let buf = match cam.frame() {
            Ok(b) => {
                consec_err = 0;
                b
            }
            Err(e) => {
                consec_err += 1;
                if consec_err >= 30 {
                    log::warn!("camera stopped after {consec_err} consecutive errors: {e}");
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
                continue;
            }
        };
        let Some(t) = time.map(clock::now()) else { continue };
        if t <= last {
            continue;
        }
        let res = buf.resolution();
        let (bw, bh) = ((res.width() & !1) as usize, (res.height() & !1) as usize);
        if bw as u32 != w || bh as u32 != h {
            continue;
        }
        let data = buf.buffer();
        match buf.source_frame_format() {
            FrameFormat::YUYV => {
                yuyv_to_nv12(data, bw, bh, &mut y, &mut uv);
                writer.write_video(t, Frame::Nv12 { y: &y, y_stride: bw, uv: &uv, uv_stride: bw })?;
            }
            FrameFormat::NV12 => {
                let y_len = bw * bh;
                let uv_len = y_len / 2;
                if data.len() < y_len + uv_len {
                    continue;
                }
                writer.write_video(t, Frame::Nv12 { y: &data[..y_len], y_stride: bw, uv: &data[y_len..y_len + uv_len], uv_stride: bw })?;
            }
            _ => {
                // MJPEG and others: decode to RGB(A) and let the encoder convert.
                let Ok(img) = image::load_from_memory(data) else { continue };
                let rgba = img.to_rgba8();
                if rgba.width() != w || rgba.height() != h {
                    continue;
                }
                writer.write_video(t, Frame::Rgba { data: rgba.as_raw(), stride: rgba.width() as usize * 4 })?;
            }
        }
        start.get_or_insert(t);
        last = t;
        frames.fetch_add(1, Ordering::Relaxed);
    }
    let _ = cam.stop_stream();
    let n = writer.frames_written();
    if n > 0 {
        writer.finish()?;
        media::encode::remux_to_mp4(&rec, path)?;
    } else {
        writer.abort();
    }
    let _ = std::fs::remove_file(&rec);
    let start_t = start.unwrap_or(0.0);
    let duration = if n > 0 { (last - start_t + 1.0 / 30.0).max(1.0 / 30.0) } else { 0.0 };
    Ok((n, start_t, duration, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_converts_luma_and_averages_chroma() {
        // 4×2 image: Y ramps, U/V differ per row so averaging is visible.
        let src = [10, 100, 20, 200, 30, 110, 40, 210, 50, 120, 60, 220, 70, 130, 80, 230];
        let (mut y, mut uv) = (Vec::new(), Vec::new());
        yuyv_to_nv12(&src, 4, 2, &mut y, &mut uv);
        assert_eq!(y, vec![10, 20, 30, 40, 50, 60, 70, 80]);
        assert_eq!(uv[0], 110, "U averaged over the two rows");
        assert_eq!(uv[1], 210, "V averaged");
    }
}
