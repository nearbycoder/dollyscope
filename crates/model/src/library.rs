//! The recordings library: one folder per recording under the library root.

use std::path::{Path, PathBuf};

use crate::{InputLog, ModelError, Project, RecordingMeta, Result, io_err, write_atomic};

pub const PROJECT_FILE: &str = "project.json";
pub const RECORDING_FILE: &str = "recording.json";
pub const THUMBNAIL_FILE: &str = "thumbnail.png";
/// Folder suffix, so a project reads as a document in file managers.
pub const BUNDLE_EXT: &str = "dollyscope";

/// A project folder on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDir(pub PathBuf);

impl ProjectDir {
    pub fn path(&self) -> &Path {
        &self.0
    }
    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    pub fn load_recording(&self) -> Result<RecordingMeta> {
        read_json(&self.file(RECORDING_FILE), "recording")
    }

    pub fn save_recording(&self, meta: &RecordingMeta) -> Result<()> {
        write_json(&self.file(RECORDING_FILE), meta)
    }

    /// Loads `project.json`, or a default document if it is missing (a recording that stopped
    /// before the editor saved), sanitized against the recording's duration.
    pub fn load_project(&self, duration: f64) -> Result<Project> {
        let path = self.file(PROJECT_FILE);
        let mut project: Project = if path.exists() { read_json(&path, "project")? } else { Project::default() };
        project.sanitize(duration);
        Ok(project)
    }

    pub fn save_project(&self, project: &Project) -> Result<()> {
        // Exhaustively destructure so adding a field to `Project` cannot silently drop data on save.
        let Project {
            version,
            title,
            updated_at: _,
            timeline,
            zoom,
            layout,
            background,
            cursor,
            camera,
            keystrokes,
            captions,
            audio,
            export,
        } = project;
        // Serialize with a fresh `updated_at` without cloning the entire project document.
        #[derive(serde::Serialize)]
        struct ProjectOut<'a> {
            version: u32,
            title: &'a str,
            updated_at: String,
            timeline: &'a crate::Timeline,
            zoom: &'a crate::ZoomSettings,
            layout: &'a crate::Layout,
            background: &'a crate::Background,
            cursor: &'a crate::CursorSettings,
            camera: &'a crate::CameraOverlay,
            keystrokes: &'a crate::KeystrokeSettings,
            captions: &'a crate::Captions,
            audio: &'a crate::AudioMix,
            export: &'a crate::ExportSettings,
        }
        let out = ProjectOut {
            version: *version,
            title,
            updated_at: RecordingMeta::now_rfc3339(),
            timeline,
            zoom,
            layout,
            background,
            cursor,
            camera,
            keystrokes,
            captions,
            audio,
            export,
        };
        write_json(&self.file(PROJECT_FILE), &out)
    }

    /// Reads only the title field of `project.json` without parsing or sanitizing the full document.
    pub fn load_title(&self) -> String {
        #[derive(serde::Deserialize)]
        struct Header {
            #[serde(default)]
            title: Option<String>,
        }
        let path = self.file(PROJECT_FILE);
        read_json::<Header>(&path, "project").ok().and_then(|h| h.title).filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled recording".into())
    }

    pub fn load_input(&self, meta: &RecordingMeta) -> Result<InputLog> {
        let path = self.file(&meta.input);
        if !path.exists() {
            let mut log = InputLog::default();
            log.normalize();
            return Ok(log);
        }
        let mut log: InputLog = read_json(&path, "input log")?;
        log.normalize();
        Ok(log)
    }

    pub fn save_input(&self, meta: &RecordingMeta, log: &InputLog) -> Result<()> {
        let bytes = serde_json::to_vec(log).map_err(|e| ModelError::Invalid(e.to_string()))?;
        write_atomic(&self.file(&meta.input), &bytes)
    }

    pub fn thumbnail(&self) -> PathBuf {
        self.file(THUMBNAIL_FILE)
    }
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path, what: &'static str) -> Result<T> {
    let bytes = std::fs::read(path).map_err(|e| io_err(path, e))?;
    serde_json::from_slice(&bytes).map_err(|source| ModelError::Parse { what, path: path.display().to_string(), source })
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| ModelError::Invalid(e.to_string()))?;
    write_atomic(path, &bytes)
}

/// A recording as the library grid shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct LibraryEntry {
    pub dir: ProjectDir,
    pub title: String,
    pub created_at: String,
    pub duration: f64,
    pub source: String,
    pub has_thumbnail: bool,
}

#[derive(Debug, Clone)]
pub struct Library {
    root: PathBuf,
}

