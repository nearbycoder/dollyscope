//! Cisco's OpenH264: the H.264 encoder of last resort, downloaded only when the person asks.
//!
//! Dollyscope ships no H.264 encoder of its own; H.264 comes from the operating system or the
//! GPU. Computers with neither (Linux without VA-API H.264 encoding, Windows N editions, virtual
//! machines, CI runners) can use Cisco's prebuilt OpenH264 library instead. Cisco's MPEG LA AVC
//! patent license covers that binary only when the end user downloads it from Cisco, separately
//! from the app, and can turn it off again (`docs/openh264.md`). So the app never bundles it and
//! never builds OpenH264 from source: this module pins one release, checks the download against
//! SHA-256 hashes compiled in, unpacks it (pure-Rust bzip2) into the app's data folder, and loads
//! it at run time ([`activate`]). While active, [`crate::encode`] offers it as the last H.264
//! candidate, [`ENCODER`].

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use ::openh264::encoder::{BitRate, Complexity, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, RateControlMode, UsageType, VuiConfig};
use ::openh264::formats::YUVSlices;
use ::openh264::{OpenH264API, Timestamp};
use parking_lot::RwLock;
use sha2::{Digest, Sha256};

use crate::encode::VideoConfig;
use crate::{MediaError, ff};

/// The pinned OpenH264 release (the version the `openh264` crate's bindings were made for).
pub const VERSION: &str = "2.7.0";
/// The text Cisco's license asks for wherever people can turn the codec on or off.
pub const ATTRIBUTION: &str = "OpenH264 Video Codec provided by Cisco Systems, Inc.";
/// Cisco's license for the binary: BSD, plus the AVC patent portfolio notice and conditions.
pub const LICENSE_URL: &str = "https://www.openh264.org/BINARY_LICENSE.txt";
/// Encoder name in [`crate::encode::encoder_candidates`].
pub const ENCODER: &str = "openh264";

/// One of Cisco's prebuilt libraries, as published at <https://github.com/cisco/openh264/releases>.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binary {
    /// Cisco's platform tag (`linux64`, `win64`, `mac-arm64`, `mac-x64`).
    pub platform: &'static str,
    /// The library's file name once unpacked.
    pub file: &'static str,
    /// Where Cisco serves it, bzip2-compressed.
    pub url: &'static str,
    /// SHA-256 and size of the download (the `.bz2`).
    pub bz2_sha256: &'static str,
    pub bz2_size: u64,
    /// SHA-256 and size of the unpacked library (as in Cisco's `.signed.sha256.txt`).
    pub sha256: &'static str,
    pub size: u64,
}

// Downloaded from ciscobinary.openh264.org and hashed 2026-11-30. The library hashes match Cisco's
// `.signed.sha256.txt` files and the list the `openh264-sys2` crate checks before loading.
pub const LINUX64: Binary = Binary {
    platform: "linux64",
    file: "libopenh264-2.7.0-linux64.8.so",
    url: "https://ciscobinary.openh264.org/libopenh264-2.7.0-linux64.8.so.bz2",
    bz2_sha256: "44ad0dd2c5af2bac84d26f89f2eb4e268708b8739323d15d33837f7221ce4980",
    bz2_size: 628_667,
    sha256: "1522f873a482923c5ec018a4415e1866898197528828c50f90fd300c94620df3",
    size: 1_701_040,
};

pub const WIN64: Binary = Binary {
    platform: "win64",
    file: "openh264-2.7.0-win64.dll",
    url: "https://ciscobinary.openh264.org/openh264-2.7.0-win64.dll.bz2",
    bz2_sha256: "7073fda55e904ac515f787d9728c4bcf9965ec7c91c9f84eae3f260ef9b9b37c",
    bz2_size: 456_237,
    sha256: "0ef5e7f3b38753b15c13afa0418d4d7805fa228e6adfd3e425bbf758cff1c288",
    size: 975_352,
};

/// macOS always has VideoToolbox; these are for testing the fallback there.
pub const MAC_ARM64: Binary = Binary {
    platform: "mac-arm64",
    file: "libopenh264-2.7.0-mac-arm64.dylib",
    url: "https://ciscobinary.openh264.org/libopenh264-2.7.0-mac-arm64.dylib.bz2",
    bz2_sha256: "c9f2338359093a3e0628e01717be373c6948994a6070a706d303f052013e2b5f",
    bz2_size: 467_536,
    sha256: "2e1ae3cd10c08328ca03a1f304fd2a1a2a7e5658c6d5a8582101a963f7995ef0",
    size: 1_208_304,
};

