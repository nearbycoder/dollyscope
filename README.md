<div align="center">

# Dollyscope

**Hit record. We'll direct.**

[![CI](https://github.com/nearbycoder/dollyscope/actions/workflows/ci.yml/badge.svg)](https://github.com/nearbycoder/dollyscope/actions/workflows/ci.yml)
[![Latest Release](https://img.shields.io/github/v/release/nearbycoder/dollyscope?label=release)](https://github.com/nearbycoder/dollyscope/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-ffb13b.svg)](LICENSE)
[![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows%20%7C%20Linux-24292f.svg)](#download)

Dollyscope is a free, open-source native screen recorder for macOS, Windows, and Linux built in Rust and `wgpu`. It records your screen, audio, webcam, cursor, clicks, and keyboard shortcuts on separate tracks — then automatically adds smooth click-following zoom, a gliding vector cursor, cinema backdrops, and on-device captions while keeping every effect non-destructively editable after you stop recording. No account, no telemetry, and no watermarks.

<img src="docs/images/demo.gif" alt="Animated demo exported directly by Dollyscope showing automatic click-following zoom, smooth gliding cursor, click ripples, rounded screen frame, and Tungsten studio backdrop" width="760">

</div>

---

## Download

Free, open source (MIT), no account required. Download the latest release for your platform, or visit the **[website](https://nearbycoder.github.io/dollyscope-site/)** and **[all releases](https://github.com/nearbycoder/dollyscope/releases)**.

| Platform | Download | Type | Size | Minimum OS | Checksum |
| --- | --- | --- | --- | --- | --- |
| **macOS** (Apple Silicon & Intel) | [Dollyscope-macos-universal.dmg](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-macos-universal.dmg) | Universal disk image (`.dmg`) | ~39 MB | macOS 13 Ventura+ | [.sha256](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-macos-universal.dmg.sha256) |
| **Windows** (x64 Installer) | [Dollyscope-windows-x64-setup.exe](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-windows-x64-setup.exe) | NSIS installer (`.exe`) | ~13 MB | Windows 10 (2004+) / 11 | [.sha256](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-windows-x64-setup.exe.sha256) |
| **Windows** (x64 Portable) | [Dollyscope-windows-x64-portable.zip](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-windows-x64-portable.zip) | Portable archive (`.zip`) | ~18 MB | Windows 10 (2004+) / 11 | [.sha256](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-windows-x64-portable.zip.sha256) |
| **Linux** (x86_64 AppImage) | [Dollyscope-linux-x86_64.AppImage](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-linux-x86_64.AppImage) | Universal AppImage | ~23 MB | Linux x86_64 (glibc 2.35+) | [.sha256](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-linux-x86_64.AppImage.sha256) |
| **Linux** (Debian / Ubuntu) | [dollyscope-linux-amd64.deb](https://github.com/nearbycoder/dollyscope/releases/latest/download/dollyscope-linux-amd64.deb) | Debian package (`.deb`) | ~17 MB | Ubuntu 22.04+ / Debian 12+ | [.sha256](https://github.com/nearbycoder/dollyscope/releases/latest/download/dollyscope-linux-amd64.deb.sha256) |

Combined checksums for every file: **[SHA256SUMS.txt](https://github.com/nearbycoder/dollyscope/releases/latest/download/SHA256SUMS.txt)**. Every release also ships an Ed25519-signed manifest (`latest.json` + `latest.json.sig`) verified by the in-app updater against [`keys/update.pub`](keys/update.pub).

---

## Features

### Automatic click-following zoom & non-destructive timeline
Dollyscope analyzes recorded clicks, typing bursts, and on-screen pixel changes to insert smooth auto-zoom segments driven by 120 Hz critically damped springs. Every auto-zoom lands on the timeline as an editable segment — drag its edges, adjust depth (`1.2×–3.0×`), switch between **Follow action** and **Center**, add manual zooms (`Z`), trim, cut (`C`), or speed up (`S`) at any time.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-zoom-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/editor-zoom-light.png">
  <img alt="Dollyscope Editor zoomed 1.8x onto the Fernwork New task dialog with the Zoom inspector and selected timeline zoom bar" src="docs/images/editor-zoom-dark.png">
</picture>

### Gliding vector cursor & click ripples
Because the OS cursor is excluded during capture and redrawn from the 240 Hz input log, you can smooth shaky pointer movement, enlarge standard arrow/hand/I-beam cursors as razor-sharp vectors, fade the pointer when idle, and highlight clicks with subtle ripples.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-cursor-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/editor-cursor-light.png">
  <img alt="Dollyscope Cursor inspector showing an enlarged vector pointing hand and click ripple ring on the New task button" src="docs/images/editor-cursor-dark.png">
</picture>

### Cinema backdrops, frames & aspect presets
Choose from 12 built-in cinema backdrops, 6 gradients, 8 solid colours, a softly blurred copy of your own recording, or any custom image, with real-time padding, corner radius, shadow, inset, and `16:9` / `9:16` / `1:1` / `4:5` presets rendered by the same `wgpu` GPU compositor used for export.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/editor-light.png">
  <img alt="Dollyscope Editor displaying a Fernwork demo recording on a cinema backdrop with 12 backdrop presets and timeline below" src="docs/images/editor-dark.png">
</picture>

### Draggable webcam bubble
Record your webcam on an independent track so you can toggle it on or off after recording, switch between Circle and Rounded frames, resize, mirror, snap to any corner, or drag the bubble anywhere in the preview stage.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-camera-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/editor-camera-light.png">
  <img alt="Dollyscope Camera inspector with a circular webcam bubble in the lower right corner of the preview" src="docs/images/editor-camera-dark.png">
</picture>

### On-device Whisper captions & shortcut-safe keystrokes
Generate word-timed subtitles locally with `whisper.cpp` (SHA-256-verified models download once and run on Metal on macOS or CPU elsewhere — audio never leaves your computer), and optionally display subtle shortcut chips while keeping plain typing and passwords private by default.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-captions-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/editor-captions-light.png">
  <img alt="Dollyscope Overlays and Captions inspector showing keystroke chips and local Whisper speech-to-text controls" src="docs/images/editor-captions-dark.png">
</picture>

### Hardware-accelerated MP4 & GIF export
Export crisp `1080p`, `4K`, `720p`, vertical `9:16` MP4 (`H.264` or `HEVC` + `AAC`) or delta-compressed animated GIFs with live size estimates using your OS/GPU hardware encoder (VideoToolbox, Media Foundation, NVENC, AMF, VA-API), plus an automatic MJPEG recording fallback and optional Cisco OpenH264 download on systems without hardware H.264.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/export-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/export-light.png">
  <img alt="Dollyscope Export dialog showing 1080p, 4K, 720p, 9:16, and GIF presets, frame rate, quality slider, and size estimate" src="docs/images/export-dark.png">
</picture>

### Native Rust desktop app across macOS, Windows, and Linux
No Electron and no bundled browser engine — Dollyscope runs natively with integrated window chrome, dark and light themes, full keyboard navigation, and AccessKit screen-reader labels across all three operating systems.

<details>
<summary><strong>See Dollyscope running on macOS, Windows, and Linux</strong></summary>

**macOS (real packaged window capture with native traffic lights):**
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/platform-macos-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/platform-macos-light.png">
  <img alt="Real packaged macOS window of Dollyscope showing native macOS window chrome, traffic lights, and live GPU editor preview" src="docs/images/platform-macos-dark.png">
</picture>

**Windows x64 (rendered on Windows CI):**
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/platform-windows-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/platform-windows-light.png">
  <img alt="Dollyscope Home screen rendered on Windows x64 showing Ctrl+Shift+2 shortcut and recording library" src="docs/images/platform-windows-dark.png">
</picture>

**Linux x86_64 (rendered on Ubuntu Linux CI):**
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/platform-linux-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/platform-linux-light.png">
  <img alt="Dollyscope Home screen rendered on Linux x86_64 showing Ctrl+Shift+2 shortcut and recording library" src="docs/images/platform-linux-dark.png">
</picture>

</details>

---

## How it works

1. **Grant recording permissions once.** On first launch, Dollyscope walks you through OS permissions (on macOS, Screen & System Audio Recording and optional Input Monitoring; on Linux Wayland, the desktop portal prompts when you record).
   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/images/onboarding-permissions-dark.png">
     <source media="(prefers-color-scheme: light)" srcset="docs/images/onboarding-permissions-light.png">
     <img alt="Step 1: Dollyscope permissions setup screen" src="docs/images/onboarding-permissions-dark.png">
   </picture>

2. **Pick your capture source and hit Record.** Choose **Display**, **Window**, or **Area**, toggle Microphone, System audio, or Camera, choose `30` or `60 fps` up to `4K`, and press **Record** (`⇧⌘2` / `Ctrl+Shift+2`).
   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/images/home-dark.png">
     <source media="(prefers-color-scheme: light)" srcset="docs/images/home-light.png">
     <img alt="Step 2: Dollyscope Home screen with New recording controls and library" src="docs/images/home-dark.png">
   </picture>

3. **Record cleanly with the hidden floating HUD.** Dollyscope hides its main window and floats a compact timer, live audio meter, Pause, Restart, and Stop pill that is excluded from your captured video.
   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/images/hud-recording-dark.png">
     <source media="(prefers-color-scheme: light)" srcset="docs/images/hud-recording-light.png">
     <img alt="Step 3: Dollyscope floating recording HUD pill showing elapsed time, mic meter, Pause, Restart, and Stop" src="docs/images/hud-recording-dark.png">
   </picture>

4. **Review and tweak auto-zoom, cursor, backdrop, and cuts.** Stopping immediately opens the recording in the Editor with auto-zoom segments already placed on the timeline. Adjust any zoom, backdrop, webcam bubble, caption, cut, or speed-up non-destructively.
   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/images/editor-zoom-dark.png">
     <source media="(prefers-color-scheme: light)" srcset="docs/images/editor-zoom-light.png">
     <img alt="Step 4: Editing auto-zoom segments and visual effects in the Dollyscope Editor" src="docs/images/editor-zoom-dark.png">
   </picture>

5. **Export crisp MP4 or GIF.** Press `⌘E` / `Ctrl+E`, pick your preset (`1080p`, `4K`, `720p`, `9:16`, or `GIF`), and export directly on your GPU with live progress and cancel support.
   <picture>
     <source media="(prefers-color-scheme: dark)" srcset="docs/images/export-progress-dark.png">
     <source media="(prefers-color-scheme: light)" srcset="docs/images/export-progress-light.png">
     <img alt="Step 5: Exporting video in Dollyscope with live rendering progress bar" src="docs/images/export-progress-dark.png">
   </picture>

---

## Getting started

### Installing on each OS

- **macOS:** Download [`Dollyscope-macos-universal.dmg`](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-macos-universal.dmg), open it, and drag **Dollyscope.app** into **Applications**.
- **Windows:** Run [`Dollyscope-windows-x64-setup.exe`](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-windows-x64-setup.exe) (installs to Start Menu and registers `.dollyscope` bundles), or extract [`Dollyscope-windows-x64-portable.zip`](https://github.com/nearbycoder/dollyscope/releases/latest/download/Dollyscope-windows-x64-portable.zip) anywhere and run `dollyscope.exe`.
- **Linux:**
  - **AppImage:** `chmod +x Dollyscope-linux-x86_64.AppImage && ./Dollyscope-linux-x86_64.AppImage` (on Ubuntu 24.04 without FUSE 2, install `libfuse2t64` or prefix with `APPIMAGE_EXTRACT_AND_RUN=1`).
  - **Debian / Ubuntu (`.deb`):** `sudo apt install ./dollyscope-linux-amd64.deb`.

### First launch of an unsigned build

Release installers are built directly from this public repository on GitHub Actions and are not code-signed with paid Developer ID or Authenticode certificates yet. Your OS asks you to confirm once on first launch:

#### macOS Gatekeeper

<img src="docs/images/gatekeeper-macos.png" alt="Real macOS Gatekeeper dialog stating Dollyscope Not Opened because Apple could not verify the developer" width="320">

1. Drag **Dollyscope.app** into **Applications**, double-click it once, and click **Done** on the Gatekeeper dialog above.
2. Open **System Settings → Privacy & Security**, scroll down to **Security**, and click **Open Anyway** next to *"Dollyscope was blocked to protect your Mac"*.
3. Confirm with Touch ID or your Mac password and click **Open**. *(Terminal equivalent: `xattr -dr com.apple.quarantine /Applications/Dollyscope.app`.)*

#### Windows SmartScreen

1. Double-click `Dollyscope-windows-x64-setup.exe` (or `dollyscope.exe` from the portable ZIP).
2. When Windows displays the blue **"Windows protected your PC"** screen, click **More info**.
3. Click **Run anyway**. (If Microsoft Edge flags the download before saving, click **`…` → Keep → Show more → Keep anyway**.)

### Permissions (what Dollyscope asks for, why, and how to grant or revoke)

| OS | Permission / Behavior | Why it is needed | How to grant or revoke |
| --- | --- | --- | --- |
| **macOS** | **Screen & System Audio Recording** *(required)* | Captures displays, windows, and system audio via `ScreenCaptureKit`. | **System Settings → Privacy & Security → Screen & System Audio Recording**. Quit and reopen Dollyscope after changing. |
| **macOS** | **Input Monitoring** *(optional)* | Logs exact click coordinates and shortcut keys for click ripples, keystroke chips, and auto-zoom. Without it, auto-zoom still infers clicks from pointer pauses and screen changes. | **System Settings → Privacy & Security → Input Monitoring**. |
| **macOS** | **Microphone** / **Camera** *(optional)* | Captures voiceover audio and/or webcam bubble when toggled on. | **System Settings → Privacy & Security → Microphone / Camera**. |
| **Windows** | **Screen capture & border** | Uses `Windows.Graphics.Capture` (no prompt needed). On Windows 11, Dollyscope requests borderless capture (`IsBorderRequired = false`) to suppress the yellow border; older Windows 10 builds may show Windows's yellow border. | Managed automatically by Windows; Microphone & Camera toggles live in **Settings → Privacy & security → Microphone / Camera**. |
| **Linux (Wayland)** | **PipeWire ScreenCast portal** | Wayland requires you to approve a monitor or window via `xdg-desktop-portal` when starting a recording. Dollyscope passes `PersistMode` and keeps an in-session restore token so later recordings skip the picker where your portal allows it. | Approve or cancel in the desktop portal dialog; revoke in your desktop's portal/privacy settings. |
| **Linux (X11)** | **Automatic X11 fallback** | On X11 sessions, Dollyscope captures via MIT-SHM / `GetImage`, reads cursors via `XFixes`, and logs clicks and shortcuts directly without a portal prompt. | Automatic whenever `WAYLAND_DISPLAY` is unset. |
| **Linux (Wayland clicks)** | **Automatic click inference** | Wayland hides global clicks from apps, so Dollyscope reads cursor metadata from PipeWire and infers clicks whenever the pointer rests (< 1% diagonal for 0.35 s) next to pixel changes. | Automatic; manual zooms (`Z`) can also be placed anywhere on the timeline. |

### First-run guide & where to find Dollyscope afterwards

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/onboarding-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="docs/images/onboarding-light.png">
  <img alt="Dollyscope first-run welcome screen" src="docs/images/onboarding-dark.png">
</picture>

- **macOS:** Lives in `/Applications/Dollyscope.app` (Spotlight / Launchpad) and shows a template lens icon in the **menu bar** (`Start Recording`, `Open Dollyscope`, `Quit`).
- **Windows:** Launches from the **Start menu** (or your extracted portable folder) and lives in the **system tray** notification area.
- **Linux:** Launches from your **application launcher** (`.deb`, or integrated `.desktop` entry) and exposes a StatusNotifier/AppIndicator **tray icon**. On **GNOME**, install the **AppIndicator and KStatusNotifierItem Support** extension (`gnome-shell-extension-appindicator`) to show tray icons in the top bar.

---

## System requirements

| Requirement | Details |
| --- | --- |
| **OS versions** | **macOS 13 Ventura+** · **Windows 10 (version 2004 / build 19041+) or Windows 11** · **Linux x86_64** (glibc 2.35+, e.g. Ubuntu 22.04+, Debian 12+, Fedora 39+, Arch) |
| **CPU & architecture** | macOS: **Apple Silicon (`arm64`) & Intel (`x86_64`) universal** · Windows & Linux: **64-bit `x86_64`** (built for portable x86_64 baseline without requiring AVX2/AVX-512) |
| **RAM** | **4 GB** minimum · **8 GB+** recommended · **16 GB+** recommended for the `Large v3 Turbo` local Whisper caption model |
| **GPU (and without one)** | Hardware GPU supporting **Metal** (macOS), **Direct3D 12** (Windows), or **Vulkan** (Linux) recommended. Without a hardware GPU, `wgpu` falls back automatically to software rendering (**Windows WARP** / **Linux Mesa `llvmpipe`**). Without a hardware H.264 encoder, recording falls back to built-in MJPEG and MP4 export can download Cisco's free **OpenH264** codec. |
| **Disk space** | ~60–100 MB for the app + bundled LGPL FFmpeg; optional **57 MB** (`Base`), **181 MB** (`Small`), or **547 MB** (`Large v3 Turbo`) for on-device Whisper models; plus space for your `.dollyscope` recordings (~15–80 MB/min depending on resolution and motion). |
| **Linux display & audio** | **Wayland** with PipeWire + `xdg-desktop-portal` (`-gnome`, `-kde`, `-wlr`, or `-hyprland`), or **X11**. System audio uses PipeWire monitor. Tested in CI on **Ubuntu 22.04** with Mesa software Vulkan (`llvmpipe`); real-desktop Linux capture has not been tested across every compositor (see [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md)). |

---

## Privacy at a glance

- **Stays on your computer:** Recordings, audio, webcam video, cursor logs, keystrokes, edits, exports, and Whisper caption transcription stay 100% on your local disk. No account, no analytics, no telemetry, no crash uploader. Plain typing is never recorded unless you explicitly turn on **Show all typing**.
- **Every network request Dollyscope can make (all optional):**

| Purpose | When it runs | Exact URL | Verification |
| --- | --- | --- | --- |
| **Update check** | Once every 24 hours on startup (toggleable in Settings → About) or when you click **Check for updates** | `https://api.github.com/repos/nearbycoder/dollyscope/releases?per_page=10` and `https://github.com/nearbycoder/dollyscope/releases/download/...` | Ed25519 manifest signature (`keys/update.pub`) + SHA-256 installer hash |
| **Whisper caption model** | Only when you click **Generate captions** and no model is downloaded yet | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-*.bin` | Hardcoded SHA-256 digest compiled into the app |
| **Cisco OpenH264 codec** | Only on computers without hardware H.264 and only after you click **Download OpenH264** | `https://ciscobinary.openh264.org/<platform-file>.bz2` | Hardcoded SHA-256 digests of both archive and unpacked binary |

See [PRIVACY.md](PRIVACY.md) for full details.

---

## Build from source

Requires Rust `1.99.1` (installed automatically via [`rust-toolchain.toml`](rust-toolchain.toml)) and platform build tools (`nasm`, `cmake`, `pkg-config`, plus LLVM/Clang on Windows and PipeWire/X11/Vulkan dev packages on Linux):

```bash
git clone https://github.com/nearbycoder/dollyscope.git
cd dollyscope

# 1. Build bundled LGPL FFmpeg (choose: macos-arm64, macos-universal, or linux-x86_64)
scripts/ffmpeg/build-ffmpeg.sh macos-arm64
ln -sfn macos-arm64 third_party/ffmpeg/current

# 2. Run Dollyscope from source
cargo run -p dollyscope-app

# 3. Run the exact CI verification suite (fmt, clippy, workspace tests)
scripts/ci/test.sh
```

Read **[docs/BUILDING.md](docs/BUILDING.md)** for complete macOS, Windows, and Linux setup, packaging instructions, and build troubleshooting.

---

## Documentation

| Document | Contents |
| --- | --- |
| [docs/USER-GUIDE.md](docs/USER-GUIDE.md) | Complete manual: every screen, auto-zoom & timeline editing, export reference, settings table, shortcuts table, LGPL FFmpeg swap guide, storage, updates, and uninstalling |
| [docs/BUILDING.md](docs/BUILDING.md) | Complete build, test, screenshot regeneration, and local packaging guide for macOS, Windows, and Linux |
| [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) | Permissions, unsigned builds, audio/display, Linux Wayland/PipeWire/X11/GNOME quirks, GPU fallback, logs, and FAQ |
| [docs/openh264.md](docs/openh264.md) | Motion JPEG fallback and Cisco OpenH264 download architecture and hashes |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Component diagram, crate map, threading model, `.dollyscope` storage format, Whisper models, and signed updater |
| [RELEASE.md](RELEASE.md) | Cutting a tag-based release on GitHub's free runners and signing `latest.json` |
| [PRIVACY.md](PRIVACY.md) | Local-first privacy guarantees and exact outbound URLs |
| [CHANGELOG.md](CHANGELOG.md) | Release history |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Development workflow, lints, UI tests, and regenerating screenshots |
| [SECURITY.md](SECURITY.md) | Private vulnerability reporting and security architecture |
| [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) | Contributor Covenant v2.1 |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | Open-source licenses, LGPL-2.1+ FFmpeg notices, and source offer |

---

## Contributing, license, and acknowledgements

Contributions are warmly welcome — see **[CONTRIBUTING.md](CONTRIBUTING.md)** to get started, or open a [bug report](https://github.com/nearbycoder/dollyscope/issues/new?template=bug_report.yml) or [feature request](https://github.com/nearbycoder/dollyscope/issues/new?template=feature_request.yml).

Dollyscope is licensed under the **[MIT License](LICENSE)**.

### Acknowledgements

- **[Rune](https://github.com/anomalyco/rune)** — native Rust desktop UI framework.
- **[wgpu](https://wgpu.rs/)** — cross-platform GPU compositing (Metal, Direct3D 12, Vulkan).
- **[FFmpeg](https://ffmpeg.org/)** — dynamically linked LGPL-2.1+ media libraries (`libavcodec`, `libavformat`, `libavutil`, `libswscale`, `libswresample`). You can swap in your own LGPL-compatible build at any time (see [docs/USER-GUIDE.md](docs/USER-GUIDE.md#9-bundled-ffmpeg-and-optional-openh264)).
- **[whisper.cpp](https://github.com/ggml-org/whisper.cpp)** — on-device speech-to-text transcription.
- **OpenH264 Video Codec provided by Cisco Systems, Inc.** — optional end-user download only on computers without a hardware H.264 encoder ([docs/openh264.md](docs/openh264.md)).

Full third-party license attributions live in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
