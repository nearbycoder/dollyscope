# Architecture

Dollyscope is a native Rust desktop workspace with a strict split between recording raw tracks, simulating non-destructive camera/cursor effects, and compositing frames on the GPU. The editor preview and final exporter share the exact same effect evaluator (`dollyscope-effects`) and GPU compositor (`dollyscope-render`), so what you see while scrubbing is frame-identical to what exports.

## Component overview

```mermaid
flowchart LR
    subgraph Capture["Capture (crates/capture)"]
        SC["Screen capture\n(ScreenCaptureKit / WGC / PipeWire / X11)"]
        IN["Input tracker\n(Cursor, clicks, keys, activity)"]
        AU["Audio & webcam\n(CoreAudio / WASAPI / PipeWire / nokhwa)"]
    end

    subgraph Project["Project bundle (.dollyscope)"]
        MP4["screen.mp4 + camera.mp4"]
        WAV["mic.wav + system.wav"]
        JSON["recording.json + input.json + project.json"]
    end

    subgraph Engine["Non-destructive engine"]
        MOD["crates/model\nSchemas & timeline math"]
        EFF["crates/effects\nAuto-zoom, 120 Hz springs,\ncursor smoothing"]
        REN["crates/render\nwgpu compositor\n(Metal / D3D12 / Vulkan)"]
        MED["crates/media\nLGPL FFmpeg + GIF +\noptional OpenH264"]
        CAP["crates/captions\nLocal whisper.cpp"]
    end

    subgraph App["Desktop app (app/)"]
        UI["Rune UI\nHome, HUD, Editor,\nTimeline, Export, Settings"]
        PIP["crates/pipeline\nPreview worker & exporter"]
        UPD["crates/updates\nEd25519 manifest check"]
    end

    SC --> MP4
    AU --> MP4
    AU --> WAV
    IN --> JSON

    MP4 --> PIP
    WAV --> PIP
    JSON --> MOD --> EFF --> REN
    PIP --> REN
    REN --> UI
    REN --> MED
    WAV --> CAP --> JSON
    UPD --> UI
```

## Workspace crates and modules

| Crate | Package name | Responsibility |
| --- | --- | --- |
| `app/` | `dollyscope-app` | Rune desktop UI (`ui/{onboarding,home,hud,editor,inspector,timeline,export,settings,widgets}.rs`), theme tokens (`theme.rs`), profile paths (`paths.rs`), capture orchestration (`recording.rs`), OpenH264 download state machine (`codecs.rs`), caption workflow (`captioning.rs`), tray/menu/file associations (`desktop_integration.rs`), update checker (`updater.rs`), headless UI test suite (`tests.rs`). |
| `crates/model` | `dollyscope-model` | Serializable data model: `RecordingMeta`, `InputLog`, `Project`, `AppSettings`, `Library`, and `EditMap` (mapping between source timestamps and output timestamps across trims, cuts, and speed ranges). |
| `crates/effects` | `dollyscope-effects` | Deterministic effect engine: `auto_segments` (detects zoom bursts from clicks, typing, and on-screen changes), `CameraTrack` (120 Hz critically damped spring simulation in log-zoom space), `CursorTrack` (EMA smoothing, idle fade, click ripples), keystroke badge formatting, and canvas geometry. |
| `crates/render` | `dollyscope-render` | Single-pass `wgpu` compositor (`Metal` on macOS, `Direct3D 12` on Windows, `Vulkan` on Linux, software adapter fallback). Draws procedural cinema backdrops, gradients, blurred recordings, rounded frames, soft shadows, crisp vector cursor atlas, click ripples, webcam bubbles, keystroke chips, and caption bands. |
| `crates/media` | `dollyscope-media` | Dynamically linked LGPL-2.1+ FFmpeg (`avcodec`, `avformat`, `avutil`, `swscale`, `swresample`) for hardware H.264/HEVC encoding (VideoToolbox, Media Foundation, NVENC, AMF, VA-API), royalty-free MJPEG recording fallback, AAC/WAV audio mixing, animated GIF writer, and runtime loader for Cisco's optional OpenH264 binary. |
| `crates/capture` | `dollyscope-capture` | Platform screen, window, area, input, audio, and camera capture (`macos.rs`, `windows/*`, `linux/*`, `mic.rs`, `camera.rs`, `activity.rs`, `recorder.rs`). Pure logic (`win_logic.rs`, `linux_logic.rs`) is split out so cross-platform unit tests run on every OS. |
| `crates/captions` | `dollyscope-captions` | Local speech-to-text via `whisper-rs` (`whisper.cpp`), RAM-based model recommendation, HTTPS model download with compiled-in SHA-256 verification, and caption line splitting. |
| `crates/pipeline` | `dollyscope-pipeline` | Opens `.dollyscope` bundles (`OpenProject`), decodes synchronized screen/webcam frames (`Sources`), runs the background `PreviewRenderer` worker for live scrubbing and playback (`Playback`), and drives full-resolution `export()`. |
| `crates/updates` | `dollyscope-updates` | Semantic version parsing (`version.rs`) and offline Ed25519 verification (`update.rs`) of signed `latest.json` release manifests against `keys/update.pub` plus SHA-256 download hashing. |

