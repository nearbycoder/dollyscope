#!/usr/bin/env bash
# Runs the full local verification suite (same commands CI runs on every push and PR).
#
#   scripts/ci/test.sh [--skip-fmt]
#
# Set FFMPEG_DIR (default third_party/ffmpeg/current) and on Linux PKG_CONFIG_PATH if using
# bundled FFmpeg or newer PipeWire headers.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

skip_fmt=0
for arg in "$@"; do
  case "$arg" in
    --skip-fmt) skip_fmt=1 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

if [ "$skip_fmt" = 0 ]; then
  echo "==> cargo fmt --all --check"
  cargo fmt --all --check
fi

echo "==> cargo clippy --workspace --locked --all-targets -- -D warnings"
cargo clippy --workspace --locked --all-targets -- -D warnings

threads=()
case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) threads=(--test-threads=1) ;;
esac

echo "==> cargo test --workspace --locked --no-fail-fast"
cargo test --workspace --locked --no-fail-fast -- ${threads[@]+"${threads[@]}"}
