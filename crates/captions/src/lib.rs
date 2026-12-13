//! On-device captions. Speech is transcribed by Whisper (whisper.cpp, MIT; OpenAI's MIT-licensed
//! weights in ggml form) on this computer — on the GPU through Metal on macOS (Vulkan where built
//! in) and on the CPU otherwise. The model is chosen by the machine's memory and downloaded once
//! from Hugging Face, verified against a SHA-256 compiled into the app.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use model::CaptionSegment;
use sha2::{Digest, Sha256};

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[derive(Debug, thiserror::Error)]
pub enum CaptionError {
    #[error("download failed: {0}")]
    Download(String),
    #[error("the downloaded model is corrupt (checksum mismatch)")]
    Checksum,
    #[error("couldn't read the audio: {0}")]
    Audio(String),
    #[error("transcription failed: {0}")]
    Model(String),
    #[error("speech-to-text isn't included in this build")]
    Unavailable,
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, CaptionError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub size_mb: u64,
    /// Smallest system memory (GB) we pick this model for.
    pub min_ram_gb: u64,
}

/// Multilingual models, smallest first. Checksums are from the Hugging Face repository's LFS
/// metadata (checked 2026-11-30).
pub const MODELS: &[ModelInfo] = &[
    ModelInfo {
        id: "base-q5_1",
        label: "Base",
        file: "ggml-base-q5_1.bin",
        sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        size: 59_707_625,
        size_mb: 57,
        min_ram_gb: 0,
    },
    ModelInfo {
        id: "small-q5_1",
        label: "Small",
        file: "ggml-small-q5_1.bin",
        sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        size: 190_085_487,
        size_mb: 181,
        min_ram_gb: 8,
    },
    ModelInfo {
        id: "large-v3-turbo-q5_0",
        label: "Large v3 Turbo",
        file: "ggml-large-v3-turbo-q5_0.bin",
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        size: 574_041_195,
        size_mb: 547,
        min_ram_gb: 16,
    },
];

const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/";

/// Installed memory in bytes (0 when unknown), cached for the process lifetime.
pub fn system_ram() -> u64 {
    static RAM: OnceLock<u64> = OnceLock::new();
    *RAM.get_or_init(|| {
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn sysctlbyname(
                    name: *const std::ffi::c_char,
                    oldp: *mut std::ffi::c_void,
                    oldlenp: *mut usize,
                    newp: *const std::ffi::c_void,
                    newlen: usize,
                ) -> std::ffi::c_int;
            }
            let mut mem: u64 = 0;
            let mut len = std::mem::size_of::<u64>();
            let rc = unsafe { sysctlbyname(c"hw.memsize".as_ptr(), (&mut mem as *mut u64).cast(), &mut len, std::ptr::null(), 0) };
            if rc == 0 { mem } else { 0 }
        }
        #[cfg(target_os = "linux")]
        {
            std::fs::read_to_string("/proc/meminfo")
                .ok()
                .and_then(|s| s.lines().find(|l| l.starts_with("MemTotal:")).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()))
                .map(|kb| kb * 1024)
                .unwrap_or(0)
        }
        #[cfg(target_os = "windows")]
        {
            #[repr(C)]
            struct MemoryStatusEx {
                len: u32,
                load: u32,
                total_phys: u64,
                avail_phys: u64,
                total_page: u64,
                avail_page: u64,
                total_virt: u64,
                avail_virt: u64,
                avail_ext: u64,
            }
            unsafe extern "system" {
                fn GlobalMemoryStatusEx(s: *mut MemoryStatusEx) -> i32;
            }
            let mut s = MemoryStatusEx {
                len: std::mem::size_of::<MemoryStatusEx>() as u32,
                load: 0,
                total_phys: 0,
                avail_phys: 0,
                total_page: 0,
                avail_page: 0,
                total_virt: 0,
                avail_virt: 0,
                avail_ext: 0,
            };
            if unsafe { GlobalMemoryStatusEx(&mut s) } != 0 { s.total_phys } else { 0 }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            0
        }
    })
}

