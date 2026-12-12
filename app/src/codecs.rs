//! The video encoders this computer has, and the optional OpenH264 download.
//!
//! H.264 normally comes from the OS or the GPU. Without one, recordings fall back to Motion JPEG
//! on their own (`media::encode::recording_codec`), and MP4 export needs Cisco's OpenH264.
//! Dollyscope downloads it from Cisco only when the person asks (the export dialog's card or
//! Settings → Recording), checks it against SHA-256 hashes compiled into the app, keeps it in the
//! data folder (`codecs/`) and turns it on; removing it turns it off. See `docs/openh264.md`.

use std::io::Read;
use std::path::{Path, PathBuf};

use media::encode::Codec;
use media::openh264::{self, Binary};

use crate::state::{ToastKind, Ui};

/// Where OpenH264 stands on this computer.
#[derive(Debug, Clone, PartialEq)]
pub enum OpenH264State {
    /// Cisco publishes no library for this OS and CPU.
    Unsupported,
    /// Not downloaded (or removed).
    Missing,
    /// Downloading, verifying and installing: 0–1.
    Downloading(f32),
    /// Downloaded, verified and turned on.
    Installed,
    /// The last attempt failed (the message says why); it can be retried.
    Failed(String),
}

/// What happens to the download, in order: [`OpenH264State::apply`] turns these into states.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The person asked for the download (or a retry).
    Start,
    Progress(f32),
    Done(Result<(), String>),
    Removed,
}

impl OpenH264State {
    /// The state after `event`. A second start while downloading, progress that would go
    /// backwards and results arriving when nothing is downloading are ignored.
    pub fn apply(&self, event: Event) -> OpenH264State {
        use OpenH264State::*;
        match (self, event) {
            (Unsupported, _) => Unsupported,
            (Downloading(p), Event::Start) => Downloading(*p),
            (_, Event::Start) => Downloading(0.0),
            (Downloading(p), Event::Progress(q)) => Downloading(q.clamp(*p, 1.0)),
            (Downloading(_), Event::Done(Ok(()))) => Installed,
            (Downloading(_), Event::Done(Err(e))) => Failed(e),
            (_, Event::Removed) => Missing,
            (state, Event::Progress(_) | Event::Done(_)) => state.clone(),
        }
    }
}

/// What the app knows about its encoders.
#[derive(Debug, Clone)]
pub struct Codecs {
    /// The OS/GPU H.264 encoders that work here; `None` until the background probe answers.
    pub hardware: Option<Vec<&'static str>>,
    pub openh264: OpenH264State,
    /// Install from this local copy of Cisco's `.bz2` (described by the `Binary`) instead of
    /// downloading it. Tests use it; nothing else sets it.
    pub local_source: Option<(PathBuf, &'static Binary)>,
}

impl Default for Codecs {
    fn default() -> Self {
        let openh264 = if openh264::binary_for_this_platform().is_some() { OpenH264State::Missing } else { OpenH264State::Unsupported };
        Self { hardware: None, openh264, local_source: None }
    }
}

impl Codecs {
    /// No OS/GPU H.264 encoder (known once probed): OpenH264 is how MP4 export works here.
    pub fn needs_openh264(&self) -> bool {
        self.hardware.as_ref().is_some_and(|h| h.is_empty())
    }

    /// Whether MP4 export can run (assumed until the probe says otherwise).
    pub fn can_export_h264(&self) -> bool {
        !self.needs_openh264() || self.openh264 == OpenH264State::Installed
    }

    /// Whether exports go through OpenH264, so the dialog credits Cisco.
    pub fn exports_with_openh264(&self) -> bool {
        self.needs_openh264() && self.openh264 == OpenH264State::Installed
    }
}

/// A person-facing name for an encoder.
pub fn encoder_label(name: &str) -> &'static str {
    match name.trim_end_matches("_hw") {
        "h264_videotoolbox" | "hevc_videotoolbox" => "VideoToolbox",
        "h264_nvenc" | "hevc_nvenc" => "NVIDIA NVENC",
        "h264_amf" | "hevc_amf" => "AMD AMF",
        "h264_mf" | "hevc_mf" => "Media Foundation",
        "h264_vaapi" | "hevc_vaapi" => "VA-API",
        "openh264" => "OpenH264",
        "mjpeg" => "Motion JPEG",
        _ => "built-in encoder",
    }
}

/// The download's size for the button ("0.6 MB").
pub fn download_size() -> String {
    openh264::binary_for_this_platform().map(|b| format!("{:.1} MB", b.bz2_size as f64 / 1e6)).unwrap_or_default()
}

