//! App preferences, stored as `settings.json` in the platform config directory.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureTarget {
    #[default]
    Display,
    Window,
    Area,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingDefaults {
    pub target: CaptureTarget,
    pub fps: u32,
    /// Longest side cap in pixels (0 = native resolution, up to 4K).
    pub max_long_side: u32,
    pub record_mic: bool,
    /// Device name; empty = system default.
    pub mic_device: String,
    pub record_system_audio: bool,
    pub record_camera: bool,
    pub camera_device: String,
    /// Seconds of countdown before recording starts (0 = none).
    pub countdown: u32,
    /// Record key labels for every key (including plain typing), not just shortcuts.
    pub record_all_keys: bool,
    pub hide_desktop_icons: bool,
}

impl Default for RecordingDefaults {
    fn default() -> Self {
        Self {
            target: CaptureTarget::Display,
            fps: 60,
            max_long_side: 3840,
            record_mic: true,
            mic_device: String::new(),
            record_system_audio: true,
            record_camera: false,
            camera_device: String::new(),
            countdown: 3,
            record_all_keys: false,
            hide_desktop_icons: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub version: u32,
    pub onboarding_done: bool,
    /// Library folder; empty = the default under the user's Movies/Videos folder.
    pub library: String,
    pub recording: RecordingDefaults,
    pub theme: ThemePreference,
    /// Check GitHub Releases for updates (only network request the app makes on its own).
    pub check_updates: bool,
    /// RFC 3339 time of the last update check.
    pub last_update_check: String,
    pub export_dir: String,
    /// Global shortcut to start/stop recording, as a Rune chord ("mod+shift+2").
    pub record_shortcut: String,
    /// Reduce motion in the app's own UI (the exported video is unaffected).
    pub reduce_motion: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            version: 1,
            onboarding_done: false,
            library: String::new(),
            recording: RecordingDefaults::default(),
            theme: ThemePreference::System,
            check_updates: true,
            last_update_check: String::new(),
            export_dir: String::new(),
            record_shortcut: "mod+shift+2".into(),
            reduce_motion: false,
        }
    }
}

impl AppSettings {
    pub fn load(path: &std::path::Path) -> Self {
        let mut s: Self = crate::library::read_json(path, "settings").unwrap_or_default();
        s.sanitize();
        s
    }

    pub fn sanitize(&mut self) {
        if self.recording.fps == 0 {
            self.recording.fps = 60;
        } else {
            self.recording.fps = self.recording.fps.clamp(1, 240);
        }
        if self.recording.max_long_side != 0 {
            self.recording.max_long_side = self.recording.max_long_side.clamp(320, 7680);
        }
        self.recording.countdown = self.recording.countdown.min(60);
    }

    pub fn save(&self, path: &std::path::Path) -> crate::Result<()> {
        crate::library::write_json(path, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_or_corrupt_settings_fall_back_to_defaults() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("settings.json");
        assert_eq!(AppSettings::load(&path), AppSettings::default());
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(AppSettings::load(&path), AppSettings::default());
        let mut s = AppSettings { onboarding_done: true, ..Default::default() };
        s.recording.fps = 30;
        s.save(&path).unwrap();
        assert_eq!(AppSettings::load(&path), s);
    }
}
