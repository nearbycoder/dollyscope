//! Motion JPEG, the recording fallback on computers without an H.264 encoder: recorded as the
//! recorder does (fragmented MP4, variable frame rate, then remuxed), decoded back, and checked
//! for timing, seeking and colour: JPEG is full-range BT.601, and decoding must hand the
//! compositor the same BT.709 limited-range NV12 a hardware H.264 recording would.

use media::decode::{DecodedFrame, VideoDecoder};
use media::encode::{Codec, Frame, Mp4Writer, VideoConfig, WriterOptions, hardware_encoders, recording_codec, remux_to_mp4, working_encoders};

/// Not a multiple of 16 high, so JPEG's partial bottom row of blocks is exercised.
const W: u32 = 352;
const H: u32 = 200;
const FPS: f64 = 30.0;
const BAR: usize = 44;
const BAR_TOP: usize = 48;

/// Eight colour bars as sRGB and as the BT.709 limited-range YCbCr the hardware path carries:
/// the ends of the luma range (where a range mix-up shows), grey, primaries and two brand colours.
const BARS: [([u8; 3], [u8; 3]); 8] = [
    ([0, 0, 0], [16, 128, 128]),
    ([255, 255, 255], [235, 128, 128]),
    ([128, 128, 128], [126, 128, 128]),
    ([255, 0, 0], [63, 102, 240]),
    ([0, 255, 0], [173, 42, 26]),
    ([0, 0, 255], [32, 240, 118]),
    ([255, 177, 59], [175, 68, 167]),
    ([30, 90, 200], [89, 182, 97]),
];

/// Variable frame rate, as screen capture delivers: bursts, pauses, one long hold.
const TIMES: [f64; 12] = [0.0, 1.0 / 30.0, 2.0 / 30.0, 0.25, 0.27, 0.5, 0.52, 1.0, 1.0 + 1.0 / 30.0, 1.4, 1.45, 2.2];

fn marker(i: usize) -> u8 {
    (40 + i * 14) as u8
}

/// NV12 colour bars, with the frame index in the top-left block's luma.
fn bars_nv12(i: usize) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (W as usize, H as usize);
    let mut y = vec![126u8; w * h];
    let mut uv = vec![128u8; w * h / 2];
    for row in 0..h {
        for col in 0..w {
            if row >= BAR_TOP {
                let [ly, cb, cr] = BARS[col / BAR].1;
                y[row * w + col] = ly;
                if row % 2 == 0 && col % 2 == 0 {
                    uv[(row / 2) * w + col] = cb;
                    uv[(row / 2) * w + col + 1] = cr;
                }
            } else if row < 32 && col < 32 {
                y[row * w + col] = marker(i);
            }
        }
    }
    (y, uv)
}

