//! Where Dollyscope keeps things.

use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Paths {
    /// Settings, license and trial state.
    pub config: PathBuf,
    /// Downloaded models and caches.
    pub data: PathBuf,
    /// Default library location.
    pub default_library: PathBuf,
    /// Tests and headless runs: never touch the OS credential store or start GPU threads.
    pub sandbox: bool,
}

impl Paths {
    pub fn system() -> Self {
        // Tests and headless runs can redirect everything with DOLLYSCOPE_HOME.
        if let Some(home) = std::env::var_os("DOLLYSCOPE_HOME") {
            let home = PathBuf::from(home);
            return Self { config: home.join("config"), data: home.join("data"), default_library: home.join("Library"), sandbox: true };
        }
        let config = dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Dollyscope");
        let data = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("Dollyscope");
        let videos = dirs::video_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
        Self { config, data, default_library: videos.join("Dollyscope"), sandbox: false }
    }

    pub fn under(root: &std::path::Path) -> Self {
        Self { config: root.join("config"), data: root.join("data"), default_library: root.join("Library"), sandbox: true }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
    }

    pub fn license_file(&self) -> PathBuf {
        self.config.join("license.json")
    }

    pub fn trial_file(&self) -> PathBuf {
        self.config.join("trial.json")
    }

    pub fn models(&self) -> PathBuf {
        self.data.join("models")
    }

    /// Codecs the person chose to download (Cisco's OpenH264).
    pub fn codecs(&self) -> PathBuf {
        self.data.join("codecs")
    }

    pub fn library(&self, settings: &model::AppSettings) -> PathBuf {
        if settings.library.is_empty() { self.default_library.clone() } else { PathBuf::from(&settings.library) }
    }
}
