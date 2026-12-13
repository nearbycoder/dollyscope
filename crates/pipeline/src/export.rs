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

            // Two-stage pipelined export: Stage 1 (this thread) decodes + GPU composites + reads
            // NV12 in a single command encoder; Stage 2 (worker thread) runs video/AAC encode +
            // audio mixing + MP4 muxing in parallel using recycled NV12 buffers.
            struct Mp4Msg {
                i: u64,
                t: f64,
                y: Vec<u8>,
                uv: Vec<u8>,
            }
            let (work_tx, work_rx) = std::sync::mpsc::sync_channel::<Mp4Msg>(2);
            let (pool_tx, pool_rx) = std::sync::mpsc::channel::<(Vec<u8>, Vec<u8>)>();
            for _ in 0..3 {
                let _ = pool_tx.send((Vec::new(), Vec::new()));
            }
            let stage2_failed = AtomicBool::new(false);

            let stage2_res: Result<()> = std::thread::scope(|scope| {
                let failed_flag = &stage2_failed;
                let handle = scope.spawn(move || -> Result<()> {
                    let mut audio_buf = Vec::new();
                    let mut audio_written: u64 = 0;
                    let mut aborted = false;
                    while let Ok(msg) = work_rx.recv() {
                        if progress.cancel.load(Ordering::Relaxed) {
                            aborted = true;
                            break;
                        }
                        if let Err(e) = writer.write_video(msg.t, Frame::Nv12 { y: &msg.y, y_stride: w as usize, uv: &msg.uv, uv_stride: w as usize }) {
                            failed_flag.store(true, Ordering::Release);
                            writer.abort();
                            return Err(e.into());
                        }
                        let _ = pool_tx.send((msg.y, msg.uv));
                        if audio.is_some() {
                            let target = (((msg.i + 1) as f64 / fps).min(duration) * MIX_RATE as f64).round() as u64;
                            if target > audio_written {
                                let n = (target - audio_written) as usize;
                                audio_buf.resize(n * MIX_CHANNELS, 0.0);
                                mixer.render(audio_written as f64 / MIX_RATE as f64, &mut audio_buf);
                                if let Err(e) = writer.write_audio(&audio_buf) {
                                    failed_flag.store(true, Ordering::Release);
                                    writer.abort();
                                    return Err(e.into());
                                }
                                audio_written = target;
                            }
                        }
                        progress.done.store(msg.i + 1, Ordering::Relaxed);
                    }
                    if aborted || progress.cancel.load(Ordering::Relaxed) {
                        writer.abort();
                        return Err(PipelineError::Cancelled);
                    }
                    writer.finish().map_err(Into::into)
                });

                let mut stage1_res: Result<()> = Ok(());
                for i in 0..frames {
                    if progress.cancel.load(Ordering::Relaxed) {
                        stage1_res = Err(PipelineError::Cancelled);
                        break;
                    }
                    if stage2_failed.load(Ordering::Acquire) {
                        break;
                    }
                    let t = i as f64 / fps;
                    let state = comp.frame(t);
                    if let Err(e) = sources.seek(state.t_src, state.webcam.as_ref().map(|c| c.t)) {
                        stage1_res = Err(e);
                        break;
                    }
                    let (src, ids) = sources.render_sources_and_ids(state.webcam.is_some());
                    let (mut y_buf, mut uv_buf) = pool_rx.recv().unwrap_or_default();
                    renderer.render_to_nv12_into(comp, &state, src, ids, (w, h), &mut y_buf, &mut uv_buf);
                    if work_tx.send(Mp4Msg { i, t, y: y_buf, uv: uv_buf }).is_err() {
                        break;
                    }
                }
                drop(work_tx);
                let s2 = handle.join().unwrap_or_else(|_| Err(PipelineError::Other("export encoder thread panicked".into())));
                stage1_res.and(s2)
            });
            stage2_res?;
            Ok((frames, encoder))
        }
        ExportFormat::Gif => {
            let mut gif = GifWriter::create_with_quality(tmp, w, h, fps, job.quality)?;
            struct GifMsg {
                i: u64,
                rgba: Vec<u8>,
            }
            let (work_tx, work_rx) = std::sync::mpsc::sync_channel::<GifMsg>(2);
            let (pool_tx, pool_rx) = std::sync::mpsc::channel::<Vec<u8>>();
            for _ in 0..3 {
                let _ = pool_tx.send(Vec::new());
            }
            let stage2_failed = AtomicBool::new(false);

            let stage2_res: Result<()> = std::thread::scope(|scope| {
                let failed_flag = &stage2_failed;
                let handle = scope.spawn(move || -> Result<()> {
                    while let Ok(msg) = work_rx.recv() {
                        if progress.cancel.load(Ordering::Relaxed) {
                            return Err(PipelineError::Cancelled);
                        }
                        if let Err(e) = gif.push(&msg.rgba) {
                            failed_flag.store(true, Ordering::Release);
                            return Err(e.into());
                        }
                        let _ = pool_tx.send(msg.rgba);
                        progress.done.store(msg.i + 1, Ordering::Relaxed);
                    }
                    if progress.cancel.load(Ordering::Relaxed) {
                        return Err(PipelineError::Cancelled);
                    }
                    gif.finish().map_err(Into::into)
                });

                let mut stage1_res: Result<()> = Ok(());
                for i in 0..frames {
                    if progress.cancel.load(Ordering::Relaxed) {
                        stage1_res = Err(PipelineError::Cancelled);
                        break;
                    }
                    if stage2_failed.load(Ordering::Acquire) {
                        break;
                    }
                    let t = i as f64 / fps;
                    let state = comp.frame(t);
                    if let Err(e) = sources.seek(state.t_src, state.webcam.as_ref().map(|c| c.t)) {
                        stage1_res = Err(e);
                        break;
                    }
                    let (src, ids) = sources.render_sources_and_ids(state.webcam.is_some());
                    let mut rgba_buf = pool_rx.recv().unwrap_or_default();
                    renderer.render_to_rgba_into(comp, &state, src, ids, (w, h), &mut rgba_buf);
                    if work_tx.send(GifMsg { i, rgba: rgba_buf }).is_err() {
                        break;
                    }
                }
                drop(work_tx);
                let s2 = handle.join().unwrap_or_else(|_| Err(PipelineError::Other("GIF encoder thread panicked".into())));
                stage1_res.and(s2)
            });
            stage2_res?;
            Ok((frames, "gif".into()))
        }
    }
}
