//! The data model shared by capture, the editor, the renderer and export.
//!
//! A recording is a folder (a "project bundle") holding the raw tracks exactly as captured —
//! screen video, optional camera video, microphone and system audio, and an input log of cursor
//! positions, clicks and keystrokes — plus `project.json`, the editable document. Every effect
//! (zoom, cursor smoothing, background, layout) is computed from those tracks at render time, so
//! nothing is baked in and everything stays editable after recording.

pub mod input;
pub mod library;
pub mod project;
pub mod recording;
pub mod settings;
pub mod timeline;

pub use input::{ActivityRegion, Click, CursorKind, CursorSample, CursorShape, InputLog, KeyDetail, KeyPress, Mods};
pub use library::{Library, LibraryEntry, ProjectDir};
pub use project::*;
pub use recording::{AudioTrackMeta, RecordingMeta, SourceKind, VideoTrackMeta};
pub use settings::{AppSettings, CaptureTarget, RecordingDefaults, ThemePreference};
pub use timeline::{EditMap, Piece};

/// Current on-disk format versions. Bump when a breaking change lands; loaders migrate older ones.
pub const PROJECT_VERSION: u32 = 1;
pub const RECORDING_VERSION: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ModelError {
    #[error("i/o error at {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("invalid {what} in {path}: {source}")]
    Parse { what: &'static str, path: String, source: serde_json::Error },
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, ModelError>;

pub(crate) fn io_err(path: &std::path::Path, source: std::io::Error) -> ModelError {
    ModelError::Io { path: path.display().to_string(), source }
}

/// Writes `bytes` to `path` atomically: a temp file in the same directory, fsync, then rename, so a
/// crash mid-save never leaves a truncated project file.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| std::path::Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io_err(dir, e))?;
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{}.tmp-{}-{seq}", path.file_name().and_then(|n| n.to_str()).unwrap_or("file"), std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(&tmp, e));
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io_err(path, e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_handles_concurrent_writes_without_leaving_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("project.json");
        std::thread::scope(|s| {
            for i in 0..8u32 {
                let p = target.clone();
                s.spawn(move || {
                    let payload = format!("{{\"i\":{i}}}");
                    for _ in 0..5 {
                        write_atomic(&p, payload.as_bytes()).unwrap();
                    }
                });
            }
        });
        let content = std::fs::read_to_string(&target).unwrap();
        assert!(content.starts_with("{\"i\":") && content.ends_with('}'), "{content}");
        let entries: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert_eq!(entries.len(), 1, "no leftover temp files");
    }
}
