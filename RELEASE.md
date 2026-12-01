# Releasing Dollyscope

Dollyscope builds and publishes cross-platform releases automatically on GitHub's free public-repository runners when a `v*` tag is pushed to `nearbycoder/dollyscope`.

## Stable release assets

Every release publishes the same five installer filenames so `https://github.com/nearbycoder/dollyscope/releases/latest/download/<file>` always resolves to the current release:

| Platform | Asset filename | Checksum |
| --- | --- | --- |
| macOS (Apple Silicon & Intel) | `Dollyscope-macos-universal.dmg` | `Dollyscope-macos-universal.dmg.sha256` |
| Windows (x64 installer) | `Dollyscope-windows-x64-setup.exe` | `Dollyscope-windows-x64-setup.exe.sha256` |
| Windows (x64 portable) | `Dollyscope-windows-x64-portable.zip` | `Dollyscope-windows-x64-portable.zip.sha256` |
| Linux (x86_64 AppImage) | `Dollyscope-linux-x86_64.AppImage` | `Dollyscope-linux-x86_64.AppImage.sha256` |
| Linux (amd64 Debian/Ubuntu) | `dollyscope-linux-amd64.deb` | `dollyscope-linux-amd64.deb.sha256` |

Alongside the installers, the release includes:

- `SHA256SUMS.txt` — combined SHA-256 checksums for all five files
- `latest.json` — update manifest consumed by Dollyscope's built-in updater (`crates/updates`)
- `latest.json.sig` — base64 Ed25519 signature over the exact bytes of `latest.json`

## Secrets and keys

### Update signing key (required for releases)

| File / secret | Purpose |
| --- | --- |
| `keys/update.pub` (committed) | 32-byte base64 Ed25519 public key embedded into every release binary by `crates/updates/build.rs`. |
| `UPDATE_SIGNING_KEY` (GitHub Actions secret) | Base64 PKCS#8 Ed25519 private key used by `scripts/release/manifest.mjs` in the `release` CI job to sign `latest.json`. |

To generate a fresh update keypair (only if rotating keys):

```bash
node scripts/update-keygen.mjs
```

`scripts/release/manifest.mjs` refuses to sign unless the derived public key matches `keys/update.pub`, preventing accidental key mismatches.

### Optional OS code signing secrets

Builds work cleanly without signing secrets (installers are unsigned / ad-hoc signed on macOS). When certificates are added to GitHub Actions repository secrets, CI picks them up automatically on pushes and tags (never on pull requests):

- **macOS Developer ID & notarization:**
  - `MACOS_CERT_P12` — base64-encoded `.p12` containing the `Developer ID Application` certificate and private key
  - `MACOS_CERT_PASSWORD` — password for the `.p12`
  - `MACOS_SIGN_IDENTITY` — identity string, e.g. `Developer ID Application: Name (TEAMID)`
  - `MACOS_NOTARY_KEY_P8` — contents of the App Store Connect API `.p8` key
  - `MACOS_NOTARY_KEY_ID` — API key ID
  - `MACOS_NOTARY_ISSUER` — API issuer UUID
- **Windows Authenticode:**
  - `WINDOWS_CERT_PFX` — base64-encoded `.pfx` code-signing certificate
  - `WINDOWS_CERT_PASSWORD` — password for the `.pfx`

## Cutting a release

1. **Update version and notes:**
   - Bump `version` in the workspace `[workspace.package]` section of `Cargo.toml`.
   - Run `cargo check --workspace` so `Cargo.lock` updates cleanly.
   - Add a `## [<version>] — YYYY-MM-DD` section at the top of `CHANGELOG.md`.
   - Regenerate `THIRD_PARTY_NOTICES.md` if dependencies changed (`scripts/notices.sh`).
2. **Verify locally and push `main`:**
   ```bash
   scripts/ci/test.sh
   git add -A
   git commit -m "Release v1.0.0"
   git push origin main
   ```
   Confirm the CI workflow on `main` is green across Linux, Windows, macOS, and Docs link check.
3. **Tag and push:**
   ```bash
   git tag -a v1.0.0 -m "Dollyscope 1.0.0"
   git push origin v1.0.0
   ```
   Tags without a `-` suffix (such as `v1.0.0`) publish as a **normal** (latest) GitHub Release. Tags containing `-` (such as `v1.1.0-rc.1`) publish as a pre-release.
4. **What CI does automatically on the tag:**
   - Runs `lint` (`cargo fmt`, `clippy`, core tests, cross-target capture checks) and `docs-links` (`lychee`).
   - Runs the full `build` matrix across `ubuntu-22.04`, `windows-2022`, and `macos-latest` (`--universal`), running `scripts/ci/test.sh`, headless screen renders (`scripts/ci/render-screens.sh`), packaging (`scripts/package/*.sh`), and installer smoke tests (`scripts/package/smoke-test.sh`).
   - Runs the `release` job: downloads all three platform artifacts, verifies all five expected files exist, extracts the matching section from `CHANGELOG.md`, signs `latest.json` with `UPDATE_SIGNING_KEY`, writes `SHA256SUMS.txt`, and creates/updates the GitHub Release on `nearbycoder/dollyscope`.
5. **Update the website:**
   Download `latest.json` from the new release into `site/src/data/release.json` (or run `scripts/release/manifest.mjs --site-data site/src/data/release.json`), mirror the changelog entry in `site/src/data/changelog.json`, verify locally (`cd site && npm run build`), and publish with:
   ```bash
   scripts/site/publish.sh
   ```

## Manual release publishing (fallback)

If you ever need to assemble and publish a release from locally downloaded CI artifacts in `dist/`, `scripts/release/publish.sh` runs the same manifest signing and `gh release create` flow:

```bash
scripts/release/publish.sh 1.0.0 --dir dist
```
