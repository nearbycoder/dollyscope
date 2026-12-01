//! Cisco's OpenH264 through the MP4 writer: encode, mux (the first picture's SPS/PPS become the
//! `avcC`, Annex B packets become length-prefixed, the last frame keeps its nominal duration) and
//! decode with FFmpeg. Needs Cisco's library for this platform, which the app only ever downloads
//! when the person asks: `DOLLYSCOPE_OPENH264=/path/to/libopenh264-2.7.0-….(so|dll|dylib)`.
//! Without it these tests skip.

use std::path::PathBuf;

use media::audio::AudioReader;
use media::decode::{DecodedFrame, VideoDecoder};
use media::encode::{AudioConfig, Codec, Frame, Mp4Writer, VideoConfig, WriterOptions, remux_to_mp4, working_encoders};
use media::ff;
use media::openh264;

const W: u32 = 640;
const H: u32 = 360;
const FPS: f64 = 30.0;

fn library() -> Option<PathBuf> {
    let Some(path) = std::env::var_os("DOLLYSCOPE_OPENH264") else {
        eprintln!("DOLLYSCOPE_OPENH264 isn't set; skipping (point it at Cisco's OpenH264 {} library for this platform)", openh264::VERSION);
        return None;
    };
    let path = PathBuf::from(path);
    let bin = openh264::binary_for_this_platform().expect("Cisco publishes no library for this platform");
    openh264::activate(&path, bin).expect("activate OpenH264");
    Some(path)
}

/// Grey ramp with the frame index in the top-left block's luma and three colour patches.
fn picture(i: usize) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (W as usize, H as usize);
    let mut y = vec![0u8; w * h];
    let mut uv = vec![128u8; w * h / 2];
    for row in 0..h {
        for col in 0..w {
            y[row * w + col] = if row < 64 && col < 64 { (40 + i * 3) as u8 } else { (16 + (col / 4 + row / 8) % 200) as u8 };
        }
    }
    // Patches (BT.709 limited): white, red, amber.
    for (n, [ly, cb, cr]) in [[235u8, 128, 128], [63, 102, 240], [175, 68, 167]].into_iter().enumerate() {
        for row in 200..300 {
            for col in (100 + n * 160)..(200 + n * 160) {
                y[row * w + col] = ly;
                if row % 2 == 0 && col % 2 == 0 {
                    uv[(row / 2) * w + col] = cb;
                    uv[(row / 2) * w + col + 1] = cr;
                }
            }
        }
    }
    (y, uv)
}

fn index_of(f: &DecodedFrame) -> usize {
    let w = f.width as usize;
    let sum: u64 = (16..48).flat_map(|r| (16..48).map(move |c| (r, c))).map(|(r, c)| f.y[r * w + c] as u64).sum();
    ((sum as f64 / 1024.0 - 40.0) / 3.0).round() as usize
}

fn patch(f: &DecodedFrame, n: usize) -> [f64; 3] {
    let w = f.width as usize;
    let (mut s, mut c) = ([0u64; 3], [0u64; 2]);
    for row in (216..284).step_by(2) {
        for col in ((116 + n * 160)..(184 + n * 160)).step_by(2) {
            s[0] += f.y[row * w + col] as u64;
            s[1] += f.uv[(row / 2) * w + col] as u64;
            s[2] += f.uv[(row / 2) * w + col + 1] as u64;
            c[0] += 1;
            c[1] += 1;
        }
    }
    [s[0] as f64 / c[0] as f64, s[1] as f64 / c[1] as f64, s[2] as f64 / c[1] as f64]
}