pub const MAC_X64: Binary = Binary {
    platform: "mac-x64",
    file: "libopenh264-2.7.0-mac-x64.dylib",
    url: "https://ciscobinary.openh264.org/libopenh264-2.7.0-mac-x64.dylib.bz2",
    bz2_sha256: "ad0da308841f532c14eaf6aee7c2284761862c834561ad2b7af1bfaae13b9130",
    bz2_size: 545_598,
    sha256: "31d38bcbe9348e9b44ca38dd08fa1e2af79ffce6521276449ef05e3cd39136f4",
    size: 1_398_128,
};

/// Cisco's library for this build's OS and CPU, if Cisco publishes one we've pinned.
pub fn binary_for_this_platform() -> Option<&'static Binary> {
    if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(&LINUX64)
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some(&WIN64)
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some(&MAC_ARM64)
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        Some(&MAC_X64)
    } else {
        None
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("the download failed: {0}")]
    Download(String),
    #[error("the download doesn't match Cisco's OpenH264 {VERSION} (checksum mismatch), so it wasn't installed")]
    Checksum,
    #[error("couldn't unpack the download: {0}")]
    Unpack(String),
    #[error("it downloaded but didn't load ({0})")]
    Load(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub fn library_path(dir: &Path, bin: &Binary) -> PathBuf {
    dir.join(bin.file)
}

fn marker_path(dir: &Path, bin: &Binary) -> PathBuf {
    dir.join(format!("{}.sha256", bin.file))
}

fn part_path(dir: &Path, bin: &Binary) -> PathBuf {
    dir.join(format!("{}.part", bin.file))
}

fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex_digest(&Sha256::digest(bytes))
}

/// Whether `bin` is unpacked in `dir` and passed verification when it was installed. (Loading
/// it with [`activate`] hashes it again.)
pub fn is_installed(dir: &Path, bin: &Binary) -> bool {
    std::fs::metadata(library_path(dir, bin)).is_ok_and(|m| m.len() == bin.size)
        && std::fs::read_to_string(marker_path(dir, bin)).is_ok_and(|s| s.trim() == bin.sha256)
}

/// Installs Cisco's library from `download` (the `.bz2` exactly as Cisco serves it) into `dir`.
/// The download must match `bin`'s size and SHA-256 before it's unpacked, and the unpacked
/// library must match too before anything is written; the library only takes its final name
/// once complete. `progress` gets 0–1 (the download is the first 90%).
pub fn install(download: impl Read, dir: &Path, bin: &Binary, mut progress: impl FnMut(f32)) -> Result<PathBuf, InstallError> {
    // The download: size-capped and hashed as it arrives.
    let mut compressed = Vec::with_capacity(bin.bz2_size as usize);
    let mut hasher = Sha256::new();
    let mut reader = download.take(bin.bz2_size + 1);
    let mut buf = vec![0u8; 64 * 1024];
    let mut last = -1.0f32;
    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(InstallError::Download(e.to_string())),
        };
        hasher.update(&buf[..n]);
        compressed.extend_from_slice(&buf[..n]);
        let p = (0.9 * compressed.len() as f32 / bin.bz2_size.max(1) as f32).min(0.9);
        if p - last >= 0.01 {
            last = p;
            progress(p);
        }
    }
    let digest = hex_digest(&hasher.finalize());
    if compressed.len() as u64 != bin.bz2_size || digest != bin.bz2_sha256 {
        return Err(InstallError::Checksum);
    }
    // Unpack (bounded) and check the library itself.
    let mut lib = Vec::with_capacity(bin.size as usize);
    bzip2::read::BzDecoder::new(compressed.as_slice()).take(bin.size + 1).read_to_end(&mut lib).map_err(|e| InstallError::Unpack(e.to_string()))?;
    if lib.len() as u64 != bin.size || sha256_hex(&lib) != bin.sha256 {
        return Err(InstallError::Checksum);
    }
    std::fs::create_dir_all(dir)?;
    let (path, part) = (library_path(dir, bin), part_path(dir, bin));
    let written = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&part)?;
        f.write_all(&lib)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&part, &path)?;
        std::fs::write(marker_path(dir, bin), bin.sha256)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(e.into());
    }
    progress(1.0);
    Ok(path)
}

