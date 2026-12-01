# Building Dollyscope from Source

This guide covers everything needed to build, run, test, and package Dollyscope locally on **macOS**, **Windows**, and **Linux**. Every build and test command below matches what [`.github/workflows/ci.yml`](../.github/workflows/ci.yml) runs on clean GitHub-hosted runners.

---

## Prerequisites (all platforms)

### 1. Rust toolchain

Dollyscope pins Rust **`1.99.1`** (edition `2024`, components `clippy` and `rustfmt`) in [`rust-toolchain.toml`](../rust-toolchain.toml).

Install [`rustup`](https://rustup.rs/) if you don't have it, then let `rustup` install the exact pinned toolchain automatically when entering the repo, or run:

```bash
rustup toolchain install 1.99.1 --component clippy --component rustfmt
```

Verify:

```bash
rustc --version   # rustc 1.99.1 (...)
cargo --version   # cargo 1.99.1 (...)
```

### 2. Rune UI framework & optional Rune CLI

Dollyscope's UI is built on [Rune](https://github.com/anomalyco/rune), pinned in [`Cargo.toml`](../Cargo.toml) to commit **`12223125fde3e2bc0b7ea8a5a0eb8bbe8f78bd40`**. Cargo fetches Rune automatically during `cargo build` — you do **not** need the `rune` CLI to build, run, or test Dollyscope.

If you want `rune dev` (hot reload) and `rune doctor`:

```bash
cargo install --git https://github.com/anomalyco/rune --rev 12223125fde3e2bc0b7ea8a5a0eb8bbe8f78bd40 rune-cli --locked
```

### 3. Optional: Node.js (for release manifests, demo generation, and website)

Needed only if you run `scripts/release/manifest.mjs`, `scripts/demo/make-demo.sh`, `scripts/docs/social-preview.mjs`, or work on `site/`. Requires **Node.js 22+**.

---

## Platform setup

### macOS

Requires **macOS 13 (Ventura) or newer** (Apple Silicon or Intel).

1. Install the Xcode Command Line Tools:
   ```bash
   xcode-select --install
   ```
2. Install build tools for compiling LGPL FFmpeg and `whisper.cpp` (via [Homebrew](https://brew.sh/)):
   ```bash
   brew install nasm cmake pkg-config
   ```
3. Optional — if you want to build a **universal** (`arm64` + `x86_64`) macOS binary or DMG:
   ```bash
   rustup target add aarch64-apple-darwin x86_64-apple-darwin
   ```
4. Optional — if you want `scripts/docs/screenshots.sh` to compress PNGs:
   ```bash
   brew install pngquant oxipng
   ```

### Windows

Requires **Windows 10 (version 2004 / build 19041+) or Windows 11 (x64)**.

1. Install **Visual Studio Build Tools 2022** (or Visual Studio 2022) with the **Desktop development with C++** workload, making sure these components are selected:
   - `MSVC v143 - VS 2022 C++ x64/x86 build tools`
   - `Windows 11 SDK` (10.0.22621.0 or newer; Windows 10 SDK 10.0.19041+ also works)
   - `C++ CMake tools for Windows` (or standalone CMake)
2. Install **LLVM/Clang** (needed by `bindgen` for `ffmpeg-sys-next` and `whisper-rs-sys`), **CMake**, **Git Bash** (for running the `.sh` helper scripts), and optionally **NSIS** + **7-Zip** (for building the Windows installer and portable ZIP):
   ```powershell
   winget install -e --id Microsoft.VisualStudio.2022.BuildTools
   winget install -e --id LLVM.LLVM
   winget install -e --id Kitware.CMake
   winget install -e --id Git.Git
   winget install -e --id NSIS.NSIS
   winget install -e --id 7zip.7zip
   ```
3. Ensure `LIBCLANG_PATH` points to LLVM's `bin` directory:
   ```powershell
   $env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
   ```
4. **Windows FFmpeg:** `scripts/ffmpeg/build-ffmpeg.sh windows-x86_64` cross-compiles LGPL FFmpeg from Linux/WSL using `mingw-w64` (the same way CI does). In **WSL2 (Ubuntu)** from your checkout directory:
   ```bash
   sudo apt-get update
   sudo apt-get install -y --no-install-recommends mingw-w64 nasm pkg-config make
   scripts/ffmpeg/build-ffmpeg.sh windows-x86_64
   ```
   Then point `FFMPEG_DIR` at `third_party/ffmpeg/windows-x86_64` and put its `bin` folder on `PATH`:
   ```powershell
   $env:FFMPEG_DIR = "$PWD\third_party\ffmpeg\windows-x86_64"
   $env:PATH = "$PWD\third_party\ffmpeg\windows-x86_64\bin;$env:PATH"
   ```

### Linux

Requires an x86_64 Linux distribution with PipeWire (for Wayland capture and system audio) and/or X11, plus a Vulkan GPU driver (or Mesa's software `llvmpipe` Vulkan driver for headless/VM use).

Install system development packages:

**Debian / Ubuntu (`apt`):**

```bash
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  build-essential curl git nasm pkg-config make cmake clang libclang-dev patchelf dpkg-dev file \
  libva-dev libdrm-dev libasound2-dev libpipewire-0.3-dev libspa-0.2-dev libfontconfig-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-dev libxcursor-dev libxrandr-dev libxi-dev \
  libvulkan1 mesa-vulkan-drivers
```

**Fedora (`dnf`):**

```bash
sudo dnf install -y \
  gcc gcc-c++ curl git nasm pkgconf-pkg-config make cmake clang clang-devel patchelf file \
  libva-devel libdrm-devel alsa-lib-devel pipewire-devel fontconfig-devel \
  wayland-devel libxkbcommon-devel libxkbcommon-x11-devel libX11-devel libXcursor-devel libXrandr-devel libXi-devel \
  vulkan-loader mesa-vulkan-drivers
```

**Arch Linux (`pacman`):**

```bash
sudo pacman -S --needed \
  base-devel curl git nasm pkgconf make cmake clang patchelf file \
  libva libdrm alsa-lib pipewire fontconfig \
  wayland libxkbcommon libxkbcommon-x11 libx11 libxcursor libxrandr libxi \
  vulkan-icd-loader mesa
```

**Ubuntu 22.04 / older PipeWire headers (`< 1.0`):**
The Rust `pipewire`/`libspa` crates require PipeWire 1.x headers. If your distro ships PipeWire `0.3.x` headers (such as Ubuntu 22.04), run the helper script CI uses — it downloads verified PipeWire `1.2.7` headers while still linking your system's `libpipewire-0.3`:

```bash
scripts/linux/pipewire-headers.sh
export PKG_CONFIG_PATH="$PWD/third_party/pipewire/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
```

---

## Getting the code and building FFmpeg

Dollyscope has **no Git submodules**. Clone the repository:

```bash
git clone https://github.com/nearbycoder/dollyscope.git
cd dollyscope
```

### Build the bundled LGPL FFmpeg

Dollyscope links dynamically against a minimal, LGPL-2.1+ FFmpeg `9.0.3` (`--disable-gpl --disable-nonfree`) built by [`scripts/ffmpeg/build-ffmpeg.sh`](../scripts/ffmpeg/build-ffmpeg.sh):

**macOS (host architecture — fast):**

```bash
scripts/ffmpeg/build-ffmpeg.sh macos-arm64          # or macos-x86_64 on Intel Macs
ln -sfn macos-arm64 third_party/ffmpeg/current
```

**macOS (universal arm64 + x86_64 — for universal DMG packaging):**

```bash
scripts/ffmpeg/build-ffmpeg.sh macos-universal
ln -sfn macos-universal third_party/ffmpeg/current
```

**Linux (x86_64):**

```bash
scripts/ffmpeg/build-ffmpeg.sh linux-x86_64
ln -sfn linux-x86_64 third_party/ffmpeg/current
export FFMPEG_DIR="$PWD/third_party/ffmpeg/linux-x86_64"
export PKG_CONFIG_PATH="$FFMPEG_DIR/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
```

> **Note:** On macOS, `app/build.rs` automatically finds `third_party/ffmpeg/current` if `FFMPEG_DIR` is not set. On Linux and Windows, export `FFMPEG_DIR` (and `PKG_CONFIG_PATH` on Linux) pointing to your FFmpeg prefix.

### Whisper speech-to-text models (optional, fetched on demand)

Caption models are **not** needed to build or test Dollyscope. When you generate captions inside the app, Dollyscope downloads the right model for your RAM from `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/` into `<data>/models/` and verifies its SHA-256 digest:

| Model | File | Size | SHA-256 |
| --- | --- | --- | --- |
| Base | `ggml-base-q5_1.bin` | 57 MB | `422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898` |
| Small | `ggml-small-q5_1.bin` | 181 MB | `ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb` |
| Large v3 Turbo | `ggml-large-v3-turbo-q5_0.bin` | 547 MB | `394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2` |

To pre-fetch a model manually (for offline machines):

```bash
mkdir -p "$HOME/Library/Application Support/Dollyscope/models" # adjust per OS below
curl -fL -o ggml-small-q5_1.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin
shasum -a 256 ggml-small-q5_1.bin
```

---

## Building

### Debug build (fast, includes Rune headless `--snap` tooling)

```bash
cargo build --locked -p dollyscope-app
```

### Release build (optimized, thin LTO, stripped symbols)

```bash
cargo build --release --locked -p dollyscope-app
```

### GPU backend options

- **Compositor (`crates/render` via `wgpu`):** Automatically selects **Metal** on macOS, **Direct3D 12** on Windows, and **Vulkan** on Linux, falling back to a software adapter (WARP on Windows, Mesa `llvmpipe` on Linux) if no hardware GPU is available.
- **Whisper transcription (`crates/captions`):**
  - **macOS:** Metal GPU acceleration is enabled automatically by default (`crates/captions/Cargo.toml`).
  - **Windows / Linux:** Uses portable CPU execution by default (`-DGGML_NATIVE=OFF` in [`.cargo/config.toml`](../.cargo/config.toml)) so binaries run cleanly on all x86_64 CPUs without AVX2/AVX-512 crashes.
  - **Optional Vulkan / CUDA for Whisper:** If you have the Vulkan SDK or CUDA toolkit installed and want GPU-accelerated local Whisper builds, enable `whisper-rs`'s `vulkan` or `cuda` feature in `crates/captions/Cargo.toml` before building.
- **Linux X11-only build (no PipeWire):**
  ```bash
  cargo build --locked -p dollyscope-capture --no-default-features
  ```

### macOS universal build (`arm64` + `x86_64`)

Requires `third_party/ffmpeg/macos-universal` and both Rust targets installed:

```bash
export FFMPEG_DIR="$PWD/third_party/ffmpeg/macos-universal"
scripts/package/macos.sh --universal
```

---

## Running from source

### Start the app

```bash
cargo run -p dollyscope-app
```

Or with the Rune CLI hot-reload dev loop (if `rune-cli` is installed):

```bash
rune dev --manifest-path app/Cargo.toml
```

### Self-test (verify FFmpeg, encoders, GPU, and update key)

```bash
cargo run -p dollyscope-app -- --self-test
```

### Environment variables and debug flags

| Variable / flag | Purpose |
| --- | --- |
| `DOLLYSCOPE_HOME=<dir>` | Redirects `config/`, `data/`, and `Library/` to `<dir>` (useful for clean dev runs and tests without touching your real library). |
| `DOLLYSCOPE_LOG=1` | Raises stderr log verbosity from `WARN` to `INFO`. |
| `FFMPEG_DIR=<dir>` | Path to the LGPL FFmpeg prefix (`lib/`, `include/`). |
| `DOLLYSCOPE_SCENE_PROJECT=<path>` | Opens a specific `.dollyscope` bundle during `--snap` headless scene renders. |
| `DOLLYSCOPE_SCENE_TIME=<secs>` | Overrides playhead time (seconds) during `--snap` editor scenes. |
| `DOLLYSCOPE_AUTOPILOT=<spec>` | Scripted real-window smoke run, e.g. `record=5,export=/tmp/out.mp4` or `window=Fernwork,record=6,export=/tmp/demo.gif`. |
| `--self-test [out-file]` | Prints app version, FFmpeg version, working H.264/HEVC encoders, GPU adapter, and update key status, then exits. |
| `--snap <png> --scene <name> [--size WxH] [--theme dark\|light] [--scale 1\|2] [--chrome] [--settle]` | Headless screenshot renderer (debug builds). |
| `--check-update` | Checks GitHub Releases once, prints the verified result, and exits. |

### Where logs, config, data, and recordings live

Dollyscope logs warnings and errors to **stderr** (set `DOLLYSCOPE_LOG=1` for `INFO` logs; launch from a terminal to read them).

Default folders on each OS (when `DOLLYSCOPE_HOME` is not set):

| OS | Config (`settings.json`) | Data (Whisper models, OpenH264) | Default Library (`.dollyscope` recordings) |
| --- | --- | --- | --- |
| **macOS** | `~/Library/Application Support/Dollyscope/` | `~/Library/Application Support/Dollyscope/` | `~/Movies/Dollyscope/` |
| **Windows** | `%APPDATA%\Dollyscope\` | `%LOCALAPPDATA%\Dollyscope\` | `%USERPROFILE%\Videos\Dollyscope\` |
| **Linux** | `$XDG_CONFIG_HOME/Dollyscope/` (`~/.config/Dollyscope/`) | `$XDG_DATA_HOME/Dollyscope/` (`~/.local/share/Dollyscope/`) | `~/Videos/Dollyscope/` |

### Resetting to a clean first run

To test first-run onboarding without touching your personal library, run with an empty `DOLLYSCOPE_HOME`:

```bash
rm -rf /tmp/dollyscope-clean && DOLLYSCOPE_HOME=/tmp/dollyscope-clean cargo run -p dollyscope-app
```

To reset your regular installation's settings (keeping your recordings intact), delete `settings.json` inside the Config folder listed above.

---

## Testing

### Run the exact CI suite locally

Both developers and CI call the same shared script:

```bash
scripts/ci/test.sh
```

This runs:
1. `cargo fmt --all --check`
2. `cargo clippy --workspace --locked --all-targets -- -D warnings`
3. `cargo test --workspace --locked --no-fail-fast` (with `--test-threads=1` on Windows)

### Individual test suites

- **Unit & core logic tests:**
  ```bash
  cargo test --locked -p dollyscope-model -p dollyscope-effects -p dollyscope-updates
  ```
- **Render compositor GPU snapshot tests (`crates/render/tests/snapshots.rs`):**
  ```bash
  cargo test --locked -p dollyscope-render
  ```
- **Media encode/decode & export integration tests:**
  ```bash
  cargo test --locked -p dollyscope-media -p dollyscope-pipeline
  ```
- **Headless UI & accessibility tests (`app/src/tests.rs`):**
  ```bash
  cargo test --locked -p dollyscope-app
  ```
  Writes PNG renders of tested screens to `target/ui-snapshots/`.

### Rendering headless screens and updating documentation screenshots

- **Render the CI screen suite (`target/ci-snaps/`):**
  ```bash
  scripts/ci/render-screens.sh
  ```
- **Regenerate all documentation and website screenshots (`docs/images/` and `site/public/images/`):**
  ```bash
  scripts/docs/screenshots.sh
  ```
- **Regenerate the Fernwork demo project and website clips (requires `cd site && npm ci`):**
  ```bash
  scripts/demo/make-demo.sh
  ```
- **Check Markdown links and anchors (matches CI's `docs-links` job):**
  ```bash
  lychee --config .lychee.toml '**/*.md'
  ```

---

## Packaging locally

Each platform script builds the release binary, bundles the LGPL FFmpeg shared libraries and license notices, creates the installer in `dist/`, and writes a `.sha256` checksum file.

### macOS (`.app` + `.dmg`)

```bash
# Host architecture (fast):
scripts/package/macos.sh

# Universal arm64 + x86_64 (requires third_party/ffmpeg/macos-universal):
FFMPEG_DIR="$PWD/third_party/ffmpeg/macos-universal" scripts/package/macos.sh --universal

# Smoke-test the DMG (mounts read-only and runs --self-test):
scripts/package/smoke-test.sh
```

**Where signing plugs in:** set `MACOS_SIGN_IDENTITY` (e.g. `"Developer ID Application: Name (TEAMID)"`) to sign with hardened runtime + timestamp instead of ad-hoc signing. Add `MACOS_NOTARY_PROFILE` or `MACOS_NOTARY_KEY` + `MACOS_NOTARY_KEY_ID` + `MACOS_NOTARY_ISSUER` to notarize and staple automatically.

### Windows (NSIS installer `.exe` + portable `.zip`)

Run from Git Bash with `FFMPEG_DIR`, `LIBCLANG_PATH`, `makensis`, and `7z` on `PATH`:

```bash
scripts/package/windows.sh
scripts/package/smoke-test.sh
```

Outputs `dist/Dollyscope-windows-x64-setup.exe` and `dist/Dollyscope-windows-x64-portable.zip`.

**Where signing plugs in:** set `WINDOWS_SIGN_PFX` (path to `.pfx`) and `WINDOWS_SIGN_PASSWORD` (requires Windows SDK `signtool.exe`) to Authenticode-sign both `dollyscope.exe` and the NSIS installer.

### Linux (`.AppImage` + `.deb`)

```bash
scripts/package/linux.sh
scripts/package/smoke-test.sh
```

Outputs `dist/Dollyscope-linux-x86_64.AppImage` and `dist/dollyscope-linux-amd64.deb`.

---

## Build troubleshooting

These are real issues encountered while building Dollyscope across macOS, Windows, and Linux, along with their exact fixes:

1. **Ubuntu 22.04 `pipewire-sys` fails to compile (`PW_KEY_*` or SPA constants missing):**
   Ubuntu 22.04 ships PipeWire `0.3.48` headers, which are older than what `pipewire-rs` expects. Run `scripts/linux/pipewire-headers.sh` and prepend `$PWD/third_party/pipewire/lib/pkgconfig` to `PKG_CONFIG_PATH`. The binary still links against Ubuntu 22.04's system `libpipewire-0.3` for maximum distro compatibility.
2. **macOS universal FFmpeg build fails with `nasm/yasm not found`:**
   The `x86_64` slice of `scripts/ffmpeg/build-ffmpeg.sh macos-universal` requires `nasm` even on an Apple Silicon Mac. Install it with `brew install nasm`.
3. **Windows `ffmpeg-sys-next` or `whisper-rs-sys` fails with `Unable to find libclang`:**
   Install LLVM (`winget install LLVM.LLVM`) and set `LIBCLANG_PATH=C:\Program Files\LLVM\bin`.
4. **Windows UI tests hang when run in parallel on software D3D12 (WARP):**
   On VMs or software D3D12 runners without a hardware GPU, two concurrent Media Foundation + D3D12 UI tests can deadlock. Run with `--test-threads=1` (handled automatically by `scripts/ci/test.sh`).
5. **Packaged macOS binary refuses to start with `Library not loaded: @rpath/libavcodec...`:**
   Ensure `third_party/ffmpeg/current` was built by `scripts/ffmpeg/build-ffmpeg.sh` (which sets `--install-name-dir=@rpath`) rather than linking Homebrew's `/opt/homebrew/lib` FFmpeg directly. `scripts/package/macos.sh` rejects binaries that link `/opt/` or `/usr/local/` libraries.
6. **`whisper.cpp` crashes with `SIGILL` on older CPUs:**
   Ensure [`.cargo/config.toml`](../.cargo/config.toml) is respected (`GGML_NATIVE = "OFF"`, `GGML_AVX2 = "OFF"`, `GGML_AVX512 = "OFF"`). Clearing `target/` and rebuilding fixes stale CMake caches from `whisper-rs-sys`.
7. **macOS bash 3.2 `unbound variable` error when running shell scripts:**
   Keep the repository's scripts (`scripts/ci/test.sh`, `scripts/docs/screenshots.sh`) unmodified — they guard empty arrays with `${arr[@]+"${arr[@]}"}` for compatibility with macOS's default `/bin/bash`.
