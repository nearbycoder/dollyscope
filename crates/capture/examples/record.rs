//! Records the primary display for a few seconds into a project folder and prints what came out.
//! `cargo run -p dollyscope-capture --example record -- <out dir> [seconds] [--mic]`
use capture::{Recorder, RecordingRequest, Target};
use media::encode::Codec;
use model::{KeyDetail, ProjectDir};

fn main() {
    let out = std::env::args().nth(1).expect("out dir");
    let secs: f64 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(4.0);
    let mic = std::env::args().any(|a| a == "--mic");
    println!("permissions: {:?}", capture::permissions());
    let displays = capture::displays().expect("displays");
    for d in &displays {
        println!("display {} {:?} {}x{} @{} primary={}", d.id, d.name, d.width, d.height, d.scale, d.primary);
    }
    let windows = capture::windows().unwrap_or_default();
    println!("{} windows, e.g. {:?}", windows.len(), windows.iter().take(3).map(|w| format!("{} — {}", w.app, w.title)).collect::<Vec<_>>());
    let dir = ProjectDir(std::path::PathBuf::from(&out));
    let req = RecordingRequest {
        target: Target::Display(displays[0].id.clone()),
        fps: 60,
        max_long_side: 3840,
        mic: mic.then(String::new),
        system_audio: true,
        camera: None,
        key_detail: KeyDetail::Shortcuts,
        codec: Codec::H264,
        dir: dir.clone(),
        title: "Capture test".into(),
    };
    let t = std::time::Instant::now();
    let rec = Recorder::start(req).expect("start");
    println!("started in {:?}, size {:?}", t.elapsed(), rec.size());
    let steps = (secs * 2.0) as usize;
    for _ in 0..steps {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let s = rec.status();
        println!("  {:.1}s frames={} dropped={} encoder={} mic={:.2} errors={:?}", s.elapsed, s.frames, s.dropped, s.encoder, s.mic_level, s.errors);
    }
    let t = std::time::Instant::now();
    let meta = rec.stop().expect("stop");
    println!("stopped in {:?}", t.elapsed());
    println!("{}", serde_json::to_string_pretty(&meta).unwrap());
    let input = dir.load_input(&meta).unwrap();
    println!(
        "input: {} cursor samples, {} clicks, {} keys, {} shapes {:?}, {} activity regions",
        input.cursor.len(),
        input.clicks.len(),
        input.keys.len(),
        input.shapes.len(),
        input.shapes.iter().map(|s| s.kind).collect::<Vec<_>>(),
        input.activity.len()
    );
    for e in std::fs::read_dir(dir.path()).unwrap().flatten() {
        println!("  {} {} bytes", e.file_name().to_string_lossy(), e.metadata().map(|m| m.len()).unwrap_or(0));
    }
}
