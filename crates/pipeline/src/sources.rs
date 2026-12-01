//! Decoders for a project's screen and camera tracks, addressed by source time.

use media::decode::{DecodedFrame, VideoDecoder};

use crate::{OpenProject, Result};

pub struct Sources {
    screen: VideoDecoder,
    camera: Option<VideoDecoder>,
    screen_frame: Option<DecodedFrame>,
    camera_frame: Option<DecodedFrame>,
}

impl Sources {
    pub fn open(op: &OpenProject) -> Result<Self> {
        let screen = VideoDecoder::open(&op.dir.file(&op.meta.screen.file))?;
        let camera = op.meta.camera.as_ref().and_then(|c| VideoDecoder::open(&op.dir.file(&c.file)).ok());
        Ok(Self { screen, camera, screen_frame: None, camera_frame: None })
    }

    /// Decodes the screen frame showing at source time `t` (and the camera frame at `cam_t`).
    pub fn seek(&mut self, t: f64, cam_t: Option<f64>) -> Result<()> {
        if let Some(f) = self.screen.frame_at(t)? {
            self.screen_frame = Some(f);
        }
        if let (Some(cam), Some(ct)) = (self.camera.as_mut(), cam_t)
            && let Ok(Some(f)) = cam.frame_at(ct)
        {
            self.camera_frame = Some(f);
        }
        Ok(())
    }

    pub fn screen(&self) -> Option<&DecodedFrame> {
        self.screen_frame.as_ref()
    }

    pub fn camera(&self) -> Option<&DecodedFrame> {
        self.camera_frame.as_ref()
    }

    pub fn has_camera(&self) -> bool {
        self.camera.is_some()
    }

    pub fn render_sources(&self, with_camera: bool) -> render::Sources<'_> {
        fn nv(f: &DecodedFrame) -> render::Nv12<'_> {
            render::Nv12 { width: f.width, height: f.height, y: &f.y, uv: &f.uv }
        }
        render::Sources { screen: self.screen().map(nv), webcam: if with_camera { self.camera().map(nv) } else { None } }
    }
}
