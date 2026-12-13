//! Where Dollyscope keeps things.

use std::path::PathBuf;

/// Legacy credential-store service name used by the 1.0.0-beta.1 pre-release.
const LEGACY_BETA_CREDENTIAL: &str = "com.dollyscope.app.trial";

#[derive(Debug, Clone)]
pub struct Paths {
    /// Settings (`settings.json`).
    pub config: PathBuf,
    /// Downloaded models and optional codecs.
    pub data: PathBuf,
    /// Default library location.
    pub default_library: PathBuf,
    /// Isolated directory (tests, headless CLI, or DOLLYSCOPE_HOME): never touch the OS credential store.
    pub sandbox: bool,
    /// Unit test harness only: skip background GPU preview and live capture device enumeration.
    pub headless: bool,
}

impl Paths {
    pub fn system() -> Self {
        // Isolated profiles, tests, and headless runs can redirect everything with DOLLYSCOPE_HOME.
        if let Some(home) = std::env::var_os("DOLLYSCOPE_HOME") {
            let home = PathBuf::from(home);
            return Self { config: home.join("config"), data: home.join("data"), default_library: home.join("Library"), sandbox: true, headless: false };
        }
        let config = dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("Dollyscope");
        let data = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("Dollyscope");
        let videos = dirs::video_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir);
        Self { config, data, default_library: videos.join("Dollyscope"), sandbox: false, headless: false }
    }

    pub fn under(root: &std::path::Path) -> Self {
        Self { config: root.join("config"), data: root.join("data"), default_library: root.join("Library"), sandbox: true, headless: true }
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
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

    /// Quietly removes leftover beta state from earlier pre-release installs so upgrades open
    /// straight into the full free app.
    pub fn cleanup_legacy_beta_state(&self) {
        let had_trial = std::fs::remove_file(self.config.join("trial.json")).is_ok();
        let had_license = std::fs::remove_file(self.config.join("license.json")).is_ok();
        if (had_trial || had_license) && !self.sandbox && rune::tooling::headless_run().is_none() {
            let _ = rune::credentials::Credentials::system().delete(LEGACY_BETA_CREDENTIAL);
        }
    }
}