/// The largest model this machine's memory comfortably runs.
pub fn pick_model(ram_bytes: u64) -> &'static ModelInfo {
    let gb = ram_bytes / (1024 * 1024 * 1024);
    MODELS.iter().rev().find(|m| gb >= m.min_ram_gb).unwrap_or(&MODELS[0])
}

pub fn model_path(dir: &Path, info: &ModelInfo) -> PathBuf {
    dir.join(info.file)
}

fn verified_marker(dir: &Path, info: &ModelInfo) -> PathBuf {
    dir.join(format!("{}.sha256", info.file))
}

/// Whether the model is downloaded and was verified.
pub fn is_downloaded(dir: &Path, info: &ModelInfo) -> bool {
    let p = model_path(dir, info);
    std::fs::metadata(&p).is_ok_and(|m| m.len() == info.size) && std::fs::read_to_string(verified_marker(dir, info)).is_ok_and(|s| s.trim() == info.sha256)
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex_digest(&h.finalize()))
}

/// Downloads (if needed) and verifies the model; `progress` gets 0–1.
pub fn ensure_model(dir: &Path, info: &ModelInfo, progress: impl Fn(f32)) -> Result<PathBuf> {
    let path = model_path(dir, info);
    if is_downloaded(dir, info) {
        progress(1.0);
        return Ok(path);
    }
    std::fs::create_dir_all(dir)?;
    // A complete file from an earlier run that lost its marker: verify instead of downloading.
    if std::fs::metadata(&path).is_ok_and(|m| m.len() == info.size) {
        if sha256_file(&path)? == info.sha256 {
            std::fs::write(verified_marker(dir, info), info.sha256)?;
            progress(1.0);
            return Ok(path);
        }
        std::fs::remove_file(&path)?;
    }
    download(&format!("{BASE_URL}{}", info.file), &path, info.sha256, info.size, progress)?;
    std::fs::write(verified_marker(dir, info), info.sha256)?;
    Ok(path)
}

/// Streams `url` to `dest` through a `.part` file, hashing as it goes; the file only takes its
/// final name once the SHA-256 matches.
pub fn download(url: &str, dest: &Path, sha256: &str, expected: u64, progress: impl Fn(f32)) -> Result<()> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(std::time::Duration::from_secs(20)))
        .timeout_recv_response(Some(std::time::Duration::from_secs(30)))
        .timeout_per_read(Some(std::time::Duration::from_secs(30)))
        .build()
        .into();
    let res = agent.get(url).header("User-Agent", "Dollyscope").call().map_err(|e| CaptionError::Download(e.to_string()))?;
    let content_len = res.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if expected > 0
        && let Some(cl) = content_len
        && cl != expected
    {
        return Err(CaptionError::Download(format!("unexpected file size: {cl} bytes (expected {expected})")));
    }
    let total = content_len.unwrap_or(expected).max(1);
    let max_bytes = if expected > 0 { expected.saturating_add(1) } else { total.saturating_add(1) };
    let mut reader = res.into_body().into_reader().take(max_bytes);
    let part = {
        let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("download");
        dest.with_file_name(format!("{name}.{}.part", std::process::id()))
    };
    let run = (|| -> Result<()> {
        let mut out = std::io::BufWriter::with_capacity(64 * 1024, std::fs::File::create(&part)?);
        let mut h = Sha256::new();
        let mut buf = vec![0u8; 1 << 18];
        let mut got: u64 = 0;
        let mut last = 0.0f32;
        loop {
            let n = reader.read(&mut buf).map_err(|e| CaptionError::Download(e.to_string()))?;
            if n == 0 {
                break;
            }
            h.update(&buf[..n]);
            out.write_all(&buf[..n])?;
            got += n as u64;
            let p = got as f32 / total as f32;
            if p - last > 0.01 {
                last = p;
                progress(p.min(1.0));
            }
        }
        out.flush()?;
        drop(out);
        if expected > 0 && got != expected {
            return Err(CaptionError::Download(format!("incomplete download: got {got} of {expected} bytes")));
        }
        let digest = hex_digest(&h.finalize());
        if digest != sha256 {
            return Err(CaptionError::Checksum);
        }
        std::fs::rename(&part, dest)?;
        Ok(())
    })();
    if let Err(e) = run {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    progress(1.0);
    Ok(())
}

