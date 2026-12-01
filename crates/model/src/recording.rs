//! What was captured: written once when a recording stops, never edited afterwards.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceKind {
    Display { name: String },
    Window { app: String, title: String },
    Area { display: String },
}

impl SourceKind {
    pub fn describe(&self) -> String {
        match self {
            SourceKind::Display { name } => name.clone(),
            SourceKind::Window { app, title } if title.is_empty() => app.clone(),
            SourceKind::Window { app, title } => format!("{app} — {title}"),
            SourceKind::Area { display } => format!("Area of {display}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoTrackMeta {
    /// File name inside the project folder.
    pub file: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// The codec the file actually holds, then the encoder that made it: `h264 (h264_videotoolbox)`,
    /// `h264 (openh264)`, or `mjpeg (mjpeg)` when the computer had no H.264 encoder. See
    /// [`VideoTrackMeta::codec_id`].
    pub codec: String,
    /// Seconds after the recording's clock zero at which this track's first frame was captured.
    #[serde(default)]
    pub start_offset: f64,
    #[serde(default)]
    pub duration: f64,
    /// Device pixels per logical point on the captured display (2 on Retina).
    #[serde(default = "one")]
    pub scale: f64,
}

fn one() -> f64 {
    1.0
}

impl VideoTrackMeta {
    /// The codec alone (`h264`, `hevc`, `mjpeg`), without the encoder.
    pub fn codec_id(&self) -> &str {
        self.codec.split([' ', '(']).next().unwrap_or("")
    }

    /// Recorded as Motion JPEG (the fallback without an H.264 encoder): large, but every frame
    /// is a keyframe.
    pub fn is_motion_jpeg(&self) -> bool {
        self.codec_id() == "mjpeg"
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioTrackMeta {
    pub file: String,
    pub sample_rate: u32,
    pub channels: u16,
    #[serde(default)]
    pub start_offset: f64,
    #[serde(default)]
    pub duration: f64,
    /// Human-readable device name, for the editor's audio panel.
    #[serde(default)]
    pub device: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordingMeta {
    pub version: u32,
    pub id: String,
    /// RFC 3339 timestamp.
    pub created_at: String,
    pub app_version: String,
    /// `macos`, `windows` or `linux`.
    pub platform: String,
    pub source: SourceKind,
    pub screen: VideoTrackMeta,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<VideoTrackMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<AudioTrackMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_audio: Option<AudioTrackMeta>,
    /// File name of the input log (`input.json`).
    #[serde(default = "input_file")]
    pub input: String,
    /// Total length in seconds (the screen track's).
    pub duration: f64,
}

fn input_file() -> String {
    "input.json".into()
}

impl RecordingMeta {
    pub fn new_id() -> String {
        uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
    }

    pub fn now_rfc3339() -> String {
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_id_reads_the_codec_part() {
        let track = |codec: &str| VideoTrackMeta {
            file: "screen.mp4".into(),
            width: 2,
            height: 2,
            fps: 30.0,
            codec: codec.into(),
            start_offset: 0.0,
            duration: 1.0,
            scale: 1.0,
        };
        assert_eq!(track("h264 (h264_videotoolbox)").codec_id(), "h264");
        assert_eq!(track("h264").codec_id(), "h264");
        assert!(track("mjpeg (mjpeg)").is_motion_jpeg());
        assert!(!track("h264 (openh264)").is_motion_jpeg());
    }
}