/// The same bars as BGRA.
fn bars_bgra() -> Vec<u8> {
    let (w, h) = (W as usize, H as usize);
    let mut px = vec![0u8; w * h * 4];
    for row in 0..h {
        for col in 0..w {
            let [r, g, b] = if row >= BAR_TOP { BARS[col / BAR].0 } else { [128, 128, 128] };
            px[(row * w + col) * 4..(row * w + col) * 4 + 4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    px
}

/// Mean (Y, Cb, Cr) inside bar `n`, away from its edges.
fn bar_mean(f: &DecodedFrame, n: usize) -> [f64; 3] {
    let w = f.width as usize;
    let (mut s, mut c) = ([0u64; 3], [0u64; 2]);
    for row in (BAR_TOP + 8)..(H as usize - 8) {
        for col in (n * BAR + 8)..((n + 1) * BAR - 8) {
            s[0] += f.y[row * w + col] as u64;
            c[0] += 1;
            if row % 2 == 0 && col % 2 == 0 {
                s[1] += f.uv[(row / 2) * w + col] as u64;
                s[2] += f.uv[(row / 2) * w + col + 1] as u64;
                c[1] += 1;
            }
        }
    }
    [s[0] as f64 / c[0] as f64, s[1] as f64 / c[1] as f64, s[2] as f64 / c[1] as f64]
}

fn marker_of(f: &DecodedFrame) -> usize {
    let w = f.width as usize;
    let mut sum = 0u64;
    for row in 8..24 {
        for col in 8..24 {
            sum += f.y[row * w + col] as u64;
        }
    }
    ((sum as f64 / 256.0 - 40.0) / 14.0).round() as usize
}

fn assert_bars(f: &DecodedFrame, what: &str) {
    for (n, (_, want)) in BARS.iter().enumerate() {
        let got = bar_mean(f, n);
        for (k, tol) in [(0usize, 3.0), (1, 4.0), (2, 4.0)] {
            assert!((got[k] - want[k] as f64).abs() <= tol, "{what}: bar {n} component {k}: got {got:?}, want {want:?}");
        }
    }
}

fn config(codec: Codec) -> VideoConfig {
    VideoConfig { width: W, height: H, fps: FPS, codec, bitrate: 4_000_000, keyint_secs: 1.0, realtime: true }
}

#[test]
fn motion_jpeg_records_remuxes_and_decodes() {
    assert_eq!(working_encoders(Codec::Mjpeg), vec!["mjpeg"], "this FFmpeg build has no MJPEG encoder (rebuild it with scripts/ffmpeg/build-ffmpeg.sh)");
    assert_eq!(recording_codec(Codec::Mjpeg, W, H, FPS), Codec::Mjpeg);
    let dir = tempfile::tempdir().unwrap();
    let (rec, out) = (dir.path().join("screen.rec.mp4"), dir.path().join("screen.mp4"));
    let mut w = Mp4Writer::create(&rec, &config(Codec::Mjpeg), None, WriterOptions { fragmented: true }).unwrap();
    assert_eq!((w.encoder_name(), w.codec()), ("mjpeg", Codec::Mjpeg));
    for (i, &t) in TIMES.iter().enumerate() {
        let (y, uv) = bars_nv12(i);
        w.write_video(t, Frame::Nv12 { y: &y, y_stride: W as usize, uv: &uv, uv_stride: W as usize }).unwrap();
    }
    assert_eq!(w.frames_written(), TIMES.len() as u64);
    w.finish().unwrap();
    remux_to_mp4(&rec, &out).unwrap();

    // The container says Motion JPEG, full range, BT.601 (standard JFIF).
    let ictx = media::ff::format::input(&out).unwrap();
    let st = ictx.streams().best(media::ff::media::Type::Video).unwrap();
    assert_eq!(st.parameters().id(), media::ff::codec::Id::MJPEG);
    let par = unsafe { &*st.parameters().as_ptr() };
    assert_eq!(par.color_range, media::ff::ffi::AVColorRange::AVCOL_RANGE_JPEG);
    drop(ictx);

    let mut dec = VideoDecoder::open(&out).unwrap();
    let info = dec.info();
    assert_eq!((info.width, info.height), (W, H));
    // Variable frame rate kept, and the last frame lasts one nominal frame (as with H.264).
    let last = TIMES[TIMES.len() - 1];
    assert!((info.duration - (last + 1.0 / FPS)).abs() < 0.002, "duration {} (want {})", info.duration, last + 1.0 / FPS);
    let mut n = 0;
    while let Some(f) = dec.next_frame().unwrap() {
        assert!((f.pts - TIMES[n]).abs() < 1e-4, "frame {n} at {} (want {})", f.pts, TIMES[n]);
        assert_eq!(marker_of(&f), n, "frame {n} is the {n}th picture");
        assert_bars(&f, &format!("frame {n}"));
        n += 1;
    }
    assert_eq!(n, TIMES.len());
    // Every frame is a keyframe: seeking lands exactly, backwards and forwards.
    for (t, want) in [(1.2, 8), (0.4, 4), (2.0, 10), (0.6, 6), (0.1, 2), (2.3, 11)] {
        let f = dec.frame_at(t).unwrap().unwrap();
        assert_eq!(marker_of(&f), want, "frame at {t}");
    }
    // Thumbnails go through the same conversion.
    let (tw, th, rgba) = media::decode::thumbnail_rgba(&out, 1.0, 176, 100).unwrap();
    assert_eq!((tw, th), (176, 100));
    let px = |x: usize, y: usize| &rgba[(y * tw as usize + x) * 4..(y * tw as usize + x) * 4 + 3];
    assert!(px(11, 80).iter().all(|&c| c < 12), "black bar stays black: {:?}", px(11, 80));
    assert!(px(33, 80).iter().all(|&c| c > 243), "white bar stays white: {:?}", px(33, 80));
}

#[test]
fn motion_jpeg_from_bgra_matches_the_video_colour_space() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bgra.mp4");
    let mut w = Mp4Writer::create(&path, &config(Codec::Mjpeg), None, WriterOptions::default()).unwrap();
    let px = bars_bgra();
    for i in 0..3 {
        w.write_video(i as f64 / FPS, Frame::Bgra { data: &px, stride: W as usize * 4 }).unwrap();
    }
    w.finish().unwrap();
    let mut dec = VideoDecoder::open(&path).unwrap();
    let f = dec.next_frame().unwrap().unwrap();
    assert_bars(&f, "BGRA input");
}

#[test]
fn motion_jpeg_colours_match_a_hardware_h264_recording() {
    let Some(&hw) = hardware_encoders(Codec::H264).first() else {
        eprintln!("no hardware H.264 encoder here; skipping the comparison");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let decode_first = |encoder: &'static str| {
        let path = dir.path().join(format!("{encoder}.mp4"));
        let mut w = Mp4Writer::create_with_encoder(&path, &config(Codec::H264), None, WriterOptions::default(), encoder).unwrap();
        let (y, uv) = bars_nv12(0);
        for i in 0..10 {
            w.write_video(i as f64 / FPS, Frame::Nv12 { y: &y, y_stride: W as usize, uv: &uv, uv_stride: W as usize }).unwrap();
        }
        w.finish().unwrap();
        let mut dec = VideoDecoder::open(&path).unwrap();
        dec.frame_at(0.2).unwrap().unwrap()
    };
    let (jpeg, h264) = (decode_first("mjpeg"), decode_first(hw));
    for n in 0..BARS.len() {
        let (a, b) = (bar_mean(&jpeg, n), bar_mean(&h264, n));
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() <= 4.0, "bar {n}: Motion JPEG {a:?} vs {hw} {b:?}");
        }
    }
}
