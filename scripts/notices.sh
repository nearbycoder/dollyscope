#!/usr/bin/env bash
# Regenerates THIRD_PARTY_NOTICES.md: the hand-written header (packaging/notices/header.md) plus every
# Rust crate compiled into the app for macOS, Windows and Linux, grouped by license with full texts
# (cargo-about; `cargo install cargo-about --features cli`). Fails if a crate's license isn't on the
# accepted list in packaging/notices/about.toml.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
tmp="$(mktemp)"
cargo about generate -c packaging/notices/about.toml packaging/notices/about.hbs --workspace -o "$tmp"
{
  cat packaging/notices/header.md
  cat "$tmp"
  echo
  echo "## SIL Open Font License 1.1"
  echo
  echo '```text'
  sed -n '/SIL OPEN FONT LICENSE/,$p' assets/fonts/Inter-LICENSE.txt
  echo '```'
} > THIRD_PARTY_NOTICES.md
rm -f "$tmp"
echo "THIRD_PARTY_NOTICES.md: $(wc -c < THIRD_PARTY_NOTICES.md) bytes"
