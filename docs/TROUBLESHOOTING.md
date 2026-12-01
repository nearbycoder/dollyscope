# Troubleshooting & FAQ

Solutions for the most common permission, unsigned-build, audio, display, GPU, and Linux desktop issues in Dollyscope.

---

## Table of contents

- [1. Unsigned-app warnings on first launch](#1-unsigned-app-warnings-on-first-launch)
- [2. Permissions that didn't take](#2-permissions-that-didnt-take)
- [3. Audio and display problems](#3-audio-and-display-problems)
- [4. Linux desktop quirks (Wayland, PipeWire, X11, GNOME)](#4-linux-desktop-quirks-wayland-pipewire-x11-gnome)
- [5. GPU fallback and missing H.264 encoders](#5-gpu-fallback-and-missing-h264-encoders)
- [6. Logs and filing a great bug report](#6-logs-and-filing-a-great-bug-report)
- [7. Frequently asked questions](#7-frequently-asked-questions)

---

## 1. Unsigned-app warnings on first launch

Dollyscope 1.0.0 release installers are currently **not code-signed** with paid Apple Developer ID or Windows Authenticode certificates. Every release includes verified `SHA256SUMS.txt` checksums and builds directly from this public repository in GitHub Actions.

### macOS Gatekeeper ("Dollyscope Not Opened" / "cannot verify developer")

1. Drag **Dollyscope.app** from the DMG into **Applications**, then double-click it once so macOS registers the attempt. Click **Done** (or **Cancel**) on the Gatekeeper alert.
2. Open **System Settings → Privacy & Security**, scroll to the **Security** section, and click **Open Anyway** next to *"Dollyscope was blocked to protect your Mac"*.
3. Enter your Mac password or Touch ID and click **Open** on the confirmation prompt. You only need to do this once per installed version.

Terminal equivalent (if you prefer):

```bash
xattr -dr com.apple.quarantine /Applications/Dollyscope.app
```

### Windows SmartScreen ("Windows protected your PC")

1. Run `Dollyscope-windows-x64-setup.exe` (or `dollyscope.exe` from the portable ZIP).
2. On the blue **Windows protected your PC** screen, click **More info**.
3. Click **Run anyway**.

### Linux AppImage won't double-click or open

1. Mark the AppImage executable:
   ```bash
   chmod +x Dollyscope-linux-x86_64.AppImage
   ```
2. On Ubuntu 22.04 / 24.04 or distros without FUSE 2 installed, either install `libfuse2` (`sudo apt install libfuse2t64` on 24.04 or `sudo apt install libfuse2` on 22.04) or run without FUSE:
   ```bash
   APPIMAGE_EXTRACT_AND_RUN=1 ./Dollyscope-linux-x86_64.AppImage
   ```

---

## 2. Permissions that didn't take

### macOS: Screen Recording is enabled in System Settings, but Dollyscope still says permission is missing

Because unsigned / ad-hoc-signed macOS apps change their code signature hash whenever you replace the app bundle with a newer version, macOS TCC can keep a stale entry pointing at the old binary:

1. Open **System Settings → Privacy & Security → Screen & System Audio Recording**.
2. Select **Dollyscope**, click the **`−`** button to **remove** it completely (don't just toggle it off and on), then click **`+`** and re-add `/Applications/Dollyscope.app`.
3. Quit Dollyscope completely (`⌘Q` or menu bar → **Quit Dollyscope**) and relaunch it.

Or reset the TCC entry cleanly in Terminal, then relaunch Dollyscope:

```bash
tccutil reset ScreenCapture com.dollyscope.app
tccutil reset ListenEvent com.dollyscope.app
```

### macOS: Input Monitoring isn't granted — what happens?

Recording, audio, camera, and auto-zoom **still work** without Input Monitoring. You only lose exact click ripples and keyboard shortcut chips; Dollyscope automatically falls back to inferring clicks from pointer pauses near on-screen changes. To enable click ripples and shortcut chips, grant **System Settings → Privacy & Security → Input Monitoring** and restart Dollyscope.

### Windows: Microphone or camera isn't detected

1. Check **Settings → Privacy & security → Microphone** (and **Camera**).
2. Make sure both **Microphone access** and **Let desktop apps access your microphone** are turned **On**.
3. Restart Dollyscope so it re-enumerates input devices.

### Windows: A yellow border appears around my captured window or display

On **Windows 11**, Dollyscope requests borderless capture (`IsBorderRequired = false`) automatically so no border appears. On **Windows 10 (older than 2104)** or managed systems where borderless capture is restricted, Windows enforces a yellow security border during `Windows.Graphics.Capture`. Upgrading to Windows 11 removes the border.

---

## 3. Audio and display problems

### System audio is silent in my recording

- **macOS:** System audio comes from `ScreenCaptureKit` and requires **Screen & System Audio Recording** permission (no virtual audio driver like BlackHole is needed). Confirm **System audio** is toggled on in the Home sidebar before clicking Record.
- **Windows:** System audio uses WASAPI loopback on the Windows default playback device. If you switch headphones/speakers mid-session, stop and start a new recording so loopback attaches to the new default device.
- **Linux:** System audio captures the default output's PipeWire monitor. Ensure PipeWire (`pipewire`, `pipewire-pulse` / `wireplumber`) is running (`pactl info` should report PipeWire).

### Recorded window shows black pixels

Some DRM-protected browser tabs or video players (Netflix, Apple TV+, banking apps) block OS screen capture APIs at the system level. This is enforced by the OS and the target app.

### Blurry capture on HiDPI / multi-monitor setups

Make sure **Max resolution** in the Home sidebar is set to **4K** (default). Lowering Max resolution to `1080p` downscales HiDPI displays during capture before zoom is applied, which makes zoomed regions softer.

---

## 4. Linux desktop quirks (Wayland, PipeWire, X11, GNOME)

### Wayland: Portal prompt appears every time I start a recording

On Wayland, Dollyscope uses `xdg-desktop-portal`'s ScreenCast API with `PersistMode` and caches the returned restore token in memory for the current app session.

- Check the **"Remember this selection"** / persistence option in your desktop's ScreenCast picker if offered (KDE Plasma `xdg-desktop-portal-kde` and GNOME `xdg-desktop-portal-gnome` 46+ support session restore tokens).
- If you see *"Screen recording on Wayland needs xdg-desktop-portal with a ScreenCast backend"*, install the matching portal backend for your desktop:
  - GNOME: `xdg-desktop-portal-gnome`
  - KDE Plasma: `xdg-desktop-portal-kde`
  - Sway / Hyprland / wlroots: `xdg-desktop-portal-wlr` or `xdg-desktop-portal-hyprland`

### Wayland: Why don't keystroke chips appear, and how does auto-zoom work?

Wayland isolates applications from reading global keyboard events and global mouse clicks for security.
- **Auto-zoom still works:** Dollyscope receives pointer coordinates through PipeWire's cursor metadata (`MetaCursor`) and infers clicks automatically whenever your pointer rests (< 1% of screen diagonal over 0.35 s) while pixels change nearby.
- **Manual zoom & cuts:** You can also add or adjust any zoom segment manually on the timeline (`Z`).
- **Keystroke chips:** Available automatically when running on an **X11** session.

### Switching to the X11 fallback

If your desktop supports an X11 session (or you launch Dollyscope with `WAYLAND_DISPLAY` unset inside an X11/XWayland environment where X11 capture is available):

```bash
env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11 dollyscope
```

> Note: Inside pure Wayland compositors, XWayland cannot see native Wayland windows — use the native Wayland PipeWire portal there, or log into an X11 desktop session if you specifically need global keystroke capture.

### GNOME: Menu bar / system tray icon is missing

GNOME Shell removes system tray icons by default. To show Dollyscope's tray icon (Start/Stop Recording, Open, Quit):

- **Ubuntu:** Usually pre-installed (`gnome-shell-extension-ubuntu-appindicators`). Enable it in the Extensions app if disabled.
- **Fedora / Debian / Arch GNOME:** Install **AppIndicator and KStatusNotifierItem Support** (`gnome-shell-extension-appindicator` or from [extensions.gnome.org](https://extensions.gnome.org/extension/615/appindicator-support/)) and log out/in.

Dollyscope works normally from your application launcher even without a tray icon.

---

## 5. GPU fallback and missing H.264 encoders

### Running without a dedicated GPU (or in a VM)

Dollyscope's compositor (`wgpu`) uses **Metal** on macOS, **Direct3D 12** on Windows, and **Vulkan** on Linux. If no hardware GPU is available, `wgpu` automatically falls back to a software adapter (**WARP** on Windows, **Mesa `llvmpipe`** on Linux — ensure `mesa-vulkan-drivers` is installed). Preview scrubbing and export will be slower on CPU rendering, but every visual effect still renders identically.

### "No H.264 encoder available" on Linux or Windows N

Dollyscope does not bundle a GPL software H.264 encoder; it prefers your GPU/OS hardware encoder:
- **Linux VA-API:** Install your GPU's VA-API driver (`intel-media-va-driver` for modern Intel, `mesa-va-drivers` for AMD) and confirm `vainfo` lists an `H264` `VAEntrypointEncSlice` profile.
- **Fallback without hardware H.264:** Recording automatically uses the built-in royalty-free MJPEG encoder, GIF export works immediately, and the Export dialog (or **Settings → Recording**) offers a one-click download of **Cisco's OpenH264 `2.7.0`** directly from Cisco so MP4 export works on any CPU. See [docs/openh264.md](openh264.md).

---

## 6. Logs and filing a great bug report

Dollyscope writes diagnostic messages to **stderr** (it does not send crash reports or telemetry).

1. **Run the self-test** (reports app version, FFmpeg version, detected H.264/HEVC encoders, GPU adapter, and update key):
   - **macOS:** `/Applications/Dollyscope.app/Contents/MacOS/Dollyscope --self-test`
   - **Windows (PowerShell):** `& "$env:LOCALAPPDATA\Programs\Dollyscope\dollyscope.exe" --self-test` (or wherever installed)
   - **Linux:** `dollyscope --self-test` (or `./Dollyscope-linux-x86_64.AppImage --self-test`)
2. **Capture verbose logs** by launching from a terminal with `DOLLYSCOPE_LOG=1`:
   ```bash
   DOLLYSCOPE_LOG=1 dollyscope
   ```
3. **Open an issue** using the [Bug Report template](https://github.com/nearbycoder/dollyscope/issues/new?template=bug_report.yml) with:
   - Your OS, OS version, and (on Linux) desktop environment + Wayland/X11 session type
   - Your Dollyscope version and `--self-test` output
   - Steps to reproduce and any `DOLLYSCOPE_LOG=1` stderr output (scrubbing personal paths)
   - Screenshots if the issue is visual

---

## 7. Frequently asked questions

**Is Dollyscope really free? Are there watermarks or limits?**
Yes — Dollyscope is 100% free and open source under the MIT License. There is no account, no watermark, no recording length limit, and no resolution cap beyond `4K`.

**Does Dollyscope upload my recordings or audio anywhere?**
No. Everything — recording, editing, auto-zoom, GPU export, and Whisper speech-to-text captions — runs locally on your machine. See [PRIVACY.md](../PRIVACY.md) for the exact list of the three optional network requests (update checks, Whisper model downloads, and Cisco OpenH264 downloads).

**Can I open recordings made with `1.0.0-beta.1`?**
Yes. `.dollyscope` project bundles are forward-compatible, and upgrading from `1.0.0-beta.1` automatically removes obsolete beta config files so Dollyscope opens straight into the full free app.

**Why did Dollyscope download a 181 MB or 547 MB file when I clicked "Generate captions"?**
Speech-to-text runs completely on your device using `whisper.cpp`, so Dollyscope downloads the quantized Whisper model once from Hugging Face (`ggml-base-q5_1.bin` 57 MB for `< 8 GB` RAM, `ggml-small-q5_1.bin` 181 MB for `8–15 GB` RAM, or `ggml-large-v3-turbo-q5_0.bin` 547 MB for `≥ 16 GB` RAM) and verifies its SHA-256 hash. It never downloads a model unless you ask for captions.

**Can I record my webcam without turning on my microphone, or vice versa?**
Yes — **Microphone**, **System audio**, and **Camera** are independent toggles in the Home recording sidebar.