/// Reads any audio file directly as 16 kHz mono floats via FFmpeg's libswresample (what Whisper
/// expects), streaming chunk-by-chunk with proper anti-aliased resampling.
pub fn read_mono_16k(path: &Path) -> Result<Vec<f32>> {
    let mut r = media::audio::AudioReader::open_with_format(path, 16_000, 1).map_err(|e| CaptionError::Audio(e.to_string()))?;
    const CHUNK_FRAMES: usize = 16_000;
    let est_samples = if r.duration().is_finite() && r.duration() > 0.0 { (r.duration() * 16_000.0).ceil() as usize } else { 0 };
    let mut mono = Vec::with_capacity(est_samples);
    let mut chunk = vec![0f32; CHUNK_FRAMES];
    loop {
        let n = r.read(&mut chunk).map_err(|e| CaptionError::Audio(e.to_string()))?;
        if n == 0 {
            break;
        }
        mono.extend_from_slice(&chunk[..n]);
        if n < CHUNK_FRAMES {
            break;
        }
    }
    Ok(mono)
}

/// Splits long Whisper segments into caption-sized lines (≤ `max_chars` Unicode scalar values),
/// sharing the time span in proportion to text length.
pub fn split_segment(start: f64, end: f64, text: &str, max_chars: usize) -> Vec<CaptionSegment> {
    let text = text.trim();
    if text.is_empty() || !start.is_finite() || !end.is_finite() {
        return Vec::new();
    }
    let max_chars = max_chars.max(1);
    let (start, end) = if end >= start { (start, end) } else { (end, start) };
    let mut lines: Vec<(String, usize)> = Vec::new();
    let mut cur = String::new();
    let mut cur_chars = 0usize;
    for w in text.split_whitespace() {
        let w_chars = w.chars().count();
        if w_chars > max_chars {
            // Break long spaceless tokens (CJK sentences, URLs) on scalar boundaries.
            if !cur.is_empty() {
                lines.push((std::mem::take(&mut cur), cur_chars));
                cur_chars = 0;
            }
            let mut chunk = String::new();
            let mut chunk_chars = 0usize;
            for ch in w.chars() {
                chunk.push(ch);
                chunk_chars += 1;
                if chunk_chars == max_chars {
                    lines.push((std::mem::take(&mut chunk), chunk_chars));
                    chunk_chars = 0;
                }
            }
            if !chunk.is_empty() {
                cur = chunk;
                cur_chars = chunk_chars;
            }
            continue;
        }
        if !cur.is_empty() && cur_chars + 1 + w_chars > max_chars {
            lines.push((std::mem::take(&mut cur), cur_chars));
            cur_chars = 0;
        }
        if !cur.is_empty() {
            cur.push(' ');
            cur_chars += 1;
        }
        cur.push_str(w);
        cur_chars += w_chars;
    }
    if !cur.is_empty() {
        lines.push((cur, cur_chars));
    }
    let total: usize = lines.iter().map(|(_, n)| *n).sum::<usize>().max(1);
    let span = end - start;
    let mut t = start;
    lines
        .into_iter()
        .map(|(l, n)| {
            let d = span * n as f64 / total as f64;
            let seg = CaptionSegment { start: t, end: t + d, text: l };
            t += d;
            seg
        })
        .collect()
}

