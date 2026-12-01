//! End to end on a synthetic project: export MP4 and GIF with edits, then decode the result.

use std::sync::Arc;

use media::audio::{AudioReader, WavSink};
use media::decode::VideoDecoder;
use media::encode::{Codec, Frame, Mp4Writer, VideoConfig, WriterOptions};
use model::{AudioTrackMeta, Click, CursorSample, InputLog, Project, ProjectDir, Range, RecordingMeta, SourceKind, SpeedRange, VideoTrackMeta};
use pipeline::{ExportFormat, ExportJob, ExportProgress, OpenProject, export};

const W: u32 = 1280;
const H: u32 = 720;

fn make_project(dir: &std::path::Path) -> ProjectDir {
    // As the recorder would: H.264, or Motion JPEG on machines without an H.264 encoder.
    make_project_with(dir, media::encode::recording_codec(Codec::H264, W, H, 30.0))
}

fn make_project_with(dir: &std::path::Path, codec: Codec) -> ProjectDir {
    let pd = ProjectDir(dir.to_path_buf());
    // Screen: 4 s at 30 fps of a light "app" with a moving dark block.
    let cfg = VideoConfig { width: W, height: H, fps: 30.0, codec, bitrate: 4_000_000, keyint_secs: 1.0, realtime: true };
    let mut w = Mp4Writer::create(&pd.file("screen.mp4"), &cfg, None, WriterOptions::default()).unwrap();
    let screen_codec = w.codec_description();
    for i in 0..120usize {
        let mut y = vec![220u8; (W * H) as usize];
        let bx = 100 + i * 8;
        for row in 300..380 {
            for col in bx..bx + 80 {
                y[row * W as usize + col] = 30;
            }
        }
        let uv = vec![128u8; (W * H / 2) as usize];
        w.write_video(i as f64 / 30.0, Frame::Nv12 { y: &y, y_stride: W as usize, uv: &uv, uv_stride: W as usize }).unwrap();
    }
    w.finish().unwrap();
    // Mic: 4 s of a 440 Hz tone.
    let mut mic = WavSink::create(&pd.file("mic.wav"), 48_000, 1).unwrap();
    let tone: Vec<f32> = (0..48_000 * 4).map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin() * 0.3).collect();
    mic.write(&tone).unwrap();
    mic.finish().unwrap();
    let meta = RecordingMeta {
        version: 1,
        id: "test".into(),
        created_at: RecordingMeta::now_rfc3339(),
        app_version: "1.0.0".into(),
        platform: "macos".into(),
        source: SourceKind::Display { name: "Test".into() },
        screen: VideoTrackMeta { file: "screen.mp4".into(), width: W, height: H, fps: 30.0, codec: screen_codec, start_offset: 0.0, duration: 4.0, scale: 1.0 },
        camera: None,
        mic: Some(AudioTrackMeta { file: "mic.wav".into(), sample_rate: 48_000, channels: 1, start_offset: 0.0, duration: 4.0, device: "Test mic".into() }),
        system_audio: None,
        input: "input.json".into(),
        duration: 4.0,
    };
    let mut input = InputLog {
        cursor: (0..240).map(|i| CursorSample { t: i as f64 / 60.0, x: 200.0 + i as f32 * 3.0, y: 340.0, shape: 0 }).collect(),
        clicks: vec![Click { t: 1.8, x: 900.0, y: 340.0, button: 0, up: Some(1.9) }],
        ..Default::default()
    };
    input.normalize();
    pd.save_recording(&meta).unwrap();
    pd.save_input(&meta, &input).unwrap();
    let mut project = Project::default();
    effects::regenerate_auto(&mut project.zoom, &input, W, H, 4.0);
    project.timeline.cuts.push(Range::new(2.5, 3.0));
    project.timeline.speed.push(SpeedRange { start: 0.5, end: 1.5, factor: 2.0 });
    pd.save_project(&project).unwrap();
    pd
}

