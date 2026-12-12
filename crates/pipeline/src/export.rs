//! Export: every output frame is decoded, composited on the GPU, converted to NV12 on the GPU and
//! encoded by the OS/GPU encoder (or Cisco's OpenH264 where that's all there is, once the person
//! has downloaded it), with the mixed audio alongside. GIFs render RGBA at their own size and
//! frame rate. Sources can be H.264, HEVC or Motion JPEG (recordings made without an H.264
//! encoder); the decoder hands every one over as BT.709 limited-range NV12.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use effects::Composition;
use media::audio::{MIX_CHANNELS, MIX_RATE};
use media::encode::{AudioConfig, Codec, Frame, Mp4Writer, VideoConfig, WriterOptions};
use media::gif::GifWriter;
use render::Renderer;

use crate::sources::Sources;
use crate::{Mixer, OpenProject, PipelineError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Mp4(Codec),
    Gif,
}

#[derive(Debug, Clone)]
pub struct ExportJob {
    pub format: ExportFormat,
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// 0–1.
    pub quality: f32,
}

/// Shared progress for the UI: `done / total` frames, and a cancel switch.
#[derive(Debug, Default)]
pub struct ExportProgress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub cancel: AtomicBool,
}

impl ExportProgress {
    pub fn fraction(&self) -> f64 {
        let t = self.total.load(Ordering::Relaxed);
        if t == 0 { 0.0 } else { self.done.load(Ordering::Relaxed) as f64 / t as f64 }
    }
}

#[derive(Debug, Clone)]
pub struct ExportResult {
    pub path: PathBuf,
    pub bytes: u64,
    pub frames: u64,
    pub seconds: f64,
    pub encoder: String,
}

/// Renders `op` (with the edits in `comp`) to `job.path`. Runs on the calling thread; poll
/// `progress` from elsewhere. Cancelling deletes the partial file.
pub fn export(op: &OpenProject, comp: &Arc<Composition>, job: &ExportJob, progress: &ExportProgress) -> Result<ExportResult> {
    let started = std::time::Instant::now();
    let tmp = partial_path(&job.path);
    let result = run(op, comp, job, progress, &tmp);
    match result {
        Ok((frames, encoder)) => {
            std::fs::rename(&tmp, &job.path).map_err(|e| PipelineError::Other(format!("save {}: {e}", job.path.display())))?;
            let bytes = std::fs::metadata(&job.path).map(|m| m.len()).unwrap_or(0);
            Ok(ExportResult { path: job.path.clone(), bytes, frames, seconds: started.elapsed().as_secs_f64(), encoder })
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

fn partial_path(p: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("export");
    p.with_file_name(format!(".{name}.{}-{seq}.partial", std::process::id()))
}

fn run(op: &OpenProject, comp: &Arc<Composition>, job: &ExportJob, progress: &ExportProgress, tmp: &Path) -> Result<(u64, String)> {
    let duration = comp.duration();
    if duration <= 0.0 {
        return Err(PipelineError::Other("nothing to export: the whole recording is cut".into()));
    }
    let fps = job.fps.clamp(1.0, 120.0);
    let frames = (duration * fps).ceil().max(1.0) as u64;
    progress.total.store(frames, Ordering::Relaxed);
    progress.done.store(0, Ordering::Relaxed);
    let mut renderer = Renderer::new()?;
    renderer.prepare_cursors(comp, Some(op.dir.path()));
    let mut sources = Sources::open(op)?;
    let (w, h) = (job.width & !1, job.height & !1);

    match job.format {
        ExportFormat::Mp4(codec) => {
            let video = VideoConfig {
                width: w,
                height: h,
                fps,
                codec,
                bitrate: VideoConfig::bitrate_for(w, h, fps, job.quality, false),
                keyint_secs: 2.0,
                realtime: false,
            };
            let mut mixer = Mixer::new(op);
            let audio = (!mixer.is_silent()).then(AudioConfig::default);
            let mut writer = Mp4Writer::create(tmp, &video, audio, WriterOptions { fragmented: false })?;
            let encoder = writer.encoder_name().to_string();
            let mut audio_buf = Vec::new();
            let mut audio_written: u64 = 0;
            let (mut y_buf, mut uv_buf) = (Vec::new(), Vec::new());
            for i in 0..frames {
                if progress.cancel.load(Ordering::Relaxed) {
                    return Err(PipelineError::Cancelled);
                }
                let t = i as f64 / fps;
                let state = comp.frame(t);
                sources.seek(state.t_src, state.webcam.as_ref().map(|c| c.t))?;
                let (src, ids) = sources.render_sources_and_ids(state.webcam.is_some());
                renderer.render_with_ids(comp, &state, src, ids, (w, h));
                renderer.read_nv12_into(&mut y_buf, &mut uv_buf);
                writer.write_video(t, Frame::Nv12 { y: &y_buf, y_stride: w as usize, uv: &uv_buf, uv_stride: w as usize })?;
                if audio.is_some() {
                    // Audio up to the end of this frame.
                    let target = (((i + 1) as f64 / fps).min(duration) * MIX_RATE as f64).round() as u64;
                    if target > audio_written {
                        let n = (target - audio_written) as usize;
                        audio_buf.resize(n * MIX_CHANNELS, 0.0);
                        mixer.render(audio_written as f64 / MIX_RATE as f64, &mut audio_buf);
                        writer.write_audio(&audio_buf)?;
                        audio_written = target;
                    }
                }
                progress.done.store(i + 1, Ordering::Relaxed);
            }
            writer.finish()?;
            Ok((frames, encoder))
        }
        ExportFormat::Gif => {
            let mut gif = GifWriter::create(tmp, w, h, fps)?;
            let mut rgba_buf = Vec::new();
            for i in 0..frames {
                if progress.cancel.load(Ordering::Relaxed) {
                    return Err(PipelineError::Cancelled);
                }
                let t = i as f64 / fps;
                let state = comp.frame(t);
                sources.seek(state.t_src, state.webcam.as_ref().map(|c| c.t))?;
                let (src, ids) = sources.render_sources_and_ids(state.webcam.is_some());
                renderer.render_with_ids(comp, &state, src, ids, (w, h));
                renderer.read_rgba_into(&mut rgba_buf);
                gif.push(&rgba_buf)?;
                progress.done.store(i + 1, Ordering::Relaxed);
            }
            gif.finish()?;
            Ok((frames, "gif".into()))
        }
    }
}
