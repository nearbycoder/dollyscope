//! Decoders for a project's screen and camera tracks, addressed by source time.

use std::path::PathBuf;

use media::decode::{DecodedFrame, VideoDecoder};

use crate::{OpenProject, Result};

pub struct Sources {
    screen: VideoDecoder,
    camera: Option<VideoDecoder>,
    camera_path: Option<PathBuf>,
    camera_failed: bool,
}

impl Sources {
    pub fn open(op: &OpenProject) -> Result<Self> {
        let screen = VideoDecoder::open(&op.dir.file(&op.meta.screen.file))?;
        let camera_path = op.meta.camera.as_ref().map(|c| op.dir.file(&c.file));
        Ok(Self { screen, camera: None, camera_path, camera_failed: false })
    }

    fn ensure_camera(&mut self) -> Option<&mut VideoDecoder> {
        if self.camera.is_none()
            && !self.camera_failed
            && let Some(path) = &self.camera_path
        {
            match VideoDecoder::open(path) {
                Ok(dec) => self.camera = Some(dec),
                Err(e) => {
                    log::warn!("camera decoder open failed for {}: {e}", path.display());
                    self.camera_failed = true;
                }
            }
        }
        self.camera.as_mut()
    }

    /// Decodes the screen frame showing at source time `t` (and the camera frame at `cam_t`)
    /// without cloning the decoded buffers. Decodes both tracks concurrently when neither is cached.
    pub fn seek(&mut self, t: f64, cam_t: Option<f64>) -> Result<()> {
        if let Some(ct) = cam_t {
            let _ = self.ensure_camera();
            if let Some(cam) = self.camera.as_mut() {
                let both_need_decode = !self.screen.is_cached_at(t) && !cam.is_cached_at(ct);
                if both_need_decode {
                    let screen = &mut self.screen;
                    let (sr, cr) = std::thread::scope(|s| {
                        let ch = s.spawn(|| cam.frame_ref_at(ct).map(|_| ()));
                        let sr = screen.frame_ref_at(t).map(|_| ());
                        let cr = ch.join().unwrap_or(Ok(()));
                        (sr, cr)
                    });
                    if let Err(e) = cr {
                        log::warn!("camera decode at {ct:.3}: {e}");
                    }
                    sr?;
                    return Ok(());
                }
                let _ = self.screen.frame_ref_at(t)?;
                if let Err(e) = cam.frame_ref_at(ct) {
                    log::warn!("camera decode at {ct:.3}: {e}");
                }
                return Ok(());
            }
        }
        let _ = self.screen.frame_ref_at(t)?;
        Ok(())
    }

    pub fn screen(&self) -> Option<&DecodedFrame> {
        self.screen.current_ref().map(|(f, _)| f)
    }

    pub fn camera(&self) -> Option<&DecodedFrame> {
        self.camera.as_ref().and_then(|c| c.current_ref().map(|(f, _)| f))
    }

    pub fn has_camera(&self) -> bool {
        self.camera.is_some() || (self.camera_path.is_some() && !self.camera_failed)
    }

    pub fn render_sources(&self, with_camera: bool) -> render::Sources<'_> {
        self.render_sources_and_ids(with_camera).0
    }

    /// Borrows the current NV12 planes together with their monotonic decoder frame IDs so the
    /// renderer can skip re-uploading unchanged frames.
    pub fn render_sources_and_ids(&self, with_camera: bool) -> (render::Sources<'_>, render::FrameIds) {
        fn nv(f: &DecodedFrame) -> render::Nv12<'_> {
            render::Nv12 { width: f.width, height: f.height, y: &f.y, uv: &f.uv }
        }
        let screen = self.screen.current_ref();
        let camera = if with_camera { self.camera.as_ref().and_then(VideoDecoder::current_ref) } else { None };
        (
            render::Sources { screen: screen.map(|(f, _)| nv(f)), webcam: camera.map(|(f, _)| nv(f)) },
            render::FrameIds { screen: screen.map(|(_, id)| id), webcam: camera.map(|(_, id)| id) },
        )
    }
}