/// At startup, off the UI thread: turns on an installed OpenH264 (verifying it again), probes
/// the OS/GPU H.264 & HEVC encoders, and checks whether the preferred Whisper model is cached.
pub fn init(s: &mut Ui) {
    let dir = s.paths.codecs();
    let models_dir = s.paths.models();
    s.spawn(
        move || {
            let openh264 = match openh264::activate_installed(&dir) {
                Ok(on) => Ok(on),
                Err(e) => {
                    // A damaged or altered copy: never load it, and offer a fresh download.
                    if let Some(bin) = openh264::binary_for_this_platform() {
                        let _ = openh264::remove(&dir, bin);
                    }
                    Err(e.to_string())
                }
            };
            let h264 = media::encode::hardware_encoders(Codec::H264);
            let hevc = !media::encode::working_encoders(Codec::Hevc).is_empty();
            let caption_info = captions::pick_model(captions::system_ram());
            let caption_ready = captions::is_downloaded(&models_dir, caption_info);
            (openh264, h264, hevc, caption_ready)
        },
        |s, (openh264, hardware, hevc, caption_ready), _| {
            s.codecs.hardware = Some(hardware);
            s.hevc_available = hevc;
            s.caption_model_downloaded = Some(caption_ready);
            match openh264 {
                Ok(true) => s.codecs.openh264 = OpenH264State::Installed,
                Ok(false) => {}
                Err(e) => {
                    log::warn!("OpenH264 didn't load: {e}");
                    s.codecs.openh264 = OpenH264State::Failed(format!("The installed copy didn't pass verification and was removed ({e})."));
                }
            }
        },
    );
}

