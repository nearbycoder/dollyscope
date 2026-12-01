//! Transcribes an audio file on this computer with the model picked for its RAM (downloading and
//! verifying it first if needed), and prints the caption segments.
//!
//!   cargo run --release -p dollyscope-captions --example transcribe -- <audio file> [model dir] [model id]

use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let audio = PathBuf::from(args.next().expect("usage: transcribe <audio> [model dir] [model id]"));
    let dir = args.next().map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("dollyscope-models"));
    let info = match args.next() {
        Some(id) => captions::MODELS.iter().find(|m| m.id == id).expect("unknown model id"),
        None => captions::pick_model(captions::system_ram()),
    };
    println!("model {} ({} MB) in {}", info.id, info.size_mb, dir.display());
    let t = std::time::Instant::now();
    let model = captions::ensure_model(&dir, info, |p| eprint!("\rdownload {:>3.0}%", p * 100.0)).expect("model");
    eprintln!();
    println!("model ready in {:.1}s (SHA-256 verified)", t.elapsed().as_secs_f64());
    let t = std::time::Instant::now();
    let segments = captions::transcribe(&model, &audio, 0.0, "en", |_| {}).expect("transcribe");
    println!("transcribed in {:.1}s:", t.elapsed().as_secs_f64());
    for s in segments {
        println!("  [{:>6.2} – {:>6.2}] {}", s.start, s.end, s.text);
    }
}
