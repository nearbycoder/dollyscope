# Dollyscope — website and downloads

This repository holds the **built** website for [Dollyscope](https://nearbycoder.github.io/dollyscope-site/),
the pay-once screen recorder for Windows, macOS and Linux, and its installers on
[Releases](https://github.com/nearbycoder/dollyscope-site/releases).

- `public/` is the static site, deployed to GitHub Pages by `.github/workflows/pages.yml`.
- Each release carries the installers, their SHA-256 checksums, and `latest.json` +
  `latest.json.sig`: the signed update manifest the app checks (Ed25519; the app verifies the
  signature and each installer's checksum before offering an update).

Pre-releases are not code-signed yet: macOS and Windows ask you to confirm the first time you open
the app. The [download page](https://nearbycoder.github.io/dollyscope-site/download/) walks through it.

The site is generated from the private source repository; changes made here directly are overwritten
by the next publish.
