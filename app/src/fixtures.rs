//! A small synthetic recording for snapshots, tests and the first-run sample: an app window with
//! a sidebar and content rows, a pointer that travels and clicks, and a tone on the mic track.

use std::path::Path;

use media::encode::{Codec, Frame, Mp4Writer, VideoConfig, WriterOptions};
use model::{AudioTrackMeta, Click, CursorSample, InputLog, KeyPress, Library, Mods, Project, ProjectDir, RecordingMeta, SourceKind, VideoTrackMeta};

const W: u32 = 1600;
const H: u32 = 1000;
const FPS: f64 = 30.0;
const SECS: f64 = 6.0;

fn rect(y: &mut [u8], x0: usize, y0: usize, w: usize, h: usize, v: u8) {
    for row in y0..(y0 + h).min(H as usize) {
        let start = row * W as usize + x0.min(W as usize);
        let end = row * W as usize + (x0 + w).min(W as usize);
        y[start..end].fill(v);
    }
}

fn chroma(uv: &mut [u8], x0: usize, y0: usize, w: usize, h: usize, cb: u8, cr: u8) {
    for row in (y0 / 2)..((y0 + h) / 2).min(H as usize / 2) {
        for col in (x0 / 2)..((x0 + w) / 2).min(W as usize / 2) {
            let i = row * W as usize + col * 2;
            uv[i] = cb;
            uv[i + 1] = cr;
        }
    }
}

/// One frame of the fake app at time `t`.
fn frame(t: f64) -> (Vec<u8>, Vec<u8>) {
    let mut y = vec![235u8; (W * H) as usize];
    let mut uv = vec![128u8; (W * H / 2) as usize];
    rect(&mut y, 0, 0, W as usize, 64, 210); // title bar
    rect(&mut y, 0, 64, 300, H as usize - 64, 52); // sidebar
    for i in 0..8 {
        rect(&mut y, 28, 110 + i * 54, 200 - (i * 13) % 70, 14, if i == 2 { 235 } else { 150 });
    }
    // Content rows.
    for i in 0..9 {
        let w = 420 + (i * 97) % 520;
        rect(&mut y, 360, 120 + i * 70, w, 16, 120);
        rect(&mut y, 360, 144 + i * 70, w / 2, 10, 175);
    }
    // A button that turns blue after the click at 2 s, and a text field that fills while typing.
    let pressed = t >= 2.0;
    rect(&mut y, 1180, 140, 240, 56, if pressed { 105 } else { 80 });
    chroma(&mut uv, 1180, 140, 240, 56, if pressed { 190 } else { 150 }, if pressed { 100 } else { 120 });
    rect(&mut y, 1180, 260, 340, 48, 250);
    let typed = (((t - 3.2).max(0.0) * 9.0) as usize).min(26);
    rect(&mut y, 1192, 276, typed * 11, 16, 60);
    (y, uv)
}

/// Writes the sample project into `library` (once) and returns it.
pub fn sample_project(library: &Path) -> Option<ProjectDir> {
    match try_sample_project(library) {
        Ok(dir) => Some(dir),
        Err(e) => {
            log::warn!("sample project: {e}");
            None
        }
    }
}

