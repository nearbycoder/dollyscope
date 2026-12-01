# Security Policy

## Supported versions

Security fixes are provided for the latest release of Dollyscope:

| Version | Supported |
| --- | --- |
| `1.0.x` | Yes |
| `< 1.0.0` (pre-releases) | No — please upgrade to `1.0.0` or newer |

## Reporting a vulnerability

**Please do not report security vulnerabilities in public GitHub issues.**

GitHub's **private vulnerability reporting** is enabled for this repository:

1. Go to the [Security Advisories page](https://github.com/nearbycoder/dollyscope/security/advisories/new) for `nearbycoder/dollyscope`.
2. Fill out the private report with:
   - The affected Dollyscope version and operating system.
   - A clear description of the vulnerability and its potential impact.
   - Reproduction steps or a minimal proof of concept.
   - Any suggested fix or mitigation, if you have one.

We aim to acknowledge private reports within 72 hours and provide an initial assessment and timeline once reproduced.

## Security architecture highlights

- **Signed updates:** Release manifests (`latest.json`) are signed offline with an Ed25519 key (`latest.json.sig`) and verified against the embedded public key (`keys/update.pub`). Installer downloads are verified against the manifest's SHA-256 hash before opening.
- **Verified optional downloads:** Whisper speech-to-text models and Cisco's optional OpenH264 library are verified against hardcoded SHA-256 digests compiled into the app before being moved into place or loaded.
- **Local-first by default:** Recordings, audio, webcam video, and input logs stay on your computer. Password safety: plain typing is never logged unless you explicitly enable **Show all typing**.
