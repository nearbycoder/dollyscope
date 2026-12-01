# Architecture

Dollyscope is a Rust workspace: a [Rune](https://github.com/anomalyco/rune) desktop app on top of
eight library crates. Recording captures raw tracks; every effect (zoom, cursor, backdrop, captions)
is applied later from data, so it stays editable, and the editor preview and the export share one
GPU compositor, so what you see is what you export.

```
  capture ──────────────▶ project folder ─────────────▶ pipeline ─────────────▶ MP4 / GIF
  (per-OS screen, audio,   screen.mp4, camera.mp4,       decode (HW) ▸ effects    VideoToolbox / MF /
   camera, input log)      mic.wav, system.wav,          ▸ render (wgpu) ▸        NVENC / AMF / VA-API
                           input.json, cursors/,         encode + audio mix       (+ GIF palette)
                           recording.json, project.json
                                     ▲
                                     │ edits (undo/redo, autosave)
                                   app (Rune UI) ── preview thread ── same compositor
```

## Crates

| Crate | Role | Depends on |
|---|---|---|
| `model` | Data model and on-disk format: `RecordingMeta` (`recording.json`), `InputLog` (`input.json`: cursor samples, clicks, keys, cursor shapes), `Project` (`project.json`: backdrop, frame, cursor, zoom, timeline, captions, export settings), `Library`, `AppSettings`. Atomic writes. | serde |
| `effects` | Pure, deterministic math: analytic springs, the auto-zoom planner (clicks, typing bursts, activity regions), the camera (dead-zone follow in log-zoom space, clamped to the card), cursor smoothing with look-ahead, idle fade, press squash, ripples, keystroke chips, canvas geometry. Rebuilt on every edit; no I/O. | model |
| `render` | The compositor (wgpu: Metal / D3D12 / Vulkan, software adapter as a fallback). Draws one output frame: backdrop (OKLab gradients, procedural light-pool presets, wallpapers, blurred recording), shadowed rounded card with the zoomed screen (footprint-filtered NV12 sampling), webcam bubble, cursor art (system shapes rasterized with resvg), ripples, keystroke chips and captions (fontdue glyph atlas, Inter), watermark. Reads back RGBA (preview) or NV12 (export). | model, effects |
| `media` | FFmpeg (LGPL build, dynamically linked) wrappers: `Mp4Writer` (fragmented while recording, then remuxed to a fast-start MP4), seekable hardware-accelerated `VideoDecoder`, audio reader/WAV writer, GIF writer. Only OS/GPU H.264/HEVC encoders. | ffmpeg-next |
| `capture` | Per-OS capture behind one trait: macOS ScreenCaptureKit (+ system audio), Windows.Graphics.Capture, Linux PipeWire via the xdg-desktop-portal on Wayland and X11 (XShm/XFixes/RandR) elsewhere; mic and loopback audio (cpal / WASAPI), webcam (nokhwa), pointer/button/key sampling. `Recorder` ties them together. | media, effects, model |
| `pipeline` | `OpenProject`: synced decoding of screen and camera, the edit-aware audio mixer (cuts, speed changes), the preview renderer thread, audio playback, export (MP4/GIF, progress, cancel). | render, media, effects |
| `captions` | On-device Whisper (whisper.cpp via whisper-rs; Metal on macOS, CPU elsewhere), model choice by RAM, checksum-verified downloads. | media |
| `licensing` | License keys (Ed25519, offline), the 14-day trial clock, entitlement, signed update manifests, semantic versions. | ed25519-dalek |

## Recording

1. The app builds a `RecordingRequest` (target, fps, max resolution, mic, system audio, camera,
   keystroke detail) and calls `Recorder::start` on a background thread (on Wayland it waits for the
   portal picker).
2. Every track is stamped on one monotonic clock (`capture::clock::now`, the same clock the OS
   stamps frames with). A `TimeMap` maps it to recording time and handles pause/resume.
3. The platform stream delivers frames (NV12 or BGRA) to `RecSink`, which copies them into pooled
   buffers and sends them over a bounded channel to the encoder thread (frames are dropped and counted,
   never queued unbounded). The encoder writes a fragmented MP4 (crash-safe) with variable frame
   timestamps and feeds an activity analyzer (where on screen things changed, used by auto-zoom).
4. `InputTracker` samples the pointer and buttons at 240 Hz (no special permission on any OS) and the
   cursor shape at 10 Hz (deduplicated images in `cursors/`); keys come from the OS key listener and
   are kept as shortcuts only unless "show all typing" is on.
5. Mic and loopback audio go to WAV through cpal on their own threads; the webcam to `camera.mp4`.
6. On stop, the fragmented file is remuxed to `screen.mp4`, the input log and metadata are written,
   and auto-zoom segments are planned into a fresh `project.json`.

Platform notes: macOS needs Screen Recording (and Input Monitoring for keystrokes; Accessibility is
not required). Windows needs nothing special (the capture border and OS cursor are turned off where
Windows allows). On Wayland, clicks can't be observed globally, so zoom targets are inferred from
on-screen activity, and the cursor comes from the portal's cursor metadata.

## Editing

`app/src/state.rs` holds `Ui` (Rune state) and `Editor`: the open project, selection, playhead and
an undo/redo stack of whole-project snapshots (`Editor::edit`). Edits mark the project dirty; it is
saved atomically 0.8 s after the last change. The preview runs on its own thread
(`pipeline::preview`): the UI asks for frame *t* at the preview's device-pixel size, the thread
decodes, composites on the GPU and hands back pixels (`rune::Pixels`), dropping stale requests.
Playback drives the playhead from the audio clock.

The timeline shows the clip with trim handles, cut and speed-up spans and zoom segments; keyboard
shortcuts (Z/C/S, ⌘Z/⇧⌘Z, Space, arrows, Delete) mirror the toolbar.

## Export

`pipeline::export` walks output frames on the edited timeline (cuts removed, speed-ups applied),
decodes the needed source frames (hardware decode where available), composites each on the GPU,
reads back NV12, and encodes with the best working hardware encoder (probed once at startup:
VideoToolbox; NVENC / AMF / Media Foundation; VA-API / NVENC). If an encoder rejects its tuned
settings it is reopened once with its defaults.

Computers without any OS/GPU H.264 encoder (Linux without VA-API H.264, VMs, Windows N) still
work: recordings fall back to Motion JPEG in the same MP4 container (decoded with an exact
full-range BT.601 → limited BT.709 conversion), and MP4 export can use Cisco's prebuilt OpenH264,
downloaded only when the person asks, verified against pinned SHA-256s and re-checked on every load
(see [docs/openh264.md](docs/openh264.md)). GIF export never needs an H.264 encoder. Audio is mixed from mic and system
tracks through the same edits and encoded as AAC. GIF export stores only the changed rectangle of each frame, with its own palette. When the
trial has ended and no license is active, the compositor draws a small watermark. Progress and cancel
are lock-free counters the UI polls.

## Captions

`captions` picks a model by RAM (Base under 8 GB, Small from 8 GB, Large-v3-turbo from 16 GB), downloads it
once from Hugging Face with a progress bar, verifies its SHA-256 (compiled into the app) and runs
whisper.cpp on device (Metal on macOS). Words are stored in `project.json` and drawn by the compositor.

## Licensing and payments

- Keys: `DS1.<base64url(payload JSON)>.<base64url(Ed25519 signature)>`, signed by the checkout
  service and verified offline against a public key compiled into the app (`keys/*.pub`, chosen at
  build time; release builds refuse test keys). Details in [PAYMENTS.md](PAYMENTS.md).
- Trial: 14 days from first launch; the start date is kept in the config folder and in the OS
  credential store and merged, so deleting a file doesn't restart it. Time used never goes backwards
  (the latest time the app was seen running counts), so turning the clock back doesn't extend it.
- Entitlement: trial / licensed / expired-trial (watermark). Activation: paste the key, or click the
  `dollyscope://activate?key=…` link on the purchase page (registered by the installers; on macOS by
  `Info.plist`). Deactivate removes the key from this computer so it can move to another.
- `service/` is the host-agnostic checkout service (Cloudflare Workers-compatible fetch handler):
  creates PaymentIntents, verifies Stripe webhook signatures, issues keys, serves the success page's
  key, and recovers lost keys by email.

## Updates

On launch (unless turned off) the app reads the public `dollyscope-site` repo's releases from the
GitHub API, fetches `latest.json` and `latest.json.sig`, verifies the Ed25519 signature against the
update key compiled in, and offers newer versions. Downloaded installers are checked against the
manifest's SHA-256 before opening. Nothing else is sent.

## Threads

UI (Rune main thread) · preview renderer · playback audio · per recording: capture callback, encoder,
input sampler, mic/loopback/camera writers · export worker · caption worker · downloads. Background
jobs report back with `AppHandle::update` (`Ui::spawn`); headless runs and tests queue results that
`poll()` applies.

## Testing

- Unit tests in every crate (springs, planner, camera, geometry, keys, licensing vectors shared with the
  service, trial merging, manifests, versions, settings/library I/O, Windows/Linux capture logic).
- Integration: MP4 write/read round trips, fragmented/remux, decode accuracy, export of a synthetic
  project, GPU snapshot tests of the compositor.
- Headless UI tests (`app/src/tests.rs`): the real app state and views in Rune's headless runtime,
  driven by scripted clicks/keys/text and file dialogs, asserting on the element and accessibility
  trees, rendering PNGs of each screen; covers onboarding, home, trial expiry, license entry and errors,
  deep links, settings, editor edits/undo, export and export errors.
- `dollyscope --self-test` in CI against every installer, and headless `--snap` renders of each scene.

## Packaging

| OS | Output | Notes |
|---|---|---|
| macOS | `Dollyscope.app` in a DMG (universal) | FFmpeg dylibs in `Contents/Frameworks` (@rpath); hardened runtime + Developer ID + notarization when secrets exist, else ad-hoc |
| Windows | NSIS per-user installer, portable zip | FFmpeg DLLs and Microsoft's redistributable VC++ runtime next to the exe; registers `dollyscope://`; Authenticode when a certificate exists |
| Linux | AppImage, .deb | FFmpeg in `lib/dollyscope` ($ORIGIN rpath); built on Ubuntu 22.04 (glibc 2.35); AppImage carries fallback copies of libva/libpipewire/libasound used only when the system lacks them, and on launch adds its own app-menu entry and `dollyscope://` handler under `~/.local/share` (the .deb registers both system-wide) |

See [RELEASE.md](RELEASE.md).
