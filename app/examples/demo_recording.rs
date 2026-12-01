//! Builds the marketing site's demo recording and exports it with Dollyscope's own pipeline.
//! Driven by `scripts/demo/make-demo.sh`; see that script for the whole flow.
//!
//! ```text
//! demo_recording project <frames-dir> <project-dir>
//!     Turns rendered frames (f00000.png …) and their timeline.json into a project folder exactly
//!     like a recording: screen.mp4 written by media's Mp4Writer, the input log (pointer, clicks,
//!     keys, cursor shapes, and on-screen activity found by the recorder's ActivityAnalyzer),
//!     recording.json, project.json with auto zoom detected from the input, and a thumbnail.
//!
//! demo_recording export <project-dir> <before|after> <out.mp4> [--background ID] [--fps N]
//!                       [--quality Q] [--keys] [--height H]
//!     Exports the project through pipeline::export with one of two looks:
//!     after  — Dollyscope's defaults on a 16:9 canvas: auto zoom, the backdrop preset, padding,
//!              rounded corners, shadow, the enlarged smoothed cursor and click ripples.
//!     before — what a plain screen recorder shows: no zoom, the screen full-bleed (no backdrop,
//!              padding, corners or shadow), a normal-size, unsmoothed, always-visible cursor and
//!              no ripples.
//! ```

use std::io::Cursor;
use std::path::{Path, PathBuf};

use media::encode::{Codec, Frame, Mp4Writer, VideoConfig, WriterOptions};
use model::{
    Aspect, Background, Click, CursorKind, CursorSample, CursorShape, InputLog, KeyDetail, KeyPress, Mods, Project, ProjectDir, RecordingMeta, Rgba,
    SourceKind, VideoTrackMeta,
};
use pipeline::{ExportFormat, ExportJob, ExportProgress, OpenProject};
use serde::Deserialize;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// What scripts/demo/render-frames.mjs writes next to the frames (positions in video pixels).
#[derive(Deserialize)]
struct Timeline {
    width: u32,
    height: u32,
    scale: f64,
    fps: f64,
    duration: f64,
    frames: usize,
    title: String,
    /// `[t, x, y]`, logged the way the recorder does (on movement, or every 100 ms when still).
    cursor: Vec<(f64, f32, f32)>,
    clicks: Vec<TlClick>,
    keys: Vec<TlKey>,
    /// Pointer shape per frame: 0 arrow, 1 pointing hand, 2 I-beam.
    shapes: Vec<u16>,
}

#[derive(Deserialize)]
struct TlClick {
    t: f64,
    up: f64,
    x: f32,
    y: f32,
    button: u8,
}

#[derive(Deserialize)]
struct TlKey {
    t: f64,
    key: String,
    shift: bool,
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("project") if args.len() == 3 => build_project(Path::new(&args[1]), Path::new(&args[2])),
        Some("export") if args.len() >= 4 => export(&args[1..]),
        _ => Err("usage: demo_recording project <frames-dir> <project-dir> | export <project-dir> <before|after> <out.mp4> [--background ID] [--fps N] [--quality Q] [--keys] [--height H]".into()),
    };
    if let Err(e) = result {
        eprintln!("demo_recording: {e}");
        std::process::exit(1);
    }
}

/// Decodes one PNG frame into tightly packed RGBA (Chrome writes opaque screenshots as RGB; the
/// decoder adds the alpha channel).
fn read_png(path: &Path, w: u32, h: u32) -> Result<Vec<u8>> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().ok_or("PNG too large")?];
    let info = reader.next_frame(&mut buf)?;
    if (info.width, info.height) != (w, h) || info.color_type != png::ColorType::Rgba {
        return Err(format!("{}: {}×{} {:?}, expected {w}×{h} RGB(A)", path.display(), info.width, info.height, info.color_type).into());
    }
    buf.truncate(info.buffer_size());
    Ok(buf)
}