/// Where the library comes from.
#[derive(Debug, Clone)]
pub enum Source {
    /// Cisco's server, the only place the app downloads it from.
    Url(&'static str),
    /// A local copy of the `.bz2` (tests).
    File(PathBuf),
}

/// Fetches, verifies and installs the library into `dir`, then (with `activate`) loads and
/// turns it on; a copy that won't load is deleted again. Blocking; `progress` gets 0–1.
pub fn run_download(source: &Source, dir: &Path, bin: &Binary, activate: bool, progress: impl FnMut(f32)) -> Result<PathBuf, String> {
    let reader: Box<dyn Read> = match source {
        Source::Url(url) => fetch(url)?,
        Source::File(path) => Box::new(std::fs::File::open(path).map_err(|e| format!("couldn't read {}: {e}", path.display()))?),
    };
    let path = openh264::install(reader, dir, bin, progress).map_err(|e| e.to_string())?;
    if activate && let Err(e) = openh264::activate(&path, bin) {
        let _ = openh264::remove(dir, bin);
        return Err(e.to_string());
    }
    Ok(path)
}

fn fetch(url: &str) -> Result<Box<dyn Read>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_global(Some(std::time::Duration::from_secs(180)))
        .build()
        .into();
    let res = agent
        .get(url)
        .header("User-Agent", concat!("Dollyscope/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("couldn't reach Cisco's server ({e})"))?;
    Ok(Box::new(res.into_body().into_reader()))
}

/// The person's go-ahead (a Download or Try Again button): fetches Cisco's library for this
/// platform in the background, then turns it on.
pub fn start_download(s: &mut Ui) {
    let (source, bin) = match &s.codecs.local_source {
        Some((path, bin)) => (Source::File(path.clone()), *bin),
        None => match openh264::binary_for_this_platform() {
            Some(bin) => (Source::Url(bin.url), bin),
            None => return,
        },
    };
    if matches!(s.codecs.openh264, OpenH264State::Downloading(_) | OpenH264State::Unsupported) {
        return;
    }
    s.codecs.openh264 = s.codecs.openh264.apply(Event::Start);
    let dir = s.paths.codecs();
    let post = s.poster();
    s.spawn(
        move || {
            let report = |p: f32| post(Box::new(move |s: &mut Ui, _: &mut rune::Tx| s.codecs.openh264 = s.codecs.openh264.apply(Event::Progress(p))));
            run_download(&source, &dir, bin, true, report)
        },
        |s, result, _| {
            let ok = result.is_ok();
            s.codecs.openh264 = s.codecs.openh264.apply(Event::Done(result.map(|_| ())));
            if ok {
                s.toast(ToastKind::Success, "H.264 export is ready", openh264::ATTRIBUTION);
            }
        },
    );
}

/// Turns OpenH264 off and deletes it (Settings → Recording).
pub fn remove(s: &mut Ui) {
    let Some(bin) = openh264::binary_for_this_platform() else { return };
    match openh264::remove(&s.paths.codecs(), bin) {
        Ok(()) => {
            s.codecs.openh264 = s.codecs.openh264.apply(Event::Removed);
            let body = if s.codecs.needs_openh264() {
                "MP4 export is off until you download it again. GIF export still works."
            } else {
                "Your computer's own H.264 encoder keeps working."
            };
            s.toast(ToastKind::Info, "OpenH264 removed", body);
        }
        Err(e) => s.toast(ToastKind::Error, "Couldn't remove OpenH264", format!("{e}. If an export is running, try again when it's done.")),
    }
}

/// Tests: a fake "library", its `.bz2` written into `dir`, and the `Binary` describing both (so
/// it passes the hash checks, though it is no library Cisco built and never loads).
#[cfg(test)]
pub fn fake_download(dir: &Path) -> (PathBuf, &'static Binary) {
    use std::io::Write;
    let lib: Vec<u8> = (0..100_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8).collect();
    let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::best());
    enc.write_all(&lib).unwrap();
    let bz2 = enc.finish().unwrap();
    let path = dir.join("libopenh264-test.so.bz2");
    std::fs::write(&path, &bz2).unwrap();
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let bin = Box::leak(Box::new(Binary {
        platform: "test",
        file: "libopenh264-test.so",
        url: "file:///nowhere",
        bz2_sha256: leak(openh264::sha256_hex(&bz2)),
        bz2_size: bz2.len() as u64,
        sha256: leak(openh264::sha256_hex(&lib)),
        size: lib.len() as u64,
    }));
    (path, bin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_state_machine() {
        use OpenH264State::*;
        let s = Missing.apply(Event::Start);
        assert_eq!(s, Downloading(0.0));
        assert_eq!(s.apply(Event::Start), Downloading(0.0), "a second click doesn't restart it");
        let s = s.apply(Event::Progress(0.4));
        assert_eq!(s.apply(Event::Progress(0.2)), Downloading(0.4), "progress never goes backwards");
        assert_eq!(s.apply(Event::Done(Ok(()))), Installed);
        let failed = s.apply(Event::Done(Err("checksum mismatch".into())));
        assert_eq!(failed, Failed("checksum mismatch".into()));
        assert_eq!(failed.apply(Event::Progress(0.9)), failed, "stray progress after the end is ignored");
        assert_eq!(failed.apply(Event::Start), Downloading(0.0), "retry");
        assert_eq!(Installed.apply(Event::Done(Ok(()))), Installed);
        assert_eq!(Installed.apply(Event::Removed), Missing);
        assert_eq!(Unsupported.apply(Event::Start), Unsupported);
    }

    #[test]
    fn installs_from_a_local_file_through_the_state_machine() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, bin) = fake_download(tmp.path());
        let dir = tmp.path().join("codecs");
        let mut state = OpenH264State::Missing.apply(Event::Start);
        let mut seen = Vec::new();
        let result = run_download(&Source::File(src.clone()), &dir, bin, false, |p| {
            seen.push(p);
            state = state.apply(Event::Progress(p));
        });
        assert_eq!(state, OpenH264State::Downloading(1.0));
        let path = result.clone().unwrap();
        assert!(openh264::is_installed(&dir, bin) && path.exists());
        assert!(seen.len() > 1 && seen.windows(2).all(|w| w[0] <= w[1]));
        state = state.apply(Event::Done(result.map(|_| ())));
        assert_eq!(state, OpenH264State::Installed);
        state = state.apply(Event::Removed);
        openh264::remove(&dir, bin).unwrap();
        assert_eq!(state, OpenH264State::Missing);
        assert!(!openh264::is_installed(&dir, bin));

        // A corrupted copy fails verification and leaves nothing behind; a retry starts over.
        let mut bytes = std::fs::read(&src).unwrap();
        let mid = bytes.len() / 2;
        bytes[mid] ^= 0x10;
        std::fs::write(&src, &bytes).unwrap();
        state = state.apply(Event::Start);
        let err = run_download(&Source::File(src), &dir, bin, false, |_| {}).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        state = state.apply(Event::Done(Err(err)));
        assert!(matches!(&state, OpenH264State::Failed(e) if e.contains("checksum")));
        assert!(!openh264::library_path(&dir, bin).exists());
        assert_eq!(state.apply(Event::Start), OpenH264State::Downloading(0.0));

        // A file that isn't there.
        let err = run_download(&Source::File(tmp.path().join("missing.bz2")), &dir, bin, false, |_| {}).unwrap_err();
        assert!(err.contains("couldn't read"), "{err}");
    }

    #[test]
    fn a_verified_file_that_will_not_load_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let (src, bin) = fake_download(tmp.path());
        let dir = tmp.path().join("codecs");
        // Passes the hashes in its `Binary`, but it's not a library (and not one Cisco built).
        let err = run_download(&Source::File(src), &dir, bin, true, |_| {}).unwrap_err();
        assert!(err.contains("didn't load") && err.contains("Cisco"), "{err}");
        assert!(!openh264::is_installed(&dir, bin) && !openh264::library_path(&dir, bin).exists());
        assert!(!openh264::is_active());
    }

    #[test]
    fn export_availability() {
        let mut c = Codecs { hardware: None, openh264: OpenH264State::Missing, local_source: None };
        assert!(c.can_export_h264() && !c.needs_openh264(), "assumed until probed");
        c.hardware = Some(vec!["h264_vaapi"]);
        assert!(c.can_export_h264() && !c.exports_with_openh264());
        c.hardware = Some(vec![]);
        assert!(!c.can_export_h264() && c.needs_openh264());
        c.openh264 = OpenH264State::Installed;
        assert!(c.can_export_h264() && c.exports_with_openh264());
        assert_eq!(encoder_label("h264_mf_hw"), "Media Foundation");
    }
}
