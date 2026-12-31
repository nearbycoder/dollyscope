# Privacy

Dollyscope is built to keep your screen recordings, audio, webcam video, and input history completely on your computer. There is no account, no cloud sync, no crash uploader, and no analytics.

## What stays on your computer

- **Recordings (`.dollyscope` project bundles):** Your screen video, microphone audio, system audio, webcam video, cursor positions, click timestamps, and keystroke log are written directly to your local library folder and never uploaded anywhere.
- **Passwords and plain typing:** By default, Dollyscope records only keyboard shortcuts and special keys (such as `⌘K`, `Ctrl+C`, `Enter`, `Esc`). Plain typing is never recorded unless you explicitly turn on **Show all typing** before recording.
- **On-device speech-to-text captions:** Audio transcription runs locally inside the app via `whisper.cpp` (on your GPU via Metal on macOS, or on CPU). Audio is never sent to a remote transcription API.
- **Settings and local state:** Preferences (`settings.json`), downloaded Whisper models, and optional codecs live strictly in your OS config and local data folders.

## Every network request Dollyscope can make

Dollyscope makes **zero** network requests during recording, editing, or exporting. The only three outbound HTTPS requests the app can ever make are:

| Request | When it runs | URL | Data sent |
| --- | --- | --- | --- |
| **Update check** | At most once every 24 hours on startup (can be disabled in **Settings → About → Check for updates automatically**), or when you click **Check for updates**. | `https://api.github.com/repos/nearbycoder/dollyscope/releases?per_page=10` and, if you accept an update, `https://github.com/nearbycoder/dollyscope/releases/download/<tag>/<file>` | Standard HTTPS request headers only (`User-Agent: Dollyscope/<version>`). No machine ID, no usage stats, no account info. Every manifest is verified with Ed25519 (`keys/update.pub`) and every download with SHA-256. |
| **Whisper caption model download** | Only when you click **Generate captions** and no local model is present yet. | `https://huggingface.co/ggerganov/whisper.cpp/resolve/main/<model-file>` | Standard HTTPS GET. Model bytes are verified against a hardcoded SHA-256 hash before installation. |
| **Cisco OpenH264 codec download** | Only on computers without a hardware H.264 encoder, and only after you explicitly click **Download OpenH264** and accept Cisco's binary license. | `https://ciscobinary.openh264.org/<platform-file>.bz2` | Standard HTTPS GET. Both the `.bz2` archive and unpacked library are verified against hardcoded SHA-256 hashes before loading. See [docs/openh264.md](docs/openh264.md). |

If you turn off automatic update checks and do not trigger a model or OpenH264 download, Dollyscope makes **zero network connections** and works completely offline.

## The website (`https://nearbycoder.github.io/dollyscope-site/`)

The Dollyscope website is a static site hosted on GitHub Pages. It sets no cookies, runs no third-party analytics or advertising scripts, and collects no personal data. It counts page views and downloads with our own server. Clicking a download link or GitHub link navigates to `github.com`, which is governed by GitHub's privacy statement.
