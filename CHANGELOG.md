# Changelog

All notable changes to Dollyscope. Versions follow semantic versioning. The website's changelog page is generated from `site/src/data/changelog.json`, which mirrors this file.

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
