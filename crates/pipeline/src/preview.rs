//! The editor's preview: a thread that owns a renderer and the decoders and draws the latest
//! requested frame (older requests are skipped), handing finished RGBA frames to a callback.

use std::sync::Arc;
use std::thread::JoinHandle;

use effects::Composition;
use parking_lot::{Condvar, Mutex};
use render::{RenderOptions, Renderer};

use crate::sources::Sources;
use crate::{OpenProject, Result};

#[derive(Debug, Clone)]
pub struct PreviewFrame {
    pub t_out: f64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Milliseconds spent decoding + rendering + reading back.
    pub ms: f64,
}

struct Request {
    comp: Arc<Composition>,
    t: f64,
    size: (u32, u32),
    watermark: bool,
}

struct Shared {
    next: Mutex<Option<Request>>,
    wake: Condvar,
    stop: Mutex<bool>,
}

pub struct PreviewRenderer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    gpu: String,
}

impl PreviewRenderer {
    /// Starts the preview thread for `op`. `deliver` runs on that thread for each frame.
    pub fn start(op: &OpenProject, deliver: impl FnMut(PreviewFrame) + Send + 'static) -> Result<Self> {
        let renderer = Renderer::new()?;
        let gpu = renderer.gpu().describe();
        let sources = Sources::open(op)?;
        let dir = op.dir.clone();
        let shared = Arc::new(Shared { next: Mutex::new(None), wake: Condvar::new(), stop: Mutex::new(false) });
        let sh = shared.clone();
        let thread = std::thread::Builder::new()
            .name("dollyscope-preview".into())
            .spawn(move || run(sh, renderer, sources, dir, deliver))
            .map_err(|e| crate::PipelineError::Other(e.to_string()))?;
        Ok(Self { shared, thread: Some(thread), gpu })
    }

    /// Asks for the frame at output time `t` at `size` pixels. Replaces any pending request.
    pub fn request(&self, comp: Arc<Composition>, t: f64, size: (u32, u32), watermark: bool) {
        *self.shared.next.lock() = Some(Request { comp, t, size, watermark });
        self.shared.wake.notify_one();
    }

    pub fn gpu(&self) -> &str {
        &self.gpu
    }
}

impl Drop for PreviewRenderer {
    fn drop(&mut self) {
        *self.shared.stop.lock() = true;
        self.shared.wake.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(sh: Arc<Shared>, mut renderer: Renderer, mut sources: Sources, dir: model::ProjectDir, mut deliver: impl FnMut(PreviewFrame)) {
    let mut cursors_for: Option<*const Composition> = None;
    loop {
        let req = {
            let mut next = sh.next.lock();
            loop {
                if *sh.stop.lock() {
                    return;
                }
                if let Some(r) = next.take() {
                    break r;
                }
                sh.wake.wait_for(&mut next, std::time::Duration::from_millis(250));
            }
        };
        let started = std::time::Instant::now();
        let comp = &req.comp;
        if cursors_for != Some(Arc::as_ptr(comp)) {
            renderer.prepare_cursors(comp, Some(dir.path()));
            cursors_for = Some(Arc::as_ptr(comp));
        }
        let state = comp.frame(req.t);
        let cam_t = state.webcam.as_ref().map(|w| w.t);
        if let Err(e) = sources.seek(state.t_src, cam_t) {
            log::warn!("preview decode at {:.3}: {e}", state.t_src);
        }
        renderer.render(comp, &state, sources.render_sources(state.webcam.is_some()), req.size, RenderOptions { watermark: req.watermark });
        let rgba = renderer.read_rgba();
        deliver(PreviewFrame { t_out: req.t, width: req.size.0.max(2), height: req.size.1.max(2), rgba, ms: started.elapsed().as_secs_f64() * 1000.0 });
    }
}
