# Changelog

All notable changes to Dollyscope. Versions follow semantic versioning. The website's changelog page is generated from `site/src/data/changelog.json`, which mirrors this file.

## [1.0.2] — 2026-12-12

**Deep performance, stability, and quality release.** Forty additional rounds of optimizations across the entire Rust workspace and marketing site, plus updated Rune and `resvg` dependencies.

### GPU compositor, effects & export pipeline

- Eliminated 70–85% background and shadow fragment overdraw behind opaque recording cards, separated NV12 chroma fetches (75% fewer chroma taps), added Interleaved Gradient Noise dithering, CPU-precomputed 8-tap Gaussian blur weights, fused cover-mode YUV conversion, and single-encoder `render_to_rgba_into` / `render_to_nv12_into` / `render_to_nv12_mapped` paths with lazy `Nv12Target` allocation.
- Added 2-stage pipelined MP4 and GIF export with recycled frame buffers, concurrent screen+camera decoding, sample-exact integer audio mixing with anti-aliased fast-forward decimation, lock-free power-of-2 `SpscRing` audio playback, and stale-seek skip in `PreviewRenderer` wired to `rune::Pixels::replace`.
- Rebuilt `dollyscope-effects` with branchless 32-byte `FixedStepSpring`, `TrackData::Raw`, `Arc`-shared tracks for incremental `Composition::rebuild_from`, O(N) monotonic activity scans, prefix-max caption lookup, and wired `ZoomSettings::idle_out`.
- Fixed 9:16 vertical webcam clamp panics, added 1 px cursor atlas gutter padding with auto-reset and path traversal guards, and cached background images in `BgImageCache`.

### Media codecs, capture & local captions

- Added tiled zero-alloc color conversion + `nv12_to_nv12`, multithreaded `SwsScaler`, HW→SW decoder fallback with native stream seek and deferred HW download on skipped frames, writable `AVFrame` pools, native `aac_at`/`aac_mf` encoders, multi-slice zero-alloc OpenH264, native f32 WAV fast path, and an exact-255 median-cut GIF quantizer with dedicated transparency index.
- Hardened capture across macOS, Windows, and Linux: lock-free `Sink::is_accepting()` and `crossbeam-channel` frame pools, lock-free pause interval tracking in `TimeMap`, deterministic `Drop` cleanup on capture streams/trackers, SCK delegate & actual sample-rate handling, persistent DXGI `ScalePool` and double-buffered staging on Windows, `Once` PipeWire init + XFixes cursor notifications + L1 rolling ring buffers on Linux, and ITU-R BS.775 audio downmix.
- Upgraded local Whisper captions to single-pass 16 kHz mono decoding, flash-attention + GPU→CPU fallback, non-speech suppression, token timestamps, and CJK line splitting.

### Desktop UI, dependencies & marketing site

- Moved project opening/closing, library scanning, thumbnail decoding, and Social 9:16 export composition off the UI thread with monotonic generation guards; added smooth scrub pause/resume, selection-preserving undo/redo, persisted global record shortcuts, `reduce_motion` support, and expanded keyboard/screen-reader accessibility.
- Updated `rune`, `rune-kit`, `rune-notify`, `rune-mac`, and 5 patched GPU/text/windowing crates to latest upstream `dev` (`9b1febe0`), upgraded `resvg` `0.45 → 0.50`, migrated `app/` to zero-alloc `rune::IntoTextStr`, and regenerated `THIRD_PARTY_NOTICES.md`.
- Hardened the marketing site with per-page SHA-256 `script-src` CSP (eliminating `'unsafe-inline'`), responsive 800w/1600w WebP `<picture>` screenshots, GPU-composited animations, faster Hero LCP with `mono.woff2` preloading, `FAQPage` JSON-LD, and dead CSS pruning.

## [1.0.1] — 2026-12-12

**Performance, quality, and dependency release.** Forty rounds of targeted optimizations across the GPU compositor, media codecs, capture pipelines, effects engine, desktop UI, and marketing site, plus updated Rust and web dependencies.

### GPU compositor & export performance

- Reused persistent GPU staging readback buffers across frames and batched NV12 conversion + dual-plane readback into a single command submission and poll.
- Added monotonic decoder frame generation tracking and zero-copy `VideoDecoder::frame_ref_at` so repeated source frames skip multi-megabyte NV12 uploads and blurred-backdrop passes.
- Cached blur ping-pong views and bind groups, merged blur passes into the main frame command encoder, halved Gaussian blur `exp()` calls via symmetry, and added viewport occlusion culling when zoomed in.
- Precomputed backdrop preset OKLab uniforms, cached glyph metrics and text layouts keyed on atlas generation, skipped redundant SVG cursor rasterization on atlas hits, and fixed aspect-ratio preservation when resizing oversized background images (now including `.webp`).

### Media codecs, capture & audio

