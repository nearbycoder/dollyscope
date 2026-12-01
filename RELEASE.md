# Releasing Dollyscope

Source lives in the private `nearbycoder/dollyscope` repo. Installers, the signed update manifest
and the built website live in the public `nearbycoder/dollyscope-site` repo (GitHub Releases +
GitHub Pages). Releases stay **pre-releases** until the installers are code-signed.

## Versions

- One version for the whole workspace: `[workspace.package] version` in `Cargo.toml`
  (semantic versioning, e.g. `1.0.0-beta.1`). Tags are `v<version>`.
- License keys cover a major version (`APP_MAJOR` in `crates/licensing`): every 1.x is included.
- `CHANGELOG.md` has a `## <version> — <date>` section per release; the publish script uses it as the
  release notes, and the site's changelog page lists it.

## CI (`.github/workflows/ci.yml`)

| Trigger | Runs |
|---|---|
| Any push / pull request touching code | Quick checks on Linux: rustfmt, clippy and tests of the core crates, compile checks of the Windows and Linux capture backends |
| Push to `main`, tag `v*`, manual run | Plus the full matrix — Linux (Ubuntu 22.04), Windows (2022), macOS (latest, Apple silicon): cached LGPL FFmpeg (Windows' is cross-built on Linux), all tests, headless renders of every screen, release builds, installers, and a smoke test that installs each package and runs `dollyscope --self-test` |

`service.yml` (license service: types, vitest against stripe-mock with signed webhooks, Workers
bundle, wrangler dry-run deploy) and `site.yml` (site build) run on changes to their folders.

Manual runs take `only` (e.g. `linux,windows`) to save minutes; macOS minutes cost 10×, so main pushes
build Apple silicon only and tags build the universal app. Artifacts are kept 7 days.

## Cutting a release

1. Update `version` in `Cargo.toml`, run `cargo check` (updates `Cargo.lock`), add the
   `CHANGELOG.md` section, commit to `main`.
2. Tag and push: `git tag v1.0.0-beta.1 && git push origin main v1.0.0-beta.1`. Wait for CI to pass.
   GitHub doesn't start CI for a tag whose commit message contains `[skip ci]`; then run it by hand:
   `gh workflow run ci.yml --ref v1.0.0-beta.1`.
3. Publish: `scripts/release/publish.sh 1.0.0-beta.1`. It downloads the tag's installer artifacts,
   writes `latest.json` and signs it (`latest.json.sig`), refreshes `site/src/data/release.json`, and
   creates the GitHub release on `nearbycoder/dollyscope-site` (pre-release by default; `--final` once
   the builds are signed). `--dry-run` shows what it would upload.
4. Publish the site so the download page points at the new files: `scripts/site/publish.sh`.
5. Commit the updated `site/src/data/release.json`.

The macOS app can also be built and checked locally: `scripts/package/macos.sh --universal &&
scripts/package/smoke-test.sh`, then `scripts/release/publish.sh <version> --dir dist` to publish
packages you built yourself.

## Keys

| Key | Private half | Public half (compiled into the app) | Used for |
|---|---|---|---|
| License (production) | the checkout service's secret `LICENSE_PRIVATE_KEY` | `keys/license.pub` (or env `DOLLYSCOPE_LICENSE_PUBKEY`) | signing license keys |
| License (test) | `.dev-keys/license-test.private.b64` (gitignored) | `keys/license-test.pub` | development, tests, test-mode checkout |
| Update (production) | `UPDATE_SIGNING_KEY` (password manager) | `keys/update.pub` (or env `DOLLYSCOPE_UPDATE_PUBKEY`) | signing `latest.json` |
| Update (test) | `.dev-keys/update-test.private.b64` (gitignored) | `keys/update-test.pub` | development and pre-releases until production keys exist |

**Private keys never go in the repository.** The test keys are throwaway and only for development.

Generate production keys once, on a trusted machine:

```sh
node scripts/license-keygen.mjs --out ~/secure/dollyscope-license.private.b64 --pub-out keys/license.pub
node scripts/license-keygen.mjs --out ~/secure/dollyscope-update.private.b64  --pub-out keys/update.pub
```

Store the private files in a password manager or hardware-backed vault, set the license key as the
service's `LICENSE_PRIVATE_KEY` secret (see [PAYMENTS.md](PAYMENTS.md)) and the update key as the
`UPDATE_SIGNING_KEY` environment variable when running `publish.sh`. With `keys/license.pub` present,
`crates/licensing/build.rs` embeds it and release builds reject test keys. Losing the license key means
existing customers' keys can't be re-issued under it (old keys keep working in apps that embed the old
public key); losing the update key means shipping a new app version that trusts a new update key,
installed manually by users.

Switching from the test update key to a production one: apps already installed trust the key they were
built with, so sign the first release built with `keys/update.pub` using the **previous** key
(`UPDATE_SIGNING_KEY=$(cat .dev-keys/update-test.private.b64) scripts/release/publish.sh …`) so they
can see it; every release after that is signed with the production key.

## Code signing (placeholders wired, needs certificates)

Set these as repository secrets in `nearbycoder/dollyscope` → Settings → Secrets and variables → Actions:

| Secret | What |
|---|---|
| `MACOS_CERT_P12` | base64 of the "Developer ID Application" certificate + private key (.p12) |
| `MACOS_CERT_PASSWORD` | its password |
| `MACOS_SIGN_IDENTITY` | e.g. `Developer ID Application: Your Name (TEAMID)` |
| `MACOS_NOTARY_KEY_P8`, `MACOS_NOTARY_KEY_ID`, `MACOS_NOTARY_ISSUER` | App Store Connect API key for `notarytool` |
| `WINDOWS_CERT_PFX`, `WINDOWS_CERT_PASSWORD` | base64 of an Authenticode code-signing certificate (.pfx) and its password (an EV/OV certificate, or adapt `sign()` in `scripts/package/windows.sh` for Azure Trusted Signing) |

With the macOS secrets, `scripts/package/macos.sh` signs with the hardened runtime and
`packaging/macos/entitlements.plist`, notarizes the DMG and staples the ticket. With the Windows
secrets, `scripts/package/windows.sh` signs the exe, the FFmpeg DLLs and the installer. Without them
the builds are ad-hoc signed (macOS) or unsigned (Windows) and the download page explains the first-run
prompts. Linux packages aren't signed; their SHA-256 checksums are published with each release.

## Unsigned pre-releases: what people see

- **macOS:** "Dollyscope can't be opened because Apple cannot check it for malicious software." Right-click
  (Control-click) the app → Open → Open, or System Settings → Privacy & Security → Open Anyway.
- **Windows:** SmartScreen "Windows protected your PC" → More info → Run anyway.
- **Linux:** AppImage: `chmod +x Dollyscope-*.AppImage` then run it; .deb: `sudo apt install ./dollyscope_*.deb`.

## Website

`site/` builds with Astro to static files. `scripts/site/publish.sh` builds it and pushes `site/dist`
to `public/` in `nearbycoder/dollyscope-site`, whose `pages.yml` workflow deploys it to
https://nearbycoder.github.io/dollyscope-site/. Set `PUBLIC_API_BASE` (the deployed checkout service
URL) at build time to turn on checkout; without it the buy page says checkout opens at launch. For a
custom domain, add it in the site repo's Pages settings and set `site`/`base` in `site/astro.config.mjs`.

## Third-party notices

Regenerate the Rust crate list before each release: `scripts/notices.sh` (uses `cargo about`) updates
the generated section of `THIRD_PARTY_NOTICES.md`. FFmpeg's build configuration (`BUILDINFO.txt`)
and license ship inside every package; keep the FFmpeg source offer in `THIRD_PARTY_NOTICES.md` valid
for at least three years after the last release that included that build.