#[test]
fn openh264_export_is_a_standard_mp4() {
    let Some(_) = library() else { return };
    assert_eq!(working_encoders(Codec::H264).last(), Some(&openh264::ENCODER), "OpenH264 is the last H.264 candidate");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("export.mp4");
    let cfg = VideoConfig { width: W, height: H, fps: FPS, codec: Codec::H264, bitrate: 3_000_000, keyint_secs: 1.0, realtime: false };
    let mut w = Mp4Writer::create_with_encoder(&path, &cfg, Some(AudioConfig::default()), WriterOptions::default(), openh264::ENCODER).unwrap();
    assert_eq!((w.encoder_name(), w.codec()), ("openh264", Codec::H264));
    // Like the exporter: one frame, then the audio up to its end.
    let tone: Vec<f32> = (0..1600 * 2).map(|i| ((i / 2) as f32 * 2.0 * std::f32::consts::PI * 440.0 / 48_000.0).sin() * 0.4).collect();
    for i in 0..60 {
        let (y, uv) = picture(i);
        w.write_video(i as f64 / FPS, Frame::Nv12 { y: &y, y_stride: W as usize, uv: &uv, uv_stride: W as usize }).unwrap();
        w.write_audio(&tone).unwrap();
    }
    w.finish().unwrap();

    // avcC in the sample entry; every packet length-prefixed with no parameter sets repeated;
    // keyframes where the encoder put IDRs (1 s apart).
    let mut ictx = ff::format::input(&path).unwrap();
    let st = ictx.streams().best(ff::media::Type::Video).unwrap();
    let vi = st.index();
    assert_eq!(st.parameters().id(), ff::codec::Id::H264);
    let par = unsafe { &*st.parameters().as_ptr() };
    let avcc = unsafe { std::slice::from_raw_parts(par.extradata, par.extradata_size as usize) };
    assert_eq!(avcc[0], 1, "avcC, not Annex B");
    assert!(matches!(avcc[1], 66 | 77 | 100), "profile {}", avcc[1]);
    assert_eq!(avcc[4] & 3, 3, "4-byte NAL lengths");
    let mut keys = Vec::new();
    let mut n = 0;
    for (s, pkt) in ictx.packets() {
        if s.index() != vi {
            continue;
        }
        let data = pkt.data().unwrap();
        let mut at = 0;
        while at < data.len() {
            let len = u32::from_be_bytes(data[at..at + 4].try_into().unwrap()) as usize;
            let kind = data[at + 4] & 0x1f;
            assert!(!matches!(kind, 7 | 8), "packet {n}: SPS/PPS are in the avcC only");
            at += 4 + len;
        }
        assert_eq!(at, data.len(), "packet {n} is a whole number of length-prefixed NAL units");
        if pkt.is_key() {
            keys.push(n);
        }
        n += 1;
    }
    assert_eq!(n, 60);
    assert_eq!(keys, vec![0, 30]);
    drop(ictx);

    let mut dec = VideoDecoder::open(&path).unwrap();
    let info = dec.info();
    assert_eq!((info.width, info.height), (W, H));
    assert!((info.duration - 2.0).abs() < 0.01, "60 frames at 30 fps last 2 s, the last one included: {}", info.duration);
    let mut i = 0;
    while let Some(f) = dec.next_frame().unwrap() {
        assert!((f.pts - i as f64 / FPS).abs() < 1e-4, "frame {i} at {}", f.pts);
        assert_eq!(index_of(&f), i);
        for (k, want) in [[235.0, 128.0, 128.0], [63.0, 102.0, 240.0], [175.0, 68.0, 167.0]].into_iter().enumerate() {
            let got = patch(&f, k);
            assert!(got.iter().zip(want).all(|(g, w)| (g - w).abs() < 5.0), "frame {i} patch {k}: {got:?} vs {want:?}");
        }
        i += 1;
    }
    assert_eq!(i, 60);
    let mut audio = AudioReader::open(&path).unwrap();
    let mut buf = vec![0f32; 9600];
    audio.seek(0.5).unwrap();
    audio.read(&mut buf).unwrap();
    let rms = (buf.iter().map(|s| s * s).sum::<f32>() / buf.len() as f32).sqrt();
    assert!(rms > 0.2, "the audio written before the header was muxed (rms {rms})");
}

#[test]
fn openh264_records_fragmented_with_variable_frame_rate() {
    let Some(_) = library() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (rec, out) = (dir.path().join("screen.rec.mp4"), dir.path().join("screen.mp4"));
    let cfg = VideoConfig {
        width: W,
        height: H,
        fps: FPS,
        codec: Codec::H264,
        bitrate: VideoConfig::bitrate_for(W, H, FPS, 1.0, true),
        keyint_secs: 1.0,
        realtime: true,
    };
    let times = [0.0, 0.033, 0.067, 0.4, 0.45, 1.2, 1.25, 2.6];
    let mut w = Mp4Writer::create_with_encoder(&rec, &cfg, None, WriterOptions { fragmented: true }, openh264::ENCODER).unwrap();
    for (i, &t) in times.iter().enumerate() {
        let (y, uv) = picture(i);
        w.write_video(t, Frame::Nv12 { y: &y, y_stride: W as usize, uv: &uv, uv_stride: W as usize }).unwrap();
    }
    w.finish().unwrap();
    remux_to_mp4(&rec, &out).unwrap();
    let mut dec = VideoDecoder::open(&out).unwrap();
    assert!((dec.info().duration - (2.6 + 1.0 / FPS)).abs() < 0.002, "duration {}", dec.info().duration);
    let mut n = 0;
    while let Some(f) = dec.next_frame().unwrap() {
        assert!((f.pts - times[n]).abs() < 1e-4, "frame {n} at {} (want {})", f.pts, times[n]);
        assert_eq!(index_of(&f), n);
        n += 1;
    }
    assert_eq!(n, times.len());
}
