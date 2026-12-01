# Dollyscope User Guide

Dollyscope records your screen, audio, webcam, cursor, clicks, and keyboard shortcuts as separate tracks so every visual effect — zoom, cursor smoothing, backdrops, webcam placement, trim, cuts, speed-ups, and captions — stays completely editable after you stop recording.

---

## Table of contents

- [1. First run and permissions](#1-first-run-and-permissions)
- [2. Home screen and library](#2-home-screen-and-library)
- [3. Recording and the floating HUD](#3-recording-and-the-floating-hud)
- [4. The editor, timeline, and auto-zoom](#4-the-editor-timeline-and-auto-zoom)
- [5. Inspector panels](#5-inspector-panels)
- [6. Exporting video and GIFs](#6-exporting-video-and-gifs)
- [7. Settings reference](#7-settings-reference)
- [8. Keyboard shortcuts](#8-keyboard-shortcuts)
- [9. Bundled FFmpeg and optional OpenH264](#9-bundled-ffmpeg-and-optional-openh264)
- [10. File formats, storage, backup, and moving recordings](#10-file-formats-storage-backup-and-moving-recordings)
- [11. Updates](#11-updates)
- [12. Uninstalling cleanly](#12-uninstalling-cleanly)

---

## 1. First run and permissions

When you launch Dollyscope for the first time, a short three-step setup guide introduces the workspace and checks your operating system's recording permissions.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/onboarding-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/onboarding-light.png">
  <img alt="Dollyscope welcome onboarding screen showing the tagline Hit record. We'll direct." src="images/onboarding-dark.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/onboarding-permissions-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/onboarding-permissions-light.png">
  <img alt="Dollyscope permissions onboarding screen listing Screen Recording, Input Monitoring, and Microphone status" src="images/onboarding-permissions-dark.png">
</picture>

### Permissions on each operating system

- **macOS:**
  - **Screen & System Audio Recording (required):** Needed by Apple's `ScreenCaptureKit` to capture displays, windows, and system audio. Grant in **System Settings → Privacy & Security → Screen & System Audio Recording**, then quit and reopen Dollyscope.
  - **Input Monitoring (optional, recommended):** Lets Dollyscope read exact click positions and keyboard shortcuts for click ripples, keystroke chips, and auto-zoom. Without it, Dollyscope still infers clicks from pointer pauses and on-screen changes. Grant in **System Settings → Privacy & Security → Input Monitoring**.
  - **Microphone (optional):** Requested when recording voiceover audio.
  - **Camera (optional):** Requested only when you toggle **Camera** on for a webcam bubble.
- **Windows:**
  - Uses `Windows.Graphics.Capture` (WGC) and WASAPI loopback — no screen recording permission dialog is needed.
  - On **Windows 11**, Dollyscope requests borderless capture (`IsBorderRequired = false`) so the OS yellow capture border does not appear around the recorded window or display. On **Windows 10 (pre-2104)** or when borderless capture is restricted by policy, Windows draws a thin yellow border around the captured target (the border is not included inside the exported video when cropping or window-capturing cleanly). Dollyscope's own floating HUD is excluded from capture via `WDA_EXCLUDEFROMCAPTURE`.
  - **Microphone** and **Camera** respect **Settings → Privacy & security → Microphone / Camera → Let desktop apps access…**.
- **Linux:**
  - **Wayland (`xdg-desktop-portal` + PipeWire):** When you start a recording, your desktop's ScreenCast portal dialog asks which monitor or window to share. Dollyscope passes `PersistMode` and keeps a restore token in memory for the current session so subsequent recordings skip the picker when your portal supports it (`xdg-desktop-portal-gnome`, `xdg-desktop-portal-kde`, `xdg-desktop-portal-wlr`, or `xdg-desktop-portal-hyprland`).
  - **Wayland click inference:** Because Wayland intentionally prevents applications from observing global clicks or keystrokes, Dollyscope reads cursor coordinates from PipeWire's cursor metadata and automatically infers clicks whenever the pointer rests (< 1% of the screen diagonal over 0.35 s) while pixels change nearby.
  - **X11 fallback:** On X11 sessions (when `WAYLAND_DISPLAY` is not set), Dollyscope captures directly with MIT-SHM (falling back to `GetImage`), reads cursor shapes with `XFixes`, and logs clicks and shortcuts directly without a portal dialog.
  - **GNOME tray icon:** GNOME hides tray icons by default. Install the **AppIndicator and KStatusNotifierItem Support** GNOME Shell extension (`gnome-shell-extension-appindicator`) to show Dollyscope in the top bar; Dollyscope still opens normally from your app launcher without it.

---

## 2. Home screen and library

The Home screen pairs the **New recording** sidebar on the left with your **Recordings** library on the right.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/home-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/home-light.png">
  <img alt="Dollyscope Home screen showing the New recording controls on the left and a saved recording card in the library on the right" src="images/home-dark.png">
</picture>

- **Capture target:** Choose **Display** (full monitor), **Window** (single application window), or **Area** (drag a custom rectangle after pressing Record). On multi-monitor setups, a Display picker appears automatically.
- **Audio & Camera toggles:** Turn **Microphone**, **System audio**, **Camera** (webcam bubble), and **Show all typing** on or off before recording. **Show all typing** defaults to off so passwords stay private and only shortcuts/special keys are recorded.
- **Frame rate & Max resolution:** Choose `30 fps` or `60 fps` and cap recording resolution at `1080p`, `1440p`, or `4K`.
- **Library cards:** Click any recording card to open it in the editor. Use the trash icon on a card to move it to the OS trash/delete after confirmation, or click **Show in Folder** to reveal your library directory in Finder, Explorer, or your file manager.

---

## 3. Recording and the floating HUD

Click **Record** (or press the global shortcut **`⇧⌘2`** on macOS / **`Ctrl+Shift+2`** on Windows and Linux). After the optional countdown, Dollyscope hides its main window and displays a compact floating HUD bar that is automatically excluded from the captured video.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/hud-recording-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/hud-recording-light.png">
  <img alt="Dollyscope floating recording HUD showing elapsed time, live audio meter, Pause, Restart, and Stop buttons" src="images/hud-recording-dark.png">
</picture>

- **Elapsed timer & mic meter:** Confirms recording is active and shows live microphone input level.
- **Pause / Resume:** Pauses capture without creating a jump cut (paused gaps are skipped cleanly in the timeline).
- **Restart:** Discards the current take and immediately starts a fresh countdown with the same settings.
- **Stop:** Finishes encoding, writes `input.json`, runs auto-zoom detection, saves the `.dollyscope` project to your library, and opens it directly in the Editor.

You can also start or stop recording at any time from the **menu bar / system tray icon** or via the global shortcut.

---

## 4. The editor, timeline, and auto-zoom

Every recording opens in the non-destructive Editor. The preview stage uses the exact same `wgpu` GPU compositor as final export, so every backdrop, shadow, cursor, zoom, and caption renders identically while scrubbing.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/editor-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/editor-light.png">
  <img alt="Dollyscope Editor showing the Fernwork demo recording on a dark cinema backdrop with the Background inspector and timeline below" src="images/editor-dark.png">
</picture>

### How auto-zoom works

When a recording finishes (or whenever you click **Re-detect** in the Zoom panel), Dollyscope analyzes `input.json`:

1. **Activity collection:** Collects every recorded mouse click, every typing burst (anchored to the on-screen pixel change region detected every 150 ms by `ActivityAnalyzer`, falling back to the last click or pointer position), and — on Wayland or macOS without Input Monitoring — inferred clicks where the pointer pauses (< 1% of the screen diagonal over 0.35 s) next to on-screen changes.
2. **Burst grouping:** Actions within **2.4 seconds** and **42% of the screen diagonal** stay inside one zoom segment. Actions farther apart start a pan to the new focus area.
3. **Hold and merge:** Each zoom segment holds for **1.6 seconds** after the last click or keystroke, ignores noise within **0.25 seconds** of the start/end of the recording, and merges segments closer than **1.0 second** so the camera pans calmly instead of bouncing out and back in.
4. **Spring camera physics:** At playback and export time, Dollyscope simulates log-space zoom and camera center at **120 Hz** with critically damped springs (**Slow**, **Medium**, or **Fast**). Because the simulation is deterministic, scrubbing to any timestamp matches the exported frame exactly.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/editor-zoom-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/editor-zoom-light.png">
  <img alt="Dollyscope Editor zoomed 1.8x onto the Fernwork New task dialog with the Zoom inspector and selected timeline zoom bar" src="images/editor-zoom-dark.png">
</picture>

### Editing on the timeline

- **Scrubbing:** Click or drag anywhere along the time ruler to move the red playhead. Amber tick marks on the main video track show where recorded clicks occurred.
- **Trimming:** Drag the amber left or right end-caps of the video track inward to trim the start or end of your recording non-destructively.
- **Zoom segments (`Z` or `+ Zoom`):**
  - Click any amber zoom bar on the zoom lane to select it and edit its **Depth** (`1.2×–3.0×`), **Focus** (**Follow action** tracks the pointer and clicks; **Center** holds a fixed spot), or **Delete zoom**.
  - Drag the body of a zoom segment horizontally to move it, or drag its left/right edges to change its start and end times.
  - Press **`Z`** (or click **Zoom** / **+ Add zoom**) to insert a 2-second manual zoom at the playhead. Manual zooms are preserved even if you toggle Auto-zoom or click **Re-detect**.
- **Cuts (`C` or `Cut`):** Adds a cut region on the video track to remove mistakes or pauses from the middle of a recording. Select a cut and press `Backspace`/`Delete` to restore it.
- **Speed-up (`S` or `Speed up`):** Adds a 2× speed range for repetitive waits or long typing sections.
- **Undo / Redo:** Up to 200 undo steps (`⌘Z` / `Ctrl+Z` and `⇧⌘Z` / `Ctrl+Shift+Z`). Continuous slider drags coalesce into a single undo step. Edits auto-save to `project.json` after 0.8 s of idle time.

---

## 5. Inspector panels

Click the vertical icon rail next to the preview to switch between the seven inspector tabs:

| Tab | Controls |
| --- | --- |
| **Background** | 12 built-in cinema backdrops (Nightfall, Tungsten, Cobalt, Noir, and more), 6 multi-stop gradients, 8 solid swatches, **Blurred recording** (uses your own screen softly blurred behind the frame), or **Choose image…** (custom PNG/JPEG). |
| **Frame** | Canvas aspect ratio (**Auto**, **16:9**, **9:16**, **1:1**, **4:5**), outer **Padding**, **Corner radius**, **Shadow**, and inner **Inset** frame border. |
| **Cursor** | **Show cursor**, **Size** (`1.0×–3.5×`), **Smoothing** (`0%–100%`), **Hide when still**, **Click ripples**, and **Crisp cursors** (redraws standard arrow, hand, and I-beam cursors as sharp vectors at any enlargement). |
| **Zoom** | **Auto zoom** toggle, **Default depth**, **Camera speed** (`Slow`, `Medium`, `Fast`), **+ Add zoom**, **Re-detect**, plus per-segment **Depth**, **Focus**, and **Delete zoom** when a zoom bar is selected. |
| **Camera** | **Show camera**, **Shape** (`Circle` or `Rounded`), **Size**, **Position** (drag the bubble directly in the preview stage or snap to Top left / Top right / Bottom left / Bottom right), and **Mirror**. |
| **Overlays & Captions** | **Show keystrokes** (renders subtle shortcut chips) and **On-device captions** (generates word-timed subtitles locally with Whisper, lets you edit caption text, toggle visibility, and position subtitles). |
| **Audio** | Independent volume and mute controls for **Microphone** and **System audio**. |

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/editor-cursor-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/editor-cursor-light.png">
  <img alt="Dollyscope Cursor inspector showing click ripple on the New task button with enlarged vector pointer" src="images/editor-cursor-dark.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/editor-camera-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/editor-camera-light.png">
  <img alt="Dollyscope Camera inspector with circular webcam bubble positioned in the bottom right of the preview" src="images/editor-camera-dark.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/editor-captions-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/editor-captions-light.png">
  <img alt="Dollyscope Overlays and Captions inspector showing keystroke chips and local Whisper speech-to-text controls" src="images/editor-captions-dark.png">
</picture>

---

## 6. Exporting video and GIFs

Click **Export** in the top-right header (or press `⌘E` / `Ctrl+E`) to open the Export dialog.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/export-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/export-light.png">
  <img alt="Dollyscope Export dialog showing 1080p, 4K, 720p, 9:16, and GIF presets, frame rate, quality slider, and size estimate" src="images/export-dark.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/export-progress-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/export-progress-light.png">
  <img alt="Dollyscope Export dialog rendering video with live progress bar and cancel button" src="images/export-progress-dark.png">
</picture>

### Export options reference

| Preset | Format & Codec | Output resolution | Frame rate | Best used for |
| --- | --- | --- | --- | --- |
| **1080p** (default) | MP4 (H.264 or HEVC + AAC) | 1080 px short side (e.g. `1920×1080` for 16:9) | `30 fps` or `60 fps` | Product demos, documentation videos, YouTube, Slack, and landing pages. Best balance of crisp text and file size. |
| **4K** | MP4 (H.264 or HEVC + AAC) | 2160 px short side (e.g. `3840×2160` for 16:9) | `30 fps` or `60 fps` | HiDPI Retina captures, fine code editors, or master files you plan to edit further in another video editor. |
| **720p** | MP4 (H.264 or HEVC + AAC) | 720 px short side (e.g. `1280×720` for 16:9) | `30 fps` | Quick bug reports, email attachments, or bandwidth-constrained sharing. |
| **9:16** | MP4 (H.264 or HEVC + AAC) | Vertical `1080×1920` (overrides canvas aspect) | `30 fps` | Mobile-first feeds (Shorts, Reels, LinkedIn mobile) with automatic zoom keeping UI centered. |
| **GIF** | Animated GIF (no audio) | Up to `1280 px` wide (delta-compressed) | `12–15 fps` | GitHub READMEs, pull requests, issue trackers, and docs where inline `<video>` isn't available. Keep clips short (~3–10 s) for small files. |

### Frame rate, quality, and codec advice

- **Frame rate (`30 fps` vs `60 fps`):** Use **`60 fps`** when showcasing smooth cursor motion, auto-zoom glides, and UI animations. Choose **`30 fps`** for static slides, longer walkthroughs, or smaller file sizes (roughly 35–45% smaller).
- **Quality slider (`10%–100%`, default `75%`):** Controls target video bitrate. `70%–80%` keeps UI text sharp without bloated files; raise to `90%–100%` for dense monospace code or high-contrast dark UIs; lower to `45%–60%` when targeting strict upload limits (e.g., GitHub's 10 MB attachment cap).
- **H.264 vs. HEVC:** **H.264** plays in every browser, chat client, and OS. **HEVC (H.265)** appears when your hardware supports it and produces ~25–35% smaller files at equal visual quality, though older browsers/apps may not play HEVC inline.
- **Live size estimate:** Before you save, the summary pill shows the exact pixel dimensions, frame rate, codec, and estimated output size in MB.

---

## 7. Settings reference

Open Settings via the gear button in the top-right corner or by pressing `⌘,` (macOS) / `Ctrl+,` (Windows/Linux).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/settings-general-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/settings-general-light.png">
  <img alt="Dollyscope General settings showing Appearance theme switcher, Library folder picker, and Reduce motion" src="images/settings-general-dark.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/settings-recording-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/settings-recording-light.png">
  <img alt="Dollyscope Recording settings showing countdown, global shortcut, permissions, and codec status" src="images/settings-recording-dark.png">
</picture>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/settings-about-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/settings-about-light.png">
  <img alt="Dollyscope About settings showing MIT open-source badge, GitHub link, automatic update controls, and privacy summary" src="images/settings-about-dark.png">
</picture>

| Section | Setting | Default | Description |
| --- | --- | --- | --- |
| **General** | Appearance | `System` | Follow OS light/dark mode, or pin **Light** or **Dark**. |
| **General** | Library folder | OS Videos/Movies → `Dollyscope` | Folder where `.dollyscope` project bundles are saved and listed. |
| **General** | Reduce motion | `Off` | Reduces transitions inside Dollyscope's own UI (exported videos are unaffected). |
| **Recording** | Countdown | `3 s` | Seconds before capture begins (`0 s`, `3 s`, or `5 s`). |
| **Recording** | Record shortcut | `⇧⌘2` / `Ctrl+Shift+2` | Global hotkey to start or stop recording from any app. |
| **Recording** | Default capture target | `Display` | Initial capture mode (`Display`, `Window`, or `Area`). |
| **Recording** | Frame rate | `60 fps` | Default capture frame rate (`30 fps` or `60 fps`). |
| **Recording** | Max resolution | `4K` (`3840`) | Longest-side pixel cap during capture (`1080p`, `1440p`, or `4K`). |
| **Recording** | Record microphone | `On` | Captures default (or chosen) microphone to `mic.wav`. |
| **Recording** | Record system audio | `On` | Captures desktop playback audio to `system.wav`. |
| **Recording** | Record camera | `Off` | Captures webcam to `camera.mp4` for the draggable bubble. |
| **Recording** | Show all typing | `Off` | When off, only shortcuts/special keys are logged so passwords stay private. |
| **Recording** | Hide desktop icons | `Off` | Hides desktop clutter during display recordings (where supported). |
| **Recording** | Permissions | — | Shows current OS permission status and opens system privacy settings. |
| **Recording** | OpenH264 codec | `Not installed` | Shown when no hardware H.264 encoder is available; lets you download or remove Cisco's OpenH264 binary. |
| **About** | Check for updates automatically | `On` | Checks GitHub Releases at most once every 24 hours. |
| **About** | Check for updates | — | Runs an immediate signed-manifest update check. |

---

## 8. Keyboard shortcuts

| Scope | macOS | Windows / Linux | Action |
| --- | --- | --- | --- |
| **Global (any app)** | `⇧⌘2` | `Ctrl+Shift+2` | Start or stop recording (configurable in Settings) |
| **App** | `⌘,` | `Ctrl+,` | Open Settings |
| **App (Home)** | `⌘N` | `Ctrl+N` | Start a new recording |
| **App** | `Esc` | `Esc` | Close Settings, close Export dialog, or clear timeline selection |
| **Editor** | `Space` | `Space` | Play / Pause preview |
| **Editor** | `←` / `→` | `←` / `→` | Step backward / forward by 1 frame |
| **Editor** | `⇧←` / `⇧→` | `Shift+←` / `Shift+→` | Jump backward / forward by 1 second |
| **Editor** | `Home` / `End` | `Home` / `End` | Jump to start / end of timeline |
| **Editor** | `Z` | `Z` | Add a 2-second zoom segment at the playhead |
| **Editor** | `C` | `C` | Add a 2-second cut at the playhead |
| **Editor** | `S` | `S` | Add a 2-second 2× speed-up at the playhead |
| **Editor** | `Backspace` / `Delete` | `Backspace` / `Delete` | Delete the selected zoom, cut, or speed-up segment |
| **Editor** | `⌘Z` | `Ctrl+Z` | Undo |
| **Editor** | `⇧⌘Z` | `Ctrl+Shift+Z` | Redo |
| **Editor** | `⌘E` | `Ctrl+E` | Open Export dialog |

---

## 9. Bundled FFmpeg and optional OpenH264

### Bundled LGPL FFmpeg (and how to swap in your own build)

Dollyscope dynamically links against a minimal, **LGPL-2.1-or-later** build of FFmpeg `9.0.3` (`--disable-gpl --disable-nonfree`, no `--enable-version3`) that exposes only demuxing/muxing, hardware/OS encoders (VideoToolbox on macOS, Media Foundation / NVENC / AMF on Windows, VA-API on Linux), PCM/AAC audio, and a royalty-free MJPEG fallback.

Because FFmpeg is dynamically linked as shared libraries (LGPL-2.1 §6), you can replace the bundled FFmpeg libraries with your own ABI-compatible build at any time (built with [`scripts/ffmpeg/build-ffmpeg.sh`](../scripts/ffmpeg/build-ffmpeg.sh) or your own FFmpeg `9.x` build matching `libavcodec.63`, `libavformat.63`, `libavutil.61`, `libswscale.10`, `libswresample.7`):

- **macOS:** Replace the `.dylib` files inside `/Applications/Dollyscope.app/Contents/Frameworks/` (preserving their `@rpath` install names and re-signing ad-hoc with `codesign --force --deep --sign - /Applications/Dollyscope.app`).
- **Windows:** Replace `avcodec-*.dll`, `avformat-*.dll`, `avutil-*.dll`, `swscale-*.dll`, and `swresample-*.dll` in the Dollyscope install folder (or portable folder) next to `dollyscope.exe`.
- **Linux (`.deb`):** Replace the shared libraries in `/usr/lib/dollyscope/` (or set `LD_LIBRARY_PATH` to your FFmpeg `lib/` directory). For an **AppImage**, unpack with `--appimage-extract`, replace the libraries inside `squashfs-root/usr/lib/`, and run `squashfs-root/AppRun`.

The exact configure flags and LGPL license text ship inside every app package (`FFmpeg-BUILDINFO.txt` and `FFmpeg-COPYING.LGPLv2.1`).

### Optional Cisco OpenH264 download

On systems without a hardware H.264 encoder (for example, Linux systems without VA-API H.264 drivers, Windows N editions, or VMs):

1. Recording still works automatically using Dollyscope's built-in MJPEG fallback (`screen.mp4`).
2. GIF export works immediately with no extra codec.
3. For MP4 export, Dollyscope offers a one-click download of **Cisco's prebuilt OpenH264 `2.7.0`** directly from `ciscobinary.openh264.org` (never bundled in the installer, verified against compiled-in SHA-256 digests, and removable at any time in **Settings → Recording**). Full details live in [docs/openh264.md](openh264.md).

---

## 10. File formats, storage, backup, and moving recordings

### File formats read and written

| Purpose | Formats |
| --- | --- |
| **Project bundle (read & write)** | `.dollyscope` folder containing `recording.json`, `input.json`, `project.json`, `screen.mp4` (H.264 / HEVC / MJPEG), optional `camera.mp4`, optional `mic.wav` & `system.wav` (PCM WAV), and `thumbnail.png`. |
| **Custom backgrounds (read)** | `PNG`, `JPEG` |
| **Exports (write)** | `.mp4` (H.264 or HEVC video + AAC audio), `.gif` (animated GIF) |
| **Settings & models** | `settings.json`, Whisper `ggml-*.bin` models, optional OpenH264 shared library |

### Storage locations

| OS | Settings | Models & codecs | Default Library |
| --- | --- | --- | --- |
| **macOS** | `~/Library/Application Support/Dollyscope/settings.json` | `~/Library/Application Support/Dollyscope/{models,codecs}/` | `~/Movies/Dollyscope/` |
| **Windows** | `%APPDATA%\Dollyscope\settings.json` | `%LOCALAPPDATA%\Dollyscope\{models,codecs}\` | `%USERPROFILE%\Videos\Dollyscope\` |
| **Linux** | `~/.config/Dollyscope/settings.json` | `~/.local/share/Dollyscope/{models,codecs}/` | `~/Videos/Dollyscope/` |

### Backing up, moving, or deleting recordings

- **Back up:** Copy any `.dollyscope` folder to an external drive or backup volume. Every track and edit is self-contained inside that folder (double-clicking a `.dollyscope` folder opens it directly in Dollyscope's Editor).
- **Move your library:** Copy existing `.dollyscope` folders to the new location, then pick the new folder in **Settings → General → Library folder → Change…**.
- **Delete:** Click the trash icon on any card in the Home library, or delete the `.dollyscope` folder directly from your file manager.

---

## 11. Updates

Dollyscope checks GitHub Releases for `nearbycoder/dollyscope` once per day when **Settings → About → Check for updates automatically** is enabled (you can also click **Check for updates** manually or turn automatic checks off completely).

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/settings-update-dark.png">
  <source media="(prefers-color-scheme: light)" srcset="images/settings-update-light.png">
  <img alt="Dollyscope About settings showing an available update card with release notes and Download update button" src="images/settings-update-dark.png">
</picture>

Every release ships a `latest.json` manifest signed with an Ed25519 key (`latest.json.sig`) verified against the public key embedded inside Dollyscope (`keys/update.pub`). Before opening a downloaded installer, Dollyscope also verifies its SHA-256 checksum against the signed manifest.

---

## 12. Uninstalling cleanly

### macOS

1. Quit Dollyscope (from the menu bar icon → **Quit Dollyscope**, or `⌘Q`).
2. Drag `/Applications/Dollyscope.app` to the Trash.
3. Optional — to also remove settings, downloaded Whisper models, and recordings:
   ```bash
   rm -rf ~/Library/Application\ Support/Dollyscope
   # Only if you also want to delete your recordings:
   rm -rf ~/Movies/Dollyscope
   ```

### Windows

- **Installed via Setup `.exe`:** Open **Settings → Apps → Installed apps → Dollyscope → Uninstall** (or run `Uninstall.exe` in the install folder).
- **Portable `.zip`:** Delete the extracted `Dollyscope` folder.
- Optional — to remove settings, models, and recordings, delete `%APPDATA%\Dollyscope`, `%LOCALAPPDATA%\Dollyscope`, and (if desired) `%USERPROFILE%\Videos\Dollyscope`.

### Linux

- **Debian / Ubuntu (`.deb`):**
  ```bash
  sudo apt remove dollyscope
  ```
- **AppImage:** Delete the `Dollyscope-linux-x86_64.AppImage` file and remove `~/.local/share/applications/com.dollyscope.app.desktop` if created.
- Optional — to remove settings, models, and recordings:
  ```bash
  rm -rf ~/.config/Dollyscope ~/.local/share/Dollyscope
  # Only if you also want to delete your recordings:
  rm -rf ~/Videos/Dollyscope
  ```
