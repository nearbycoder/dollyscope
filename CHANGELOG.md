# Changelog

All notable changes to Dollyscope. Versions follow semantic versioning; every 1.x release is included with a license. The website’s changelog page is generated from `site/src/data/changelog.json`, which mirrors this file.

## 1.0.0-beta.1 — 2026-12-01

**First public beta.** The first pre-release of Dollyscope for Windows, macOS and Linux. Installers are not code-signed yet; see the download page for how to open them.

### Recording

- Record the full screen, a single window or a region, at 30 or 60 fps and up to 4K.
- Microphone and system audio.
- Webcam overlay, circle or rounded, draggable anywhere in the frame.
- Cursor, clicks and keystrokes are recorded as separate tracks, so every effect stays editable after you stop recording.

### Automatic effects

- Auto-zoom toward clicks and typing with spring easing: a calm push-in that follows the action and eases back out.
- Cursor smoothing, cursor size, hide the cursor when idle, and click ripples.
- Optional keystroke overlay. Shortcuts only by default; plain typing is never shown unless you turn it on.
- On Wayland desktops that hide clicks from apps, auto-zoom follows the pointer and what changes on screen.

### Editor

- Timeline with trim, cut, speed-up and manual zoom segments.
- Layout: padding, background (gradients, built-in wallpapers, blur, solid colour or your own image), corner radius, shadow and inset.
- Aspect presets: 16:9, 9:16, 1:1 and 4:5.
- Optional captions from on-device speech-to-text. Whisper models download once, are checksum-verified, and run on your GPU where possible.

### Export

- MP4 (H.264, plus HEVC where available) and GIF.
- Web and social presets.
- Hardware encoding, with progress and cancel.
- On computers without a hardware H.264 encoder, Dollyscope records with a built-in fallback and can download Cisco's free OpenH264 codec (only if you agree) for MP4 export.

### App

- Native app built in Rust (no Electron): small download, fast startup.
- Lives in the tray or menu bar. Dark and light mode.
- No account, no telemetry, works offline. The update check is optional and can be turned off.
- 14-day full-featured trial. After the trial, recording and editing keep working; exports carry a small watermark until you activate a license.
- Updates download inside the app and are checked against the signed release manifest (Ed25519 signature and SHA-256) before they open.
- Opening a .dollyscope project from Finder, Explorer or your file manager opens it in the editor.
- Keyboard friendly: every control is reachable with Tab, Space and Return activate buttons, and every control has a screen-reader label.