fn build_project(frames_dir: &Path, project_dir: &Path) -> Result<()> {
    let tl: Timeline = serde_json::from_slice(&std::fs::read(frames_dir.join("timeline.json"))?)?;
    let (w, h, fps) = (tl.width, tl.height, tl.fps);
    if project_dir.exists() {
        std::fs::remove_dir_all(project_dir)?;
    }
    std::fs::create_dir_all(project_dir)?;
    let dir = ProjectDir(project_dir.to_path_buf());

    // Screen track: the frames through the same writer the recorder and the sample project use.
    // Bitrate as for a live recording (0.16 bits per pixel per frame), encoded for quality.
    let cfg = VideoConfig {
        width: w,
        height: h,
        fps,
        codec: Codec::H264,
        bitrate: VideoConfig::bitrate_for(w, h, fps, 1.0, true),
        keyint_secs: 1.0,
        realtime: false,
    };
    let mut writer = Mp4Writer::create(&dir.file("screen.mp4"), &cfg, None, WriterOptions::default())?;
    // The recorder samples the picture every 0.15 s to find where it changes (the text caret
    // while typing, for auto zoom); run the same analyzer over the same frames.
    let mut analyzer = capture::activity::ActivityAnalyzer::new(w, h, 0.15);
    let started = std::time::Instant::now();
    for i in 0..tl.frames {
        let t = i as f64 / fps;
        let rgba = read_png(&frames_dir.join(format!("f{i:05}.png")), w, h)?;
        writer.write_video(t, Frame::Rgba { data: &rgba, stride: w as usize * 4 })?;
        if analyzer.wants(t) {
            let luma: Vec<u8> = rgba.as_chunks::<4>().0.iter().map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8).collect();
            analyzer.feed_luma(t, &luma, w as usize);
        }
        if (i + 1) % 60 == 0 || i + 1 == tl.frames {
            eprint!("\r  encoded {}/{} frames", i + 1, tl.frames);
        }
    }
    let encoder = writer.encoder_name();
    writer.finish()?;
    eprintln!(" ({encoder}, {:.1} s)", started.elapsed().as_secs_f64());

    // Input log.
    let shape_at = |t: f64| tl.shapes.get(((t * fps).round() as usize).min(tl.frames.saturating_sub(1))).copied().unwrap_or(0);
    let shape = |kind| CursorShape { kind, scale: tl.scale as f32, ..CursorShape::default() };
    let mut input = InputLog {
        cursor: tl.cursor.iter().map(|&(t, x, y)| CursorSample { t, x, y, shape: shape_at(t) }).collect(),
        activity: analyzer.regions,
        clicks: tl.clicks.iter().map(|c| Click { t: c.t, x: c.x, y: c.y, button: c.button, up: Some(c.up) }).collect(),
        keys: tl.keys.iter().map(|k| KeyPress { t: k.t, key: Some(k.key.clone()), mods: Mods { shift: k.shift, ..Mods::default() } }).collect(),
        shapes: vec![shape(CursorKind::Arrow), shape(CursorKind::Pointer), shape(CursorKind::IBeam)],
        // Labels for every key, as with "Record all keys" on. Exports still show only shortcuts
        // and special keys unless the project's keystroke mode is changed.
        key_detail: KeyDetail::Full,
        has_clicks: true,
    };
    input.normalize();

    let meta = RecordingMeta {
        version: model::RECORDING_VERSION,
        id: "fernwork-demo".into(),
        created_at: RecordingMeta::now_rfc3339(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        platform: "macos".into(),
        source: SourceKind::Window { app: "Fernwork".into(), title: "Website relaunch".into() },
        screen: VideoTrackMeta {
            file: "screen.mp4".into(),
            width: w,
            height: h,
            fps,
            codec: "h264".into(),
            start_offset: 0.0,
            duration: tl.duration,
            scale: tl.scale,
        },
        camera: None,
        mic: None,
        system_audio: None,
        input: "input.json".into(),
        duration: tl.duration,
    };
    dir.save_recording(&meta)?;
    dir.save_input(&meta, &input)?;
    let mut project = Project { title: format!("Fernwork — {}", tl.title), ..Project::default() };
    effects::regenerate_auto(&mut project.zoom, &input, w, h, tl.duration);
    dir.save_project(&project)?;
    capture::recorder::write_thumbnail(&dir, tl.duration);

    eprintln!(
        "  project {}: {w}×{h} @ {fps} fps, {:.2} s, {} pointer samples, {} clicks, {} keys, {} activity regions",
        project_dir.display(),
        tl.duration,
        input.cursor.len(),
        input.clicks.len(),
        input.keys.len(),
        input.activity.len()
    );
    for s in &project.zoom.segments {
        eprintln!("  auto zoom {:.2}–{:.2} s at {:.1}×", s.start, s.end, s.level);
    }
    Ok(())
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn export(args: &[String]) -> Result<()> {
    let (project_dir, look, out) = (Path::new(&args[0]), args[1].as_str(), PathBuf::from(&args[2]));
    let fps: f64 = flag(args, "--fps").unwrap_or("60").parse()?;
    let quality: f32 = flag(args, "--quality").unwrap_or("1").parse()?;
    let short: u32 = flag(args, "--height").unwrap_or("900").parse()?;
    let background = flag(args, "--background").unwrap_or("nightfall");
    let keys = args.iter().any(|a| a == "--keys");

    let mut op = OpenProject::open(ProjectDir(project_dir.to_path_buf()))?;
    let p = &mut op.project;
    // Both looks use a 16:9 canvas so they match the site's 1600×900 frame.
    p.layout.aspect = Aspect::Wide;
    match look {
        "after" => {
            // Dollyscope's defaults (auto zoom, padding, corners, shadow, cursor, ripples) on the
            // chosen backdrop.
            p.background = Background::Preset { id: background.into() };
            p.keystrokes.show = keys;
        }
        "before" => {
            p.zoom.auto = false;
            p.zoom.segments.clear();
            p.layout.padding = 0.0;
            p.layout.radius = 0.0;
            p.layout.shadow = 0.0;
            p.layout.inset = 0.0;
            p.background = Background::Solid { color: Rgba::rgb(0, 0, 0) };
            p.cursor.size = 1.0;
            p.cursor.smoothing = 0.0;
            p.cursor.click_ripples = false;
            p.cursor.hide_when_idle = false;
            p.keystrokes.show = false;
        }
        other => return Err(format!("unknown look {other:?} (before or after)").into()),
    }
    let comp = op.composition();
    let (w, h) = comp.canvas.output_size(short);
    let format = if out.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("gif")) {
        ExportFormat::Gif
    } else {
        ExportFormat::Mp4(Codec::H264)
    };
    let job = ExportJob { format, path: out.clone(), width: w, height: h, fps, quality };
    let progress = ExportProgress::default();
    let r = pipeline::export(&op, &comp, &job, &progress)?;
    eprintln!(
        "  {look}: {} ({w}×{h}, {} frames @ {fps} fps = {:.2} s, {:.2} MB, {} in {:.1} s)",
        r.path.display(),
        r.frames,
        comp.duration(),
        r.bytes as f64 / 1e6,
        r.encoder,
        r.seconds
    );
    if look == "after" {
        for s in op.project.zoom.active() {
            eprintln!("    zoom {:.2}–{:.2} s at {:.1}× ({:?})", s.start, s.end, s.level, s.focus);
        }
    }
    Ok(())
}