## Threading model

Dollyscope isolates blocking I/O, capture callbacks, GPU rendering, and media encoding off the UI thread so the interface remains responsive at 60 fps:

1. **UI thread (Rune main loop):** Owns `Ui` state, layout, keyboard/pointer events, tray menu updates, and window painting. Never decodes video, writes files in bulk, or blocks on network I/O.
2. **Capture threads (while recording):**
   - OS screen stream callback (`ScreenCaptureKit` dispatch queue, WGC D3D11 worker thread, PipeWire main loop, or X11 capture thread) pushes paced frames to the encoder queue and feeds a downsampled luma copy to `ActivityAnalyzer` (every 150 ms).
   - Video encoder thread writes fragmented MP4 (`screen.mp4`) so recordings stay recoverable if interrupted; optional webcam thread writes `camera.mp4`.
   - Audio capture threads (`cpal` / CoreAudio / WASAPI loopback / PipeWire monitor) stream raw PCM to `mic.wav` and `system.wav`.
   - Input tracker polls pointer coordinates at up to 240 Hz and listens for clicks/keystrokes (platform permitting) to produce `input.json`.
3. **Preview worker thread (`crates/pipeline/src/preview.rs`):** Dedicated thread per open editor session owning its own `wgpu` `Renderer` and FFmpeg decoders. Requests coalesce to the latest `(version, playhead, size)` tuple, so rapid timeline scrubbing never builds a backlog.
4. **Export / transcription / download workers (`Ui::spawn`):** One-off background threads posting progress updates via atomics (`ExportProgress`) and completion callbacks back to the UI thread via `AppHandle::update` (or the deterministic `jobs` queue in headless tests).

## Storage and privacy

Every recording is a self-contained directory ending in `.dollyscope`:

```text
Recording 2026-12-01 14.20.05 a1b2c3.dollyscope/
├── recording.json   # Track metadata, source kind, dimensions, FPS, duration
├── input.json       # Pointer samples, clicks, keystrokes, cursor shapes, activity regions
├── project.json     # Non-destructive edits: zoom segments, cuts, speed, backdrop, captions
├── screen.mp4       # Captured screen track (H.264 / HEVC / MJPEG)
├── camera.mp4       # Optional webcam track
├── mic.wav          # Optional microphone track (PCM)
├── system.wav       # Optional system audio track (PCM)
└── thumbnail.png    # Library card thumbnail
```

- **No encryption lock-in:** Project files are standard JSON, MP4, WAV, and PNG so you can inspect, archive, move, or process your recordings with standard tools at any time.
- **No OS credential storage in 1.0.0:** Dollyscope stores no secrets or tokens in the OS keychain. On first launch after upgrading from the `1.0.0-beta.1` pre-release, `Paths::cleanup_legacy_beta_state` quietly deletes obsolete beta files (`trial.json`, `license.json`) and removes the legacy `com.dollyscope.app.trial` keychain entry.
- **Profile isolation:** Setting `DOLLYSCOPE_HOME=<dir>` redirects `config/`, `data/`, and `Library/` to `<dir>` without touching the user's real OS directories or keychain.

## Model management

On-device captions use quantized Whisper (`ggml`) models downloaded on demand from `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/` into `<data>/models/`:

| Model | File | Size | Auto-selected for | SHA-256 |
| --- | --- | --- | --- | --- |
| Base | `ggml-base-q5_1.bin` | 57 MB | `< 8 GB` RAM | `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898` |
| Small | `ggml-small-q5_1.bin` | 181 MB | `8–15 GB` RAM | `ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb` |
| Large v3 Turbo | `ggml-large-v3-turbo-q5_0.bin` | 547 MB | `≥ 16 GB` RAM | `394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2` |

Downloads stream into a `.part` file while hashing with SHA-256; if the digest does not match the compiled-in hash, the partial file is deleted immediately and never loaded.

## Update mechanism

Updates are checked against GitHub Releases for `nearbycoder/dollyscope`:

1. `app/src/updater.rs` fetches `https://api.github.com/repos/nearbycoder/dollyscope/releases?per_page=10` (at most once every 24 hours when enabled, or on demand in **Settings → About**).
2. For the newest release carrying both `latest.json` and `latest.json.sig`, the app downloads both files and calls `updates::verify_manifest`.
3. `crates/updates` verifies the raw Ed25519 signature of `latest.json` against the 32-byte public key embedded at build time from `keys/update.pub` (checked by `crates/updates/build.rs`).
4. If the verified manifest version is newer than `CARGO_PKG_VERSION`, Settings → About displays the release notes and a download action.
5. When the user clicks **Download update**, the installer for the current OS/architecture is downloaded, verified against the manifest's `sha256` digest, and handed to the OS to install.