/// Transcribes the audio file; segment times are shifted by `offset` (the track's start in the
/// recording) so they're in recording time.
#[cfg(feature = "whisper")]
pub fn transcribe(model: &Path, audio: &Path, offset: f64, language: &str, progress: impl Fn(f32) + Send + Sync + 'static) -> Result<Vec<CaptionSegment>> {
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};
    let samples = read_mono_16k(audio)?;
    if samples.len() < 16_000 / 2 {
        return Ok(Vec::new());
    }
    let mut cparams = WhisperContextParameters::default();
    cparams.use_gpu(true).flash_attn(true);
    let ctx = match WhisperContext::new_with_params(model, cparams) {
        Ok(ctx) => ctx,
        Err(gpu_err) => {
            log::warn!("whisper GPU init failed ({gpu_err}); falling back to CPU");
            let mut cpu_params = WhisperContextParameters::default();
            cpu_params.use_gpu(false).flash_attn(true);
            WhisperContext::new_with_params(model, cpu_params).map_err(|e| CaptionError::Model(e.to_string()))?
        }
    };
    let mut state = ctx.create_state().map_err(|e| CaptionError::Model(e.to_string()))?;
    let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
    let lang = if language.is_empty() || language == "auto" { None } else { Some(language) };
    params.set_language(lang);
    params.set_translate(false);
    params.set_print_progress(false);
    params.set_print_realtime(false);
    params.set_print_special(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    params.set_suppress_nst(true);
    params.set_token_timestamps(true);
    params.set_max_len(64);
    params.set_split_on_word(true);
    params.set_n_threads(std::thread::available_parallelism().map(|n| n.get().min(8) as i32).unwrap_or(4));
    params.set_progress_callback_safe(move |p: i32| progress(p as f32 / 100.0));
    state.full(params, &samples).map_err(|e| CaptionError::Model(e.to_string()))?;
    let mut out = Vec::new();
    for seg in state.as_iter() {
        let text = seg.to_str_lossy().map(|s| s.to_string()).unwrap_or_default();
        let (t0, t1) = (seg.start_timestamp() as f64 / 100.0, seg.end_timestamp() as f64 / 100.0);
        out.extend(split_segment(t0 + offset, t1 + offset, &text, 64));
    }
    Ok(out)
}

#[cfg(not(feature = "whisper"))]
pub fn transcribe(_model: &Path, _audio: &Path, _offset: f64, _language: &str, _progress: impl Fn(f32) + Send + Sync + 'static) -> Result<Vec<CaptionSegment>> {
    Err(CaptionError::Unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_models_by_memory() {
        let gb = 1024 * 1024 * 1024u64;
        assert_eq!(pick_model(4 * gb).id, "base-q5_1");
        assert_eq!(pick_model(8 * gb).id, "small-q5_1");
        assert_eq!(pick_model(64 * gb).id, "large-v3-turbo-q5_0");
        assert_eq!(pick_model(0).id, "base-q5_1");
    }

    #[test]
    fn splits_long_segments_evenly() {
        let segs = split_segment(10.0, 20.0, "one two three four five six seven eight nine ten eleven twelve", 20);
        assert!(segs.len() >= 3);
        assert!(segs.iter().all(|s| s.text.len() <= 20));
        assert!((segs[0].start - 10.0).abs() < 1e-9 && (segs.last().unwrap().end - 20.0).abs() < 1e-9);
        assert!(split_segment(0.0, 1.0, "   ", 20).is_empty());
        // Multi-byte Unicode text wraps by character count, not UTF-8 byte length.
        let jp = split_segment(0.0, 4.0, "こんにちは 世界 テスト", 12);
        assert_eq!(jp.len(), 1);
        // Spaceless CJK sentences exceeding max_chars still wrap cleanly on scalar boundaries.
        let cjk = split_segment(0.0, 6.0, "あいうえおかきくけこさしすせそ", 6);
        assert_eq!(cjk.len(), 3);
        assert!(cjk.iter().all(|s| s.text.chars().count() <= 6));
        assert!((cjk[0].start - 0.0).abs() < 1e-9 && (cjk[2].end - 6.0).abs() < 1e-9);
        assert!(split_segment(f64::NAN, 1.0, "hi", 10).is_empty());
    }

    #[test]
    fn checksum_mismatch_never_leaves_a_model_behind() {
        let dir = tempfile::tempdir().unwrap();
        let fake = ModelInfo { id: "x", label: "x", file: "x.bin", sha256: "00", size: 3, size_mb: 0, min_ram_gb: 0 };
        std::fs::write(dir.path().join("x.bin"), b"abc").unwrap();
        assert!(!is_downloaded(dir.path(), &fake), "unverified files don't count");
        let p = ensure_model(dir.path(), &fake, |_| {});
        assert!(p.is_err());
        assert!(!dir.path().join("x.bin").exists(), "a file with the wrong hash is removed");
    }
}
