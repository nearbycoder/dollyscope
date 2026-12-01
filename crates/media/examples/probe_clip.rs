use media::encode::{AudioConfig, Codec, Frame, Mp4Writer, VideoConfig, WriterOptions};
fn main() {
    let out = std::env::args().nth(1).unwrap();
    let frag = std::env::args().any(|a| a == "frag");
    let audio = std::env::args().any(|a| a == "audio");
    let (w, h) = (640u32, 360u32);
    let cfg = VideoConfig { width: w, height: h, fps: 30.0, codec: Codec::H264, bitrate: 4_000_000, keyint_secs: 0.5, realtime: false };
    let mut wr = Mp4Writer::create(std::path::Path::new(&out), &cfg, audio.then(AudioConfig::default), WriterOptions { fragmented: frag }).unwrap();
    let y = vec![100u8; (w * h) as usize];
    let uv = vec![128u8; (w * h / 2) as usize];
    for i in 0..60 {
        wr.write_video(i as f64 / 30.0, Frame::Nv12 { y: &y, y_stride: w as usize, uv: &uv, uv_stride: w as usize }).unwrap();
        if audio {
            wr.write_audio(&vec![0.1f32; 1600 * 2]).unwrap();
        }
    }
    wr.finish().unwrap();
}