/// Turns OpenH264 off (if it was loaded from `dir`) and deletes it. Encoders already running
/// keep their copy loaded until they finish (on Windows the file can't be deleted until then).
pub fn remove(dir: &Path, bin: &Binary) -> std::io::Result<()> {
    if active().is_some_and(|p| p.starts_with(dir)) {
        deactivate();
    }
    // The marker first: a half-finished removal reads as "not installed".
    for p in [marker_path(dir, bin), library_path(dir, bin), part_path(dir, bin)] {
        match std::fs::remove_file(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

static ACTIVE: RwLock<Option<PathBuf>> = RwLock::new(None);

/// The library new encoders load, when OpenH264 is turned on.
pub fn active() -> Option<PathBuf> {
    ACTIVE.read().clone()
}

pub fn is_active() -> bool {
    ACTIVE.read().is_some()
}

/// Verifies the library at `path` against `bin` (size and SHA-256), loads it, encodes a test
/// picture and, if all of that works, makes it the H.264 encoder of last resort.
pub fn activate(path: &Path, bin: &Binary) -> Result<(), InstallError> {
    crate::init();
    let bytes = std::fs::read(path)?;
    if bytes.len() as u64 != bin.size || sha256_hex(&bytes) != bin.sha256 {
        return Err(InstallError::Checksum);
    }
    probe(path).map_err(|e| InstallError::Load(e.to_string()))?;
    *ACTIVE.write() = Some(path.to_path_buf());
    log::info!("OpenH264 {VERSION} active from {}", path.display());
    Ok(())
}

/// Turns OpenH264 off for new encoders.
pub fn deactivate() {
    *ACTIVE.write() = None;
}

/// Activates the library installed in `dir`, if there is one: true when it's now active.
pub fn activate_installed(dir: &Path) -> Result<bool, InstallError> {
    let Some(bin) = binary_for_this_platform() else { return Ok(false) };
    if !is_installed(dir, bin) {
        return Ok(false);
    }
    activate(&library_path(dir, bin), bin)?;
    Ok(true)
}

fn probe(path: &Path) -> crate::Result<()> {
    let cfg = VideoConfig { width: 160, height: 96, fps: 30.0, codec: crate::encode::Codec::H264, bitrate: 500_000, keyint_secs: 1.0, realtime: true };
    let mut enc = H264Encoder::open_at(path, &cfg)?;
    let mut frame = ff::frame::Video::new(ff::format::Pixel::YUV420P, cfg.width, cfg.height);
    for (plane, value) in [(0usize, 16u8), (1, 128), (2, 128)] {
        frame.data_mut(plane).fill(value);
    }
    let mut au = Vec::new();
    let mut sps = None;
    let mut pps = None;
    let _ = enc.encode_into(&frame, 0, &mut au, &mut sps, &mut pps)?;
    if au.is_empty() && sps.is_none() {
        return Err(MediaError::Other("OpenH264 encoded nothing".into()));
    }
    Ok(())
}

/// An OpenH264 encoder for [`crate::encode::Mp4Writer`]: I420 (BT.709, limited range) in,
/// H.264 NAL units out. Constrained Baseline, no B-frames, so every picture comes out at once.
pub(crate) struct H264Encoder {
    enc: Encoder,
    width: usize,
    height: usize,
    threads: u32,
    slices_configured: bool,
}

impl H264Encoder {
    pub(crate) fn open(cfg: &VideoConfig) -> crate::Result<Self> {
        let path = active().ok_or(MediaError::NoEncoder("H.264"))?;
        Self::open_at(&path, cfg)
    }

    fn open_at(path: &Path, cfg: &VideoConfig) -> crate::Result<Self> {
        if cfg.width.max(cfg.height) > 3840 || cfg.width.min(cfg.height) > 2160 {
            return Err(MediaError::Other(format!("OpenH264 encodes up to 3840×2160; this video is {}×{}", cfg.width, cfg.height)));
        }
        // `from_blob_path` also checks the file against the hashes the bindings were made for.
        let api = OpenH264API::from_blob_path(path).map_err(|e| match e {
            openh264_sys2::Error::InvalidHash(_) => MediaError::Other("it isn't a library Cisco published".into()),
            e => MediaError::Other(e.to_string()),
        })?;
        let fps = cfg.fps.clamp(1.0, 240.0);
        // Screen-content mode (OpenH264 has no non-real-time variant of it); export trades speed
        // for quality through the complexity setting. Adaptive quantization and background
        // detection don't apply to screen content.
        let threads = if cfg.width >= 320 && cfg.height >= 192 {
            std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(2).clamp(1, 4)
        } else {
            1
        };
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .adaptive_quantization(false)
            .background_detection(false)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(cfg.bitrate.min(u32::MAX as u64) as u32))
            .max_frame_rate(FrameRate::from_hz(fps as f32))
            .num_threads(threads as u16)
            // Every picture must come out: the muxer's timing assumes one packet per frame.
            .skip_frames(false)
            .intra_frame_period(IntraFramePeriod::from_num_frames((cfg.keyint_secs * fps).round().max(1.0) as u32))
            .complexity(if cfg.realtime { Complexity::Low } else { Complexity::High })
            .vui(VuiConfig::bt709());
        let mut enc = Encoder::with_api_config(api, config).map_err(|e| MediaError::Other(format!("OpenH264: {e}")))?;
        // OpenH264 logs to stderr; keep only errors (it initializes on the first picture, and
        // the trace level is the one option it takes before that).
        let mut level = openh264_sys2::WELS_LOG_ERROR as std::ffi::c_int;
        unsafe { enc.raw_api().set_option(openh264_sys2::ENCODER_OPTION_TRACE_LEVEL, (&raw mut level).cast()) };
        Ok(Self { enc, width: cfg.width as usize, height: cfg.height as usize, threads, slices_configured: threads <= 1 })
    }

    /// Encodes an I420 picture shown at `ms`, appending its Annex B access unit (excluding
    /// repeated SPS/PPS once extracted) directly into `au_out` without per-NAL `Vec` allocations.
    /// Returns whether it's an IDR picture.
    pub(crate) fn encode_into(
        &mut self,
        frame: &ff::frame::Video,
        ms: u64,
        au_out: &mut Vec<u8>,
        sps_out: &mut Option<Vec<u8>>,
        pps_out: &mut Option<Vec<u8>>,
    ) -> crate::Result<bool> {
        let yuv = YUVSlices::new((frame.data(0), frame.data(1), frame.data(2)), (self.width, self.height), (frame.stride(0), frame.stride(1), frame.stride(2)));
        let bs = self.enc.encode_at(&yuv, Timestamp::from_millis(ms)).map_err(|e| MediaError::Other(format!("OpenH264: {e}")))?;
        let key = bs.frame_type() == FrameType::IDR;
        au_out.clear();
        for l in 0..bs.num_layers() {
            let Some(layer) = bs.layer(l) else { continue };
            for n in 0..layer.nal_count() {
                let Some(nal) = layer.nal_unit(n).map(strip_start_code).filter(|b| !b.is_empty()) else { continue };
                let nal_type = nal[0] & 0x1f;
                if nal_type == 7 {
                    if sps_out.is_none() {
                        *sps_out = Some(nal.to_vec());
                    }
                    if sps_out.as_deref() == Some(nal) {
                        continue;
                    }
                } else if nal_type == 8 {
                    if pps_out.is_none() {
                        *pps_out = Some(nal.to_vec());
                    }
                    if pps_out.as_deref() == Some(nal) {
                        continue;
                    }
                }
                au_out.extend_from_slice(&[0, 0, 0, 1]);
                au_out.extend_from_slice(nal);
            }
        }
        // Enable fixed multi-slice encoding once OpenH264 has initialized on frame 0 so subsequent
        // frames parallelize across `self.threads` CPU cores (openh264 defaults to SM_SINGLE_SLICE).
        if !self.slices_configured {
            self.slices_configured = true;
            unsafe {
                let mut params = openh264_sys2::SEncParamExt::default();
                if self.enc.raw_api().get_option(openh264_sys2::ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, (&raw mut params).cast()) == 0 {
                    params.iMultipleThreadIdc = self.threads as u16;
                    params.sSpatialLayers[0].sSliceArgument.uiSliceMode = openh264_sys2::SM_FIXEDSLCNUM_SLICE;
                    params.sSpatialLayers[0].sSliceArgument.uiSliceNum = self.threads;
                    let _ = self.enc.raw_api().set_option(openh264_sys2::ENCODER_OPTION_SVC_ENCODE_PARAM_EXT, (&raw mut params).cast());
                }
            }
        }
        Ok(key)
    }
}

/// A NAL unit without its Annex B start code.
pub(crate) fn strip_start_code(nal: &[u8]) -> &[u8] {
    if nal.starts_with(&[0, 0, 0, 1]) {
        &nal[4..]
    } else if nal.starts_with(&[0, 0, 1]) {
        &nal[3..]
    } else {
        nal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake "library" and the `Binary` describing its (compressed) download.
    fn fake(bytes: &[u8]) -> (Vec<u8>, Binary) {
        let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::best());
        enc.write_all(bytes).unwrap();
        let bz2 = enc.finish().unwrap();
        let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        let bin = Binary {
            platform: "test",
            file: "libopenh264-test.so",
            url: "file:///nowhere",
            bz2_sha256: leak(sha256_hex(&bz2)),
            bz2_size: bz2.len() as u64,
            sha256: leak(sha256_hex(bytes)),
            size: bytes.len() as u64,
        };
        (bz2, bin)
    }

    fn payload() -> Vec<u8> {
        (0..200_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect()
    }

    #[test]
    fn installs_a_verified_download() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = payload();
        let (bz2, bin) = fake(&lib);
        let src = tmp.path().join("download.bz2");
        std::fs::write(&src, &bz2).unwrap();
        let dir = tmp.path().join("codecs");
        assert!(!is_installed(&dir, &bin));
        let mut seen = Vec::new();
        let path = install(std::fs::File::open(&src).unwrap(), &dir, &bin, |p| seen.push(p)).unwrap();
        assert_eq!(path, library_path(&dir, &bin));
        assert_eq!(std::fs::read(&path).unwrap(), lib);
        assert!(is_installed(&dir, &bin));
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "progress only moves forward: {seen:?}");
        assert_eq!(seen.last(), Some(&1.0));
        assert!(!part_path(&dir, &bin).exists());
        remove(&dir, &bin).unwrap();
        assert!(!is_installed(&dir, &bin) && !path.exists());
        remove(&dir, &bin).unwrap();
    }

    #[test]
    fn rejects_corrupt_or_unexpected_downloads() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("codecs");
        let lib = payload();
        let (bz2, bin) = fake(&lib);
        // One flipped byte in the download.
        let mut bad = bz2.clone();
        bad[bz2.len() / 2] ^= 0x40;
        assert!(matches!(install(bad.as_slice(), &dir, &bin, |_| {}), Err(InstallError::Checksum)));
        // Truncated, and too long.
        assert!(matches!(install(&bz2[..bz2.len() - 1], &dir, &bin, |_| {}), Err(InstallError::Checksum)));
        let mut long = bz2.clone();
        long.push(0);
        assert!(matches!(install(long.as_slice(), &dir, &bin, |_| {}), Err(InstallError::Checksum)));
        // A download that matches but unpacks to a different library.
        let other = Binary { sha256: "0000000000000000000000000000000000000000000000000000000000000000", ..bin };
        assert!(matches!(install(bz2.as_slice(), &dir, &other, |_| {}), Err(InstallError::Checksum)));
        // A reader that fails midway.
        struct Flaky(usize);
        impl Read for Flaky {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.0 == 0 {
                    return Err(std::io::Error::new(std::io::ErrorKind::ConnectionReset, "connection reset"));
                }
                self.0 -= 1;
                buf[0] = 0;
                Ok(1)
            }
        }
        assert!(matches!(install(Flaky(10), &dir, &bin, |_| {}), Err(InstallError::Download(_))));
        assert!(!is_installed(&dir, &bin));
        assert!(!library_path(&dir, &bin).exists() && !part_path(&dir, &bin).exists(), "nothing half-written is left");
    }

    #[test]
    fn a_tampered_library_is_not_installed_or_loaded() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("codecs");
        let (bz2, bin) = fake(&payload());
        let path = install(bz2.as_slice(), &dir, &bin, |_| {}).unwrap();
        // Same size, different bytes: the marker still matches, so loading must re-check.
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[100] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(matches!(activate(&path, &bin), Err(InstallError::Checksum)));
        assert!(!is_active());
        std::fs::write(&path, b"short").unwrap();
        assert!(!is_installed(&dir, &bin));
    }

    #[test]
    fn pinned_binaries_are_consistent() {
        for b in [&LINUX64, &WIN64, &MAC_ARM64, &MAC_X64] {
            assert!(b.url.starts_with("https://ciscobinary.openh264.org/") && b.url.ends_with(&format!("{}.bz2", b.file)), "{}", b.url);
            assert!(b.file.contains(VERSION) && b.file.contains(b.platform));
            for h in [b.sha256, b.bz2_sha256] {
                assert!(h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{h}");
            }
            assert!(b.bz2_size < b.size && b.size < 4_000_000);
        }
        if cfg!(any(target_os = "macos", target_os = "windows", target_os = "linux")) && cfg!(target_arch = "x86_64") {
            assert!(binary_for_this_platform().is_some());
        }
        assert_eq!(strip_start_code(&[0, 0, 0, 1, 0x67, 1]), &[0x67, 1]);
        assert_eq!(strip_start_code(&[0, 0, 1, 0x68]), &[0x68]);
    }
}