- Eliminated per-frame temporary RGB `AVFrame` allocations via direct `sws_scale`, cached fixed-point `YuvMap` lookup tables, hoisted row scratch allocations out of inner YCbCr loops, and reused FFmpeg frame/packet buffers.
- Upgraded sped-up and non-48 kHz audio playback resampling to linear interpolation, made the CPAL output callback realtime-safe (`try_lock`) with batched atomic counters, and recycled microphone capture sample buffers.
- Added precomputed activity-grid coordinates, lockstep YUYV→NV12 conversion, macOS cursor TIFF-hash pre-checking (avoiding redundant PNG encodes), capped capture frame buffer pools, const CRC32 tables, fused R/B channel swaps, and streaming 16 kHz caption downsampling (6× lower peak RAM).
- Fixed multi-byte Unicode caption line wrapping (`chars().count()`), hardened semver pre-release parsing, and added collision-free atomic writes and partial export paths.

### Effects engine, desktop UI & website

- Precomputed fixed-step spring coefficients (`FixedStepSpring`), shared `Arc<InputLog>` across composition rebuilds, replaced O(N) timeline/click scans with O(log N) binary searches, and unified `PreviewRenderer` locking to eliminate shutdown stalls.
- Moved startup HEVC encoder probing off the UI thread, removed the 400 ms background tray-polling thread in favor of event-driven tray sync, cached theme/kit/swatches/default microphone/caption model status, fixed six timeline `f64::clamp` panic edge cases on short recordings, added full-timeline pixel-culled click ticks, fixed recording discard-during-startup races, and hardened updater download paths.
- Updated Rust workspace dependencies (`sha2` 0.11, `base64` 0.23, `dirs` 7, WebP decoding, and 50+ crate updates) and Astro site dependencies (`astro` 7.5, fonts, `playwright-core`, `subset-font`), fixed missing `--ease` CSS tokens, lazy-loaded below-the-fold screenshots, and paused background-tab media/animations.

## [1.0.0] — 2026-12-01

**First stable open-source release (MIT).** Dollyscope is now completely free and open source for macOS, Windows, and Linux — no account, no subscription, and no feature gates.

### Open source & releases

- Published the full source code under the MIT License at `https://github.com/nearbycoder/dollyscope`.
- Replaced the beta licensing code with `crates/updates`, keeping offline Ed25519-signed release manifests and SHA-256 verification.
- Automatically cleans up leftover `1.0.0-beta.1` config files on upgrade so existing beta installs open straight into the full app.
- Added automated cross-platform CI and tag-based GitHub Releases with stable download URLs for macOS (universal DMG), Windows (NSIS installer and portable ZIP), and Linux (AppImage and Debian package).

### UI & visual polish

- Integrated native window titlebar (`Titlebar::new(52.0)`) with automatic macOS traffic-light clearance, Windows caption insets, and draggable header bars across Home, Editor, Settings, and Onboarding.
- Fixed light-mode switch and slider knob contrast and refined dark/light obsidian and studio-stone control palettes.
- Fixed compact-window (`980×660`) recording sidebar scrolling so the Record button stays pinned and accessible.
- Fixed library card height and middle-truncated folder paths so **Show in Folder** never clips.
- Added two additional cinema backdrop presets (`Cobalt` and `Noir`) for a balanced 3×4 backdrop grid.
- Fixed rightmost timeline ruler clipping and positioned the playhead cap cleanly beneath time labels.
- Added visible amber focus rings across custom buttons, cards, timeline blocks, and swatches, plus scrollbars on inspector and settings panels.
- Fixed live GPU preview and capture source loading when running with a custom `DOLLYSCOPE_HOME` directory.

## [1.0.0-beta.1] — 2026-12-01

**Initial public beta.** First pre-release of Dollyscope for macOS, Windows, and Linux.

### Recording

- Record the full screen, a single window, or a region at 30 or 60 fps and up to 4K.
- Microphone and system audio capture.
- Webcam overlay, circle or rounded, draggable anywhere in the frame.
- Cursor, clicks, and keystrokes recorded as separate tracks so every effect stays editable afterwards.

### Automatic effects

- Auto-zoom toward clicks and typing with critically damped spring easing.
- Cursor smoothing, enlarged vector cursors, hide when idle, and click ripples.
- Optional keystroke overlay (shortcuts only by default so passwords stay private).
- Inferred clicks on Wayland desktops that hide global click events from applications.

### Editor & Export

- Timeline with trim, cut, speed-up, and manual zoom segments.
- Layout controls: padding, cinema backdrops, gradients, blurred recording, solid colours, custom image, corner radius, shadow, and inset.
- Aspect presets: 16:9, 9:16, 1:1, and 4:5.
- On-device speech-to-text captions via Whisper (`whisper.cpp`) with checksum-verified models.
- Hardware-accelerated MP4 (H.264 / HEVC) and GIF export, with optional Cisco OpenH264 download when no hardware H.264 encoder is present.