impl Library {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Makes a new, empty project folder named after the date and a short id.
    pub fn create_dir(&self, id: &str) -> Result<ProjectDir> {
        let stamp = time::OffsetDateTime::now_local()
            .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
            .format(time::macros::format_description!("[year]-[month]-[day] [hour].[minute].[second]"))
            .unwrap_or_default();
        let dir = self.root.join(format!("Recording {stamp} {id}.{BUNDLE_EXT}"));
        std::fs::create_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
        Ok(ProjectDir(dir))
    }

    /// Every readable recording, newest first. Folders that fail to parse are skipped (they show
    /// up again once repaired), so one bad folder never hides the rest.
    pub fn list(&self) -> Vec<LibraryEntry> {
        let Ok(read) = std::fs::read_dir(&self.root) else { return Vec::new() };
        let mut out: Vec<LibraryEntry> = read
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|x| x.to_str()) == Some(BUNDLE_EXT) && p.is_dir())
            .filter_map(|p| {
                let dir = ProjectDir(p);
                let meta = dir.load_recording().ok()?;
                let title = dir.load_title();
                Some(LibraryEntry {
                    has_thumbnail: dir.thumbnail().exists(),
                    title,
                    created_at: meta.created_at,
                    duration: meta.duration,
                    source: meta.source.describe(),
                    dir,
                })
            })
            .collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at));
        out
    }

    /// Moves a project folder to a `.trash` folder inside the library (recoverable), rather than
    /// deleting it outright. Disambiguates if an entry with the same name is already in `.trash`.
    pub fn trash(&self, dir: &ProjectDir) -> Result<PathBuf> {
        let trash = self.root.join(".trash");
        std::fs::create_dir_all(&trash).map_err(|e| io_err(&trash, e))?;
        let name = dir.path().file_name().ok_or_else(|| ModelError::Invalid("project has no name".into()))?;
        let mut dest = trash.join(name);
        if dest.exists() {
            let stem = dir.path().file_stem().and_then(|s| s.to_str()).unwrap_or("recording");
            let ext = dir.path().extension().and_then(|s| s.to_str());
            for n in 1u32..10_000 {
                let candidate = match ext {
                    Some(e) => trash.join(format!("{stem}-{n}.{e}")),
                    None => trash.join(format!("{stem}-{n}")),
                };
                if !candidate.exists() {
                    dest = candidate;
                    break;
                }
            }
            if dest.exists() {
                let id = RecordingMeta::new_id();
                dest = match ext {
                    Some(e) => trash.join(format!("{stem}-{id}.{e}")),
                    None => trash.join(format!("{stem}-{id}")),
                };
            }
        }
        std::fs::rename(dir.path(), &dest).map_err(|e| io_err(dir.path(), e))?;
        Ok(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::{SourceKind, VideoTrackMeta};

    fn meta(created: &str) -> RecordingMeta {
        RecordingMeta {
            version: 1,
            id: RecordingMeta::new_id(),
            created_at: created.into(),
            app_version: "1.0.0".into(),
            platform: "macos".into(),
            source: SourceKind::Display { name: "Built-in Display".into() },
            screen: VideoTrackMeta {
                file: "screen.mp4".into(),
                width: 1920,
                height: 1080,
                fps: 60.0,
                codec: "h264".into(),
                start_offset: 0.0,
                duration: 12.0,
                scale: 2.0,
            },
            camera: None,
            mic: None,
            system_audio: None,
            input: "input.json".into(),
            duration: 12.0,
        }
    }

    #[test]
    fn creates_saves_lists_and_trashes_projects() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = Library::new(tmp.path());
        let a = lib.create_dir("aaaa").unwrap();
        a.save_recording(&meta("2026-11-01T10:00:00Z")).unwrap();
        let p = Project { title: "Older".into(), ..Default::default() };
        a.save_project(&p).unwrap();
        let b = lib.create_dir("bbbb").unwrap();
        b.save_recording(&meta("2026-11-02T10:00:00Z")).unwrap();
        std::fs::create_dir_all(tmp.path().join("garbage.reel")).unwrap();

        let list = lib.list();
        assert_eq!(list.len(), 2, "the unreadable folder is skipped");
        assert_eq!(list[0].dir, b, "newest first");
        assert_eq!(list[1].title, "Older");
        assert_eq!(list[0].title, "Untitled recording");

        lib.trash(&a).unwrap();
        assert_eq!(lib.list().len(), 1);
        assert!(tmp.path().join(".trash").read_dir().unwrap().count() == 1);
    }

    #[test]
    fn missing_input_log_loads_as_empty_with_a_default_shape() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = ProjectDir(tmp.path().to_path_buf());
        let log = dir.load_input(&meta("x")).unwrap();
        assert!(log.cursor.is_empty());
        assert_eq!(log.shapes.len(), 1);
    }
}
