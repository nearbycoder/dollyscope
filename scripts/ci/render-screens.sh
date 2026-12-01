#!/usr/bin/env bash
# Renders every Dollyscope screen headlessly with Rune's --snap CLI into target/ci-snaps/.
#
#   scripts/ci/render-screens.sh [out-dir]
#
# Used by CI (Linux, Windows, and macOS where GPU is available) and documented in docs/BUILDING.md.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

out="${1:-$root/target/ci-snaps}"
mkdir -p "$out"

cargo build --locked -p dollyscope-app

bin="$root/target/debug/dollyscope"
[ -f "${bin}.exe" ] && bin="${bin}.exe"

home_dir="$(mktemp -d "${TMPDIR:-/tmp}/dollyscope-snaps.XXXXXX")"
trap 'rm -rf "$home_dir"' EXIT

dark_scenes=(
  onboarding
  onboarding-permissions
  onboarding-ready
  home
  home-library
  hud-recording
  editor
  editor-zoom
  editor-camera
  editor-captions
  export
  export-progress
  settings-general
  settings-recording
  settings-about
  settings-update
)

light_scenes=(
  onboarding
  home-library
  editor
  editor-zoom
  export
  settings-about
  settings-update
)

for scene in "${dark_scenes[@]}"; do
  DOLLYSCOPE_HOME="$home_dir" "$bin" --snap "$out/${scene}-dark.png" --scene "$scene" --size 1320x860 --theme dark --settle
done

for scene in "${light_scenes[@]}"; do
  DOLLYSCOPE_HOME="$home_dir" "$bin" --snap "$out/${scene}-light.png" --scene "$scene" --size 1320x860 --theme light --settle
done

# Smallest supported window check
DOLLYSCOPE_HOME="$home_dir" "$bin" --snap "$out/home-library-min-dark.png" --scene home-library --size 980x660 --theme dark --settle

ls -la "$out"
