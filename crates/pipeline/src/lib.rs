//! An opened project and everything that turns it into pictures and sound: synced decoding of the
//! screen and camera tracks, the edit-aware audio mixer, the preview renderer thread, audio
//! playback, and export to MP4 or GIF.

pub mod export;
pub mod mixer;
pub mod playback;
pub mod preview;
pub mod sources;

use std::sync::Arc;

use effects::Composition;
use model::{InputLog, Project, ProjectDir, RecordingMeta};

pub use export::{ExportFormat, ExportJob, ExportProgress, ExportResult, export};
pub use mixer::Mixer;
pub use playback::Playback;
pub use preview::{PreviewFrame, PreviewRenderer};
pub use sources::Sources;

#[derive(Debug, thiserror::Error)]
pub enum PipelineError {
    #[error(transparent)]
    Model(#[from] model::ModelError),
    #[error(transparent)]
    Media(#[from] media::MediaError),
    #[error("graphics: {0}")]
    Gpu(#[from] render::GpuError),
    #[error("export cancelled")]
    Cancelled,
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, PipelineError>;

/// A project folder loaded into memory.
#[derive(Debug, Clone)]
pub struct OpenProject {
    pub dir: ProjectDir,
    pub meta: RecordingMeta,
    pub input: Arc<InputLog>,
    pub project: Project,
}

impl OpenProject {
    pub fn open(dir: ProjectDir) -> Result<Self> {
        let meta = dir.load_recording()?;
        let input = Arc::new(dir.load_input(&meta)?);
        let project = dir.load_project(meta.duration)?;
        Ok(Self { dir, meta, input, project })
    }

    pub fn save(&self) -> Result<()> {
        self.dir.save_project(&self.project)?;
        Ok(())
    }

    /// The composition for the current edits (cheap enough to rebuild on every change).
    pub fn composition(&self) -> Arc<Composition> {
        Arc::new(Composition::with_shared_input(&self.project, &self.meta, Arc::clone(&self.input)))
    }

    /// Rebuilds the composition incrementally from `prev`, reusing unchanged simulated tracks.
    pub fn composition_from(&self, prev: &Composition) -> Arc<Composition> {
        Arc::new(prev.rebuild_from(&self.project, &self.meta))
    }
}
