//! Decoders for a project's screen and camera tracks, addressed by source time.

use media::decode::{DecodedFrame, VideoDecoder};

use crate::{OpenProject, Result};

pub struct Sources {
    screen: VideoDecoder,
    camera: Option<VideoDecoder>,
}

impl Sources {
    pub fn open(op: &OpenProject) -> Result<Self> {
        let screen = VideoDecoder::open(&op.dir.file(&op.meta.screen.file))?;
        let camera = op.meta.camera.as_ref().and_then(|c| VideoDecoder::open(&op.dir.file(&c.file)).ok());
        Ok(Self { screen, camera })
    }

    /// Decodes the screen frame showing at source time `t` (and the camera frame at `cam_t`)
    /// without cloning the decoded buffers.
    pub fn seek(&mut self, t: f64, cam_t: Option<f64>) -> Result<()> {
        let _ = self.screen.frame_ref_at(t)?;
        if let (Some(cam), Some(ct)) = (self.camera.as_mut(), cam_t) {
            let _ = cam.frame_ref_at(ct);
        }
        Ok(())
    }

    pub fn screen(&self) -> Option<&DecodedFrame> {
        self.screen.current_ref().map(|(f, _)| f)
    }

    pub fn camera(&self) -> Option<&DecodedFrame> {
        self.camera.as_ref().and_then(|c| c.current_ref().map(|(f, _)| f))
    }

    pub fn has_camera(&self) -> bool {
        self.camera.is_some()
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
