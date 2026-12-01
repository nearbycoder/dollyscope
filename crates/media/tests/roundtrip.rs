//! Encode → decode round trips on the real FFmpeg build and this machine's encoders.

use media::audio::{AudioReader, MIX_CHANNELS, MIX_RATE, WavSink};
use media::decode::VideoDecoder;
use media::encode::{AudioConfig, Codec, Frame, Mp4Writer, VideoConfig, WriterOptions, working_encoders};
use media::gif::GifWriter;

const W: u32 = 640;
const H: u32 = 360;
const FPS: f64 = 30.0;

/// A frame whose top-left 64×64 block encodes the frame index in its luma, over a gradient.
fn synth_nv12(i: usize) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (W as usize, H as usize);
    let mut y = vec![0u8; w * h];
    for row in 0..h {
        for col in 0..w {
            y[row * w + col] = if row < 64 && col < 64 { (40 + (i * 3) % 180) as u8 } else { (16 + (col + row + i * 4) % 200) as u8 };
        }
    }
    let uv = vec![128u8; w * h / 2];
    (y, uv)
}

fn block_luma(y: &[u8]) -> f64 {
    let w = W as usize;
    let mut sum = 0u64;
    for row in 16..48 {
        for col in 16..48 {
            sum += y[row * w + col] as u64;
        }
    }
    sum as f64 / (32.0 * 32.0)
}

fn index_from_luma(l: f64) -> usize {
    ((l - 40.0) / 3.0).round() as usize
}

fn write_clip(path: &std::path::Path, frames: usize, fragmented: bool, codec: Codec) -> &'static str {
    // Recordings are video-only (audio goes to separate WAVs); fragmented MP4 can't carry AAC's
    // priming delay in an edit list, so the muxer would shift video timestamps instead.
    let with_audio = !fragmented;
    let cfg = VideoConfig { width: W, height: H, fps: FPS, codec, bitrate: 4_000_000, keyint_secs: 0.5, realtime: false };
    let mut w = Mp4Writer::create(path, &cfg, with_audio.then(AudioConfig::default), WriterOptions { fragmented }).expect("create writer");
    let name = w.encoder_name();
    let samples_per_frame = (MIX_RATE as f64 / FPS) as usize;
    let mut phase = 0usize;
    for i in 0..frames {
        let (y, uv) = synth_nv12(i);
        w.write_video(i as f64 / FPS, Frame::Nv12 { y: &y, y_stride: W as usize, uv: &uv, uv_stride: W as usize }).unwrap();
        let mut audio = Vec::with_capacity(samples_per_frame * 2);
        for _ in 0..samples_per_frame {
            let s = (phase as f64 * 2.0 * std::f64::consts::PI * 1000.0 / MIX_RATE as f64).sin() as f32 * 0.5;
            audio.push(s);
            audio.push(s);
            phase += 1;
        }
        if with_audio {
            w.write_audio(&audio).unwrap();
        }
    }
    w.finish().unwrap();
    name
}

/// Whether this machine can encode H.264 with an OS/GPU encoder. CI runners without one skip
/// the H.264 tests (Motion JPEG covers the same paths in tests/mjpeg.rs); set
/// DOLLYSCOPE_REQUIRE_H264=1 to make a missing encoder a failure instead.
fn h264_or_skip(test: &str) -> bool {
    if !working_encoders(Codec::H264).is_empty() {
        return true;
    }
    assert!(std::env::var_os("DOLLYSCOPE_REQUIRE_H264").is_none(), "no H.264 encoder on this machine");
    eprintln!("{test}: no H.264 encoder on this machine; skipped");
    false
}

#[test]
fn h264_round_trip_with_seeking_and_audio() {
    if !h264_or_skip("h264_round_trip_with_seeking_and_audio") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    let encoder = write_clip(&path, 60, false, Codec::H264);
    eprintln!("encoded with {encoder}");

    let mut dec = VideoDecoder::open(&path).unwrap();
    let info = dec.info();
    assert_eq!((info.width, info.height), (W, H));
    assert!((info.duration - 2.0).abs() < 0.1, "duration {}", info.duration);

    let mut n = 0;
    let mut prev = -1.0;
    while let Some(f) = dec.next_frame().unwrap() {
        assert!(f.pts > prev, "pts increases");
        prev = f.pts;
        let idx = index_from_luma(block_luma(&f.y));
        assert_eq!(idx, n, "frame {n} decodes as {idx} (pts {})", f.pts);
        n += 1;
    }
    assert_eq!(n, 60);

    // Random access, backwards and forwards.
    for &t in &[1.5, 0.2, 1.9, 1.0, 1.05, 0.95] {
        let f = dec.frame_at(t).unwrap().expect("frame");
        let expect = (t * FPS + 1e-6).floor() as usize;
        let idx = index_from_luma(block_luma(&f.y));
        assert_eq!(idx, expect, "frame_at({t}) gave index {idx} pts {}", f.pts);
    }

    let mut audio = AudioReader::open(&path).unwrap();
    audio.seek(1.0).unwrap();
    let mut buf = vec![0f32; (MIX_RATE as usize / 2) * MIX_CHANNELS];
    let got = audio.read(&mut buf).unwrap();
    assert!(got > 20_000, "read {got} frames");
    let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
    assert!((rms - 0.5 / 2f32.sqrt()).abs() < 0.05, "rms {rms}");
}