/// [`sample_project`], saying what failed.
pub fn try_sample_project(library: &Path) -> Result<ProjectDir, String> {
    let lib = Library::new(library);
    if let Some(e) = lib.list().into_iter().find(|e| e.title == "Sample recording") {
        return Ok(e.dir);
    }
    let dir = lib.create_dir("sample").map_err(|e| format!("library folder: {e}"))?;
    // Recorded as this computer would: H.264, or Motion JPEG without an H.264 encoder.
    let codec = media::encode::recording_codec(Codec::H264, W, H, FPS);
    // Encoded like a recording (realtime), which also falls back to Motion JPEG if the encoder refuses.
    let cfg = VideoConfig { width: W, height: H, fps: FPS, codec, bitrate: 6_000_000, keyint_secs: 1.0, realtime: true };
    let mut w = Mp4Writer::create(&dir.file("screen.mp4"), &cfg, None, WriterOptions::default()).map_err(|e| format!("screen video ({codec:?}): {e}"))?;
    let screen_codec = w.codec_description();
    let n = (SECS * FPS) as usize;
    for i in 0..n {
        let t = i as f64 / FPS;
        let (y, uv) = frame(t);
        w.write_video(t, Frame::Nv12 { y: &y, y_stride: W as usize, uv: &uv, uv_stride: W as usize })
            .map_err(|e| format!("screen frame {i} ({}): {e}", w.encoder_name()))?;
    }
    w.finish().map_err(|e| format!("finishing the screen video: {e}"))?;
    let mut mic = media::audio::WavSink::create(&dir.file("mic.wav"), 48_000, 1).map_err(|e| format!("mic track: {e}"))?;
    let tone: Vec<f32> = (0..(48_000.0 * SECS) as usize).map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 220.0 / 48_000.0).sin() * 0.12).collect();
    mic.write(&tone).map_err(|e| format!("mic track: {e}"))?;
    mic.finish().map_err(|e| format!("mic track: {e}"))?;
    // The pointer glides to the button, clicks at 2 s, moves to the field, clicks and types.
    let path = |t: f64| -> (f32, f32) {
        if t < 1.8 {
            let k = (t / 1.8) as f32;
            (700.0 + k * 590.0, 600.0 - k * 432.0)
        } else if t < 2.6 {
            (1290.0, 168.0)
        } else if t < 3.1 {
            let k = ((t - 2.6) / 0.5) as f32;
            (1290.0 + k * 60.0, 168.0 + k * 116.0)
        } else {
            (1350.0, 284.0)
        }
    };
    let cursor = (0..(SECS * 60.0) as usize).map(|i| {
        let t = i as f64 / 60.0;
        let (x, y) = path(t);
        CursorSample { t, x, y, shape: if t > 3.0 { 1 } else { 0 } }
    });
    let keys = (0..26).map(|i| KeyPress { t: 3.25 + i as f64 / 9.0, key: None, mods: Mods::default() });
    let mut input = InputLog {
        cursor: cursor.collect(),
        clicks: vec![Click { t: 2.0, x: 1290.0, y: 168.0, button: 0, up: Some(2.1) }, Click { t: 3.1, x: 1350.0, y: 284.0, button: 0, up: Some(3.18) }],
        keys: keys.collect(),
        shapes: vec![model::CursorShape::default(), model::CursorShape { kind: model::CursorKind::IBeam, ..Default::default() }],
        ..Default::default()
    };
    input.normalize();
    let meta = RecordingMeta {
        version: model::RECORDING_VERSION,
        id: "sample".into(),
        created_at: RecordingMeta::now_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        platform: capture::platform_name().into(),
        source: SourceKind::Window { app: "Sample App".into(), title: "Dashboard".into() },
        screen: VideoTrackMeta { file: "screen.mp4".into(), width: W, height: H, fps: FPS, codec: screen_codec, start_offset: 0.0, duration: SECS, scale: 2.0 },
        camera: None,
        mic: Some(AudioTrackMeta { file: "mic.wav".into(), sample_rate: 48_000, channels: 1, start_offset: 0.0, duration: SECS, device: "Sample mic".into() }),
        system_audio: None,
        input: "input.json".into(),
        duration: SECS,
    };
    dir.save_recording(&meta).map_err(|e| format!("recording.json: {e}"))?;
    dir.save_input(&meta, &input).map_err(|e| format!("input.json: {e}"))?;
    let mut project = Project { title: "Sample recording".into(), ..Project::default() };
    effects::regenerate_auto(&mut project.zoom, &input, W, H, SECS);
    dir.save_project(&project).map_err(|e| format!("project.json: {e}"))?;
    capture::recorder::write_thumbnail(&dir, SECS);
    Ok(dir)
}

/// Adds a tiny synthetic webcam track (`camera.mp4`: warm studio portrait backdrop + stylized
/// silhouette) to an existing sample project so the webcam-bubble scene renders a real camera
/// frame without ever opening the user's real webcam.
pub fn ensure_camera_track(dir: &ProjectDir) -> Option<VideoTrackMeta> {
    const CW: u32 = 320;
    const CH: u32 = 240;
    let cam_path = dir.file("camera.mp4");
    if !cam_path.exists() {
        let codec = media::encode::recording_codec(Codec::H264, CW, CH, 15.0);
        let cfg = VideoConfig { width: CW, height: CH, fps: 15.0, codec, bitrate: 800_000, keyint_secs: 1.0, realtime: true };
        let mut w = Mp4Writer::create(&cam_path, &cfg, None, WriterOptions::default()).ok()?;
        let mut y = vec![0u8; (CW * CH) as usize];
        let mut uv = vec![128u8; (CW * CH / 2) as usize];
        for row in 0..CH as usize {
            for col in 0..CW as usize {
                let fx = col as f32 / CW as f32;
                let fy = row as f32 / CH as f32;
                // Warm studio background gradient.
                let mut luma = (58.0 + fx * 36.0 + (1.0 - fy) * 44.0) as u8;
                // Stylized head + shoulders silhouette.
                let dx_h = (fx - 0.5) * 1.33;
                let dy_h = fy - 0.42;
                let in_head = dx_h * dx_h + dy_h * dy_h < 0.048;
                let dx_s = (fx - 0.5) * 1.1;
                let dy_s = fy - 0.98;
                let in_shoulders = dx_s * dx_s * 0.7 + dy_s * dy_s < 0.16;
                if in_head {
                    luma = 196;
                } else if in_shoulders {
                    luma = 48;
                }
                y[row * CW as usize + col] = luma;
                if row % 2 == 0 && col % 2 == 0 {
                    let i = (row / 2) * CW as usize + col;
                    if in_head {
                        uv[i] = 112;
                        uv[i + 1] = 148;
                    } else if in_shoulders {
                        uv[i] = 144;
                        uv[i + 1] = 116;
                    } else {
                        uv[i] = 116;
                        uv[i + 1] = 142;
                    }
                }
            }
        }
        for i in 0..90usize {
            let _ = w.write_video(i as f64 / 15.0, Frame::Nv12 { y: &y, y_stride: CW as usize, uv: &uv, uv_stride: CW as usize });
        }
        let codec_desc = w.codec_description();
        w.finish().ok()?;
        return Some(VideoTrackMeta {
            file: "camera.mp4".into(),
            width: CW,
            height: CH,
            fps: 15.0,
            codec: codec_desc,
            start_offset: 0.0,
            duration: SECS,
            scale: 1.0,
        });
    }
    Some(VideoTrackMeta { file: "camera.mp4".into(), width: CW, height: CH, fps: 15.0, codec: "h264".into(), start_offset: 0.0, duration: SECS, scale: 1.0 })
}