#[test]
fn exports_mp4_and_gif_with_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let pd = make_project(tmp.path());
    let op = OpenProject::open(pd).unwrap();
    assert!(!op.project.zoom.segments.is_empty(), "auto zoom found the click");
    let comp = op.composition();
    assert!((comp.duration() - 3.0).abs() < 1e-6, "4 s − 0.5 s cut − 0.5 s saved by 2× = 3 s, got {}", comp.duration());

    if media::encode::working_encoders(Codec::H264).is_empty() {
        eprintln!("no H.264 encoder here; skipping the MP4 export (exports_a_motion_jpeg_recording covers GIF)");
        return;
    }
    let (w, h) = comp.canvas.output_size(720);
    let out = tmp.path().join("out.mp4");
    let progress = ExportProgress::default();
    let job = ExportJob { format: ExportFormat::Mp4(Codec::H264), path: out.clone(), width: w, height: h, fps: 30.0, quality: 0.7, watermark: true };
    let r = match export(&op, &comp, &job, &progress) {
        Ok(r) => r,
        Err(pipeline::PipelineError::Gpu(e)) => {
            eprintln!("no GPU, skipping: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    eprintln!("exported {} frames in {:.2}s with {} ({} KB)", r.frames, r.seconds, r.encoder, r.bytes / 1024);
    assert_eq!(r.frames, 90);
    assert_eq!(progress.fraction(), 1.0);
    let mut dec = VideoDecoder::open(&out).unwrap();
    let info = dec.info();
    assert_eq!((info.width, info.height), (w, h));
    assert!((info.duration - 3.0).abs() < 0.1, "duration {}", info.duration);
    // The zoomed-in frame around the click shows the screen edge-to-edge (no background).
    let t = comp.edit.src_to_out(1.9).unwrap();
    let f = dec.frame_at(t).unwrap().unwrap();
    let corner = f.y[(10 * w + 10) as usize];
    assert!(corner > 150, "zoomed in, the light app fills the corner (luma {corner})");
    let mut audio = AudioReader::open(&out).unwrap();
    let mut buf = vec![0f32; 9600];
    audio.seek(0.1).unwrap();
    audio.read(&mut buf).unwrap();
    let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
    assert!(rms > 0.1, "mic audio in the export (rms {rms})");
    // The sped-up span (output 0.5–1.0 s) is silent by default.
    audio.seek(0.7).unwrap();
    audio.read(&mut buf).unwrap();
    let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
    assert!(rms < 0.02, "sped-up audio is muted (rms {rms})");

    let gif = tmp.path().join("out.gif");
    let (gw, gh) = comp.canvas.output_size_for_width(480);
    let job = ExportJob { format: ExportFormat::Gif, path: gif.clone(), width: gw, height: gh, fps: 12.0, quality: 0.7, watermark: false };
    let r = export(&op, &comp, &job, &ExportProgress::default()).unwrap();
    assert_eq!(r.frames, 36);
    assert!(std::fs::metadata(&gif).unwrap().len() > 1000);

    // Cancelling removes the partial file.
    let progress = Arc::new(ExportProgress::default());
    progress.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let job = ExportJob {
        format: ExportFormat::Mp4(Codec::H264),
        path: tmp.path().join("cancel.mp4"),
        width: w,
        height: h,
        fps: 30.0,
        quality: 0.5,
        watermark: false,
    };
    assert!(matches!(export(&op, &comp, &job, &progress), Err(pipeline::PipelineError::Cancelled)));
    assert!(!tmp.path().join("cancel.mp4").exists());
    assert!(std::fs::read_dir(tmp.path()).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".partial")));
}

/// Computers without an H.264 encoder record Motion JPEG; the editor and export read it like any
/// recording (here: GIF, which needs no encoder, and MP4 through whatever H.264 encoder exists).
#[test]
fn exports_a_motion_jpeg_recording() {
    let tmp = tempfile::tempdir().unwrap();
    let pd = make_project_with(tmp.path(), Codec::Mjpeg);
    let op = OpenProject::open(pd).unwrap();
    assert!(op.meta.screen.is_motion_jpeg(), "{}", op.meta.screen.codec);
    let comp = op.composition();
    let gif = tmp.path().join("out.gif");
    let (gw, gh) = comp.canvas.output_size_for_width(320);
    let job = ExportJob { format: ExportFormat::Gif, path: gif.clone(), width: gw, height: gh, fps: 10.0, quality: 0.7, watermark: false };
    match export(&op, &comp, &job, &ExportProgress::default()) {
        Ok(r) => assert_eq!(r.frames, 30),
        Err(pipeline::PipelineError::Gpu(e)) => {
            eprintln!("no GPU, skipping: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    }
    if media::encode::working_encoders(Codec::H264).is_empty() {
        eprintln!("no H.264 encoder here; skipping the MP4 half");
        return;
    }
    let (w, h) = comp.canvas.output_size(720);
    let out = tmp.path().join("out.mp4");
    let job = ExportJob { format: ExportFormat::Mp4(Codec::H264), path: out.clone(), width: w, height: h, fps: 30.0, quality: 0.7, watermark: false };
    let r = export(&op, &comp, &job, &ExportProgress::default()).unwrap();
    assert_eq!(r.frames, 90);
    let mut dec = VideoDecoder::open(&out).unwrap();
    assert!((dec.info().duration - 3.0).abs() < 0.1, "duration {}", dec.info().duration);
    // Zoomed in on the click, the light app (luma 220 in the recording) fills the corner, at the
    // same brightness a hardware H.264 recording gives: no full/limited range mix-up.
    let t = comp.edit.src_to_out(1.9).unwrap();
    let f = dec.frame_at(t).unwrap().unwrap();
    let corner = f.y[(10 * w + 10) as usize];
    assert!((214..=226).contains(&corner), "corner luma {corner}");
}