#[test]
fn fragmented_recording_reads_and_remuxes_for_exact_seeking() {
    if !h264_or_skip("fragmented_recording_reads_and_remuxes_for_exact_seeking") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rec.mp4");
    write_clip(&path, 45, true, Codec::H264);
    // Crash-safe file: readable front to back.
    let mut dec = VideoDecoder::open(&path).unwrap();
    let mut n = 0;
    while let Some(f) = dec.next_frame().unwrap() {
        assert_eq!(index_from_luma(block_luma(&f.y)), n);
        n += 1;
    }
    assert_eq!(n, 45);
    // A truncated copy (a crash mid-write) still remuxes up to the damage.
    let bytes = std::fs::read(&path).unwrap();
    let cut = dir.path().join("cut.mp4");
    std::fs::write(&cut, &bytes[..bytes.len() * 2 / 3]).unwrap();
    media::encode::remux_to_mp4(&cut, &dir.path().join("cut-fixed.mp4")).unwrap();
    // The remuxed copy seeks exactly.
    let fixed = dir.path().join("fixed.mp4");
    media::encode::remux_to_mp4(&path, &fixed).unwrap();
    let mut dec = VideoDecoder::open(&fixed).unwrap();
    for (t, expect) in [(0.9, 27), (0.2, 6), (1.45, 43)] {
        let f = dec.frame_at(t).unwrap().unwrap();
        assert_eq!(index_from_luma(block_luma(&f.y)), expect, "t={t} pts={}", f.pts);
    }
}

#[test]
fn hevc_round_trip_when_available() {
    if working_encoders(Codec::Hevc).is_empty() {
        eprintln!("no HEVC encoder here; skipping");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hevc.mp4");
    write_clip(&path, 30, false, Codec::Hevc);
    let mut dec = VideoDecoder::open(&path).unwrap();
    let f = dec.frame_at(0.5).unwrap().unwrap();
    assert_eq!(index_from_luma(block_luma(&f.y)), 15);
}

#[test]
fn bgra_input_converts() {
    if !h264_or_skip("bgra_input_converts") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bgra.mp4");
    let cfg = VideoConfig { width: W, height: H, fps: FPS, codec: Codec::H264, bitrate: 3_000_000, keyint_secs: 1.0, realtime: true };
    let mut w = Mp4Writer::create(&path, &cfg, None, WriterOptions::default()).unwrap();
    let mut bgra = vec![0u8; (W * H * 4) as usize];
    for px in bgra.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[255, 0, 0, 255]); // pure blue
    }
    for i in 0..10 {
        w.write_video(i as f64 / FPS, Frame::Bgra { data: &bgra, stride: W as usize * 4 }).unwrap();
    }
    w.finish().unwrap();
    let (tw, th, rgba) = media::decode::thumbnail_rgba(&path, 0.1, 64, 64).unwrap();
    assert!(tw <= 64 && th <= 64);
    let mid = ((th / 2 * tw + tw / 2) * 4) as usize;
    let px = &rgba[mid..mid + 3];
    assert!(px[2] > 200 && px[0] < 40 && px[1] < 40, "blue survives the round trip: {px:?}");
}

#[test]
fn wav_sink_and_reader_resample() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mic.wav");
    let mut sink = WavSink::create(&path, 44_100, 1).unwrap();
    let tone: Vec<f32> = (0..44_100 * 2).map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 440.0 / 44_100.0).sin() * 0.25).collect();
    sink.write(&tone).unwrap();
    sink.finish().unwrap();
    let mut r = AudioReader::open(&path).unwrap();
    assert!((r.duration() - 2.0).abs() < 0.01);
    let mut buf = vec![0f32; 48_000 * 2 * 3];
    let frames = r.read(&mut buf).unwrap();
    assert!((frames as i64 - 96_000).abs() < 200, "2 s at 48 kHz, got {frames}");
    // Mono upmixes to both channels.
    assert!((buf[2000] - buf[2001]).abs() < 1e-3);
    r.seek(1.0).unwrap();
    let mut one = vec![0f32; 4800 * 2];
    r.read(&mut one).unwrap();
    assert!(one.iter().any(|s| s.abs() > 0.1));
}

#[test]
fn gif_writer_stores_only_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.gif");
    let (w, h) = (120u32, 80u32);
    let mut g = GifWriter::create(&path, w, h, 10.0).unwrap();
    let mut frame = vec![255u8; (w * h * 4) as usize];
    for i in 0..10 {
        // A 10×10 square moves right; the rest stays white.
        for px in frame.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[255, 255, 255, 255]);
        }
        for y in 30..40 {
            for x in (i * 10)..(i * 10 + 10) {
                let k = (y * w as usize + x) * 4;
                frame[k..k + 4].copy_from_slice(&[200, 30, 30, 255]);
            }
        }
        g.push(&frame).unwrap();
        g.push(&frame).unwrap(); // duplicate frames merge into a longer delay
    }
    g.finish().unwrap();
    let file = std::fs::File::open(&path).unwrap();
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut d = opts.read_info(file).unwrap();
    let mut count = 0;
    let mut total_delay = 0u32;
    while let Some(f) = d.read_next_frame().unwrap() {
        if count > 0 {
            assert!(f.width < w as u16, "later frames store only the changed rectangle");
        }
        total_delay += f.delay as u32;
        count += 1;
    }
    assert_eq!(count, 10);
    assert!((total_delay as i32 - 200).abs() <= 4, "20 frames at 10 fps ≈ 2 s, got {total_delay} cs");
}
