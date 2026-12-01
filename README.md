<img src="packaging/icons/linux/hicolor/128x128/apps/com.dollyscope.app.png" width="64" height="64" alt="">

# Dollyscope

**Hit record. We'll direct.** Dollyscope records your screen and turns it into a polished demo on its
own: smooth zooms that follow your clicks and typing, a gliding enlarged cursor with click ripples,
and cinematic backdrops with padding, rounded corners and shadows. Every effect stays editable after
recording. Windows, Mac and Linux. Pay once.

- Website: https://nearbycoder.github.io/dollyscope-site/
- Downloads and releases: https://github.com/nearbycoder/dollyscope-site/releases

## What it does

| | |
|---|---|
| **Capture** | Full screen, a window or an area, 30/60 fps up to 4K. Microphone, system audio and an optional webcam bubble. Cursor positions, clicks and keystrokes are recorded as separate tracks, so every effect is editable afterwards. |
| **Auto-polish** | Auto zoom toward clicks and typing on spring easing; a smoothed, enlarged cursor that hides when idle; click ripples; optional keystroke overlay (shortcuts only by default, so passwords never show). |
| **Look** | Backdrops (gradients, built-in wallpapers, a blurred copy of the recording, solid colours), padding, corner radius, shadow, inset; 16:9, 9:16, 1:1 and 4:5. |
| **Edit** | Timeline with trim, cut, speed-up and zoom segments; undo/redo; autosave. |
| **Captions** | Optional on-device speech-to-text (Whisper, downloaded once and checksum-verified, sized to your RAM, GPU where available). |
| **Export** | MP4 (H.264, plus HEVC where the hardware has it) and GIF, with web/social presets, hardware encoding, progress and cancel. |
| **Native** | Rust + [Rune](https://github.com/anomalyco/rune) (GPU UI, no Electron): tray/menu-bar, global shortcut (⇧⌘2 / Ctrl+Shift+2), native file dialogs and notifications, dark/light, high-DPI, keyboard and screen-reader accessible. |
| **Private** | Everything runs on your computer. No account, no telemetry. See [PRIVACY.md](PRIVACY.md). |
| **Licensing** | 14-day full trial; afterwards recording and editing keep working and exports carry a small watermark until you activate a license. $59 launch / $89 regular, one-time. Keys verify offline. |

## Repository

| Path | What |
|---|---|
| `app/` | The desktop app (Rune UI): screens, state, recording control, licensing UI, updater, tests |
| `crates/model` | Project/recording data model and on-disk format |
| `crates/effects` | Springs, auto-zoom planner, camera, cursor smoothing, ripples, keystroke chips (pure math) |
| `crates/render` | GPU compositor (wgpu): the same code draws the preview and the export |
| `crates/media` | FFmpeg (LGPL, dynamically linked) wrappers: MP4 writer, decoder, audio, GIF |
| `crates/capture` | Screen/audio/camera/input capture per OS and the `Recorder` |
| `crates/pipeline` | Synced decoding, audio mixer, preview thread, playback, export |
| `crates/captions` | On-device Whisper captions and model downloads |
| `crates/licensing` | License keys (Ed25519), trial clock, signed update manifests |
| `service/` | Checkout + license service (Stripe PaymentIntents, webhooks, key issuing; Cloudflare Workers compatible). See [PAYMENTS.md](PAYMENTS.md) |
| `site/` | Marketing site (Astro), published to the public `dollyscope-site` repo |
| `scripts/` | FFmpeg builds, packaging, release, site publishing, demo media |
| `packaging/` | Installer definitions, icons, desktop files |

Architecture: [ARCHITECTURE.md](ARCHITECTURE.md). Releasing: [RELEASE.md](RELEASE.md). Payments: [PAYMENTS.md](PAYMENTS.md).

## Build from source

Rust 1.99.1 is pinned in `rust-toolchain.toml`. The app links a minimal **LGPL-only** FFmpeg that
you build once per platform:

```sh
# macOS (Xcode command line tools; `brew install nasm` for the Intel half of a universal build)
scripts/ffmpeg/build-ffmpeg.sh macos-universal      # or macos-arm64 / macos-x86_64
ln -sfn macos-universal third_party/ffmpeg/current

# Linux (Ubuntu/Debian packages; see .github/workflows/ci.yml for the full list)
sudo apt install nasm pkg-config cmake clang libclang-dev libva-dev libdrm-dev libasound2-dev \
  libpipewire-0.3-dev libspa-0.2-dev libfontconfig-dev libxkbcommon-dev
scripts/ffmpeg/build-ffmpeg.sh linux-x86_64 && ln -sfn linux-x86_64 third_party/ffmpeg/current
# On distros with PipeWire older than 1.0 (e.g. Ubuntu 22.04): newer headers, same system library
scripts/linux/pipewire-headers.sh && export PKG_CONFIG_PATH=$PWD/third_party/pipewire/lib/pkgconfig:$PKG_CONFIG_PATH

# Windows: cross-build FFmpeg on Linux or WSL (mingw-w64), copy it to third_party\ffmpeg\current
scripts/ffmpeg/build-ffmpeg.sh windows-x86_64
```

Then:

```sh
cargo run -p dollyscope-app            # or: rune dev --manifest-path app/Cargo.toml
cargo test --workspace                 # unit, integration and headless UI tests
rune check && rune doctor --manifest-path app/Cargo.toml
```

Headless renders of any screen (debug builds, or release with `--features tooling`):

```sh
cargo run -p dollyscope-app -- --snap /tmp/editor.png --scene editor --size 1320x860 --settle
```

Scenes: `onboarding`, `onboarding-permissions`, `onboarding-trial`, `home`, `trial-expired`,
`settings-license`, `license-dialog`, `toast`, `editor`, `editor-frame`, `editor-cursor`,
`editor-zoom`, `editor-captions`, `export`. The headless UI tests write PNGs of every screen to
`target/ui-snapshots/`.

Other useful entry points:

- `DOLLYSCOPE_HOME=/some/dir` keeps settings, license and library in that folder (never touches the system keychain).
- `DOLLYSCOPE_AUTOPILOT="record=5,export=/tmp/out.mp4"` records 5 s of the main display (mic off) and exports it.
- `dollyscope --self-test <report>` loads the bundled libraries, probes encoders and the GPU, and exits.

Packages: `scripts/package/macos.sh [--universal]`, `scripts/package/windows.sh` (Git Bash),
`scripts/package/linux.sh`; `scripts/package/smoke-test.sh` installs each into a temp folder and runs
the self-test. The service: `cd service && npm test`. The site: `cd site && npm run dev` (port 4100).

## Licenses

Dollyscope itself is proprietary (see [EULA.md](EULA.md), a draft pending review). It ships
open-source components under their own licenses, listed in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), including FFmpeg under the LGPL 2.1 (with the
build configuration and source offer).
