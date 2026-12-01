# Contributing to Dollyscope

Thank you for your interest in contributing to Dollyscope! Dollyscope is free and open source under the [MIT License](LICENSE), and contributions of bug reports, documentation improvements, and code are welcome.

## Development setup

See [docs/BUILDING.md](docs/BUILDING.md) for the complete prerequisites, FFmpeg build, and run commands for macOS, Windows, and Linux.

In short:

```bash
git clone https://github.com/nearbycoder/dollyscope.git
cd dollyscope
scripts/ffmpeg/build-ffmpeg.sh macos-arm64 # or linux-x86_64 / macos-universal
ln -s macos-arm64 third_party/ffmpeg/current
cargo run -p dollyscope-app
```

## Code style, formatting, and lints

Dollyscope enforces strict formatting and lints in CI. Before opening a pull request, run the exact same check script CI runs:

```bash
scripts/ci/test.sh
```

That runs:

1. `cargo fmt --all --check` (run `cargo fmt --all` to format)
2. `cargo clippy --workspace --locked --all-targets -- -D warnings`
3. `cargo test --workspace --locked --no-fail-fast`

If you edit documentation or add screenshots, also verify Markdown links and anchors (CI runs `lychee --config .lychee.toml '**/*.md'`).

## Project layout

- `app/` — desktop UI (built on [Rune](https://github.com/anomalyco/rune)), settings, library, recording orchestration, and updater.
- `crates/model` — serializable project, timeline, input log, and settings schemas.
- `crates/effects` — auto-zoom detection, critically damped spring camera, cursor smoothing, and timeline mapping.
- `crates/render` — `wgpu` GPU compositor shared identically between editor preview and export.
- `crates/media` — LGPL FFmpeg wrapper (VideoToolbox, Media Foundation, NVENC, AMF, VA-API, MJPEG fallback), GIF writer, and optional Cisco OpenH264 loader.
- `crates/capture` — macOS (`ScreenCaptureKit`), Windows (`Windows.Graphics.Capture`), Linux (`PipeWire` / `xdg-desktop-portal` + `X11` fallback), audio, and webcam backends.
- `crates/captions` — on-device Whisper speech-to-text model downloader and runner.
- `crates/pipeline` — real-time preview renderer and multi-track export pipeline.
- `crates/updates` — semantic versioning and Ed25519-signed release manifest verification.

See [ARCHITECTURE.md](ARCHITECTURE.md) for the full component diagram and threading model.

## Adding a UI test or screenshot

### Headless UI tests

Headless UI tests live in [app/src/tests.rs](app/src/tests.rs) and drive the real Rune runtime with scripted keyboard/pointer input, asserting on element keys and the AccessKit accessibility tree.

To add a test:

1. Create a harness via `harness(|root| { ... })` with an isolated temporary `Paths::under(root)`.
2. Drive interactions with `h.click_key(...)`, `h.press_key(...)`, `h.settle()`, and inspect `h.a11y_tree()` or `h.snap("my-test.png")`.
3. Run `cargo test -p dollyscope-app` and inspect any PNG written to `target/ui-snapshots/`.

### Documentation & CI screenshots

Named headless scenes live in `SCENES` inside [app/src/main.rs](app/src/main.rs).

- To capture a single scene during development:
  ```bash
  DOLLYSCOPE_HOME=/tmp/Dollyscope cargo run -p dollyscope-app -- \
    --snap /tmp/preview.png --scene editor --size 1320x860 --theme dark --scale 2 --settle
  ```
- To verify macOS traffic-light clearance headlessly:
  ```bash
  DOLLYSCOPE_HOME=/tmp/Dollyscope cargo run -p dollyscope-app -- \
    --snap /tmp/chrome.png --scene editor --size 1320x860 --theme dark --chrome --settle
  ```
- To regenerate all documentation and website screenshots from fictional sample data:
  ```bash
  scripts/docs/screenshots.sh
  ```
- To render the full CI screen set locally:
  ```bash
  scripts/ci/render-screens.sh
  ```

Keep all screenshots under `docs/images/` using fictional data only, in both `-dark.png` and `-light.png` variants, optimized to roughly 300 KB or less.

## Pull request guidelines

- Keep pull requests focused on one bug fix or feature.
- Include tests for behavior changes and screenshots (dark + light) for visual changes.
- Confirm `scripts/ci/test.sh` passes before requesting review.
- Do not introduce proprietary code, GPL-licensed FFmpeg flags, telemetry, or non-optional network calls.
- All participants must follow the [Code of Conduct](CODE_OF_CONDUCT.md).
