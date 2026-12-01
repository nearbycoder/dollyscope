#!/usr/bin/env bash
# Regenerates every documentation and website screenshot directly from the real Dollyscope app
# using fictional sample data (the Fernwork demo project when available, else the built-in sample).
#
#   scripts/docs/screenshots.sh [--skip-build] [--no-sync-site]
#
# Outputs optimized light and dark PNGs (target <= 300 KB each) into docs/images/, and syncs the
# shared gallery screenshots into site/public/images/ so the README, user guide, and website stay
# in lockstep.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

skip_build=0
sync_site=1
for arg in "$@"; do
  case "$arg" in
    --skip-build) skip_build=1 ;;
    --no-sync-site) sync_site=0 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

out="$root/docs/images"
mkdir -p "$out"

if [ "$skip_build" = 0 ]; then
  echo "==> Building dollyscope (debug, includes Rune headless --snap)"
  cargo build --locked -p dollyscope-app
fi

bin="$root/target/debug/dollyscope"
[ -f "${bin}.exe" ] && bin="${bin}.exe"
[ -x "$bin" ] || { echo "error: $bin not found" >&2; exit 1; }

# Isolated clean profile path so no personal directories ever appear in screenshots.
home_dir="/tmp/Dollyscope"
rm -rf "$home_dir"
mkdir -p "$home_dir/config" "$home_dir/Library"
trap 'rm -rf "$home_dir"' EXIT

project_arg=()
fernwork="$root/target/demo/Fernwork demo.dollyscope"
if [ -d "$fernwork" ]; then
  cp -R "$fernwork" "$home_dir/Library/"
  project_arg=(DOLLYSCOPE_SCENE_PROJECT="$home_dir/Library/Fernwork demo.dollyscope")
  echo "==> Using fictional Fernwork demo project"
else
  echo "==> target/demo/Fernwork demo.dollyscope not found; falling back to built-in sample project"
  echo "    (Run scripts/demo/make-demo.sh first for the full Fernwork showcase frames.)"
fi

optimize_png() {
  local f="$1"
  local max_bytes=$((300 * 1024))
  if command -v pngquant >/dev/null 2>&1; then
    pngquant --force --skip-if-larger --quality=72-94 --speed 1 --output "$f" "$f" >/dev/null 2>&1 || true
  fi
  if command -v oxipng >/dev/null 2>&1; then
    oxipng -o 3 --strip safe --quiet "$f" || true
  fi
  # If a 2x screenshot is still above 300 KB, gently scale down to 1600px wide and re-optimize.
  local size
  size="$(wc -c < "$f")"
  if [ "$size" -gt "$max_bytes" ] && command -v sips >/dev/null 2>&1; then
    sips --resampleWidth 1600 "$f" >/dev/null 2>&1 || true
    if command -v pngquant >/dev/null 2>&1; then
      pngquant --force --skip-if-larger --quality=68-90 --speed 1 --output "$f" "$f" >/dev/null 2>&1 || true
    fi
    if command -v oxipng >/dev/null 2>&1; then
      oxipng -o 3 --strip safe --quiet "$f" || true
    fi
  fi
}

snap() { # <name> <scene> <time-override-or-empty> [scale]
  local name="$1" scene="$2" time_override="$3" scale="${4:-2}"
  local theme extra=()
  if [ -n "$time_override" ]; then
    extra=(DOLLYSCOPE_SCENE_TIME="$time_override")
  fi
  for theme in dark light; do
    local dest="$out/${name}-${theme}.png"
    env DOLLYSCOPE_HOME="$home_dir" ${project_arg[@]+"${project_arg[@]}"} ${extra[@]+"${extra[@]}"} \
      "$bin" --snap "$dest" --scene "$scene" --size 1320x860 --theme "$theme" --scale "$scale" --settle >/dev/null
    optimize_png "$dest"
    printf '  %-38s %4d KB\n' "$(basename "$dest")" "$(( $(wc -c < "$dest") / 1024 ))"
  done
}

echo "==> Capturing documentation screenshots (dark + light)"
snap onboarding             onboarding             ""
snap onboarding-permissions onboarding-permissions ""
snap home                   home-library           ""
snap hud-recording          hud-recording          ""
snap editor                 editor                 "0.8"
snap editor-zoom            editor-zoom            "3.8"
snap editor-cursor          editor-cursor          "1.45"
snap editor-camera          editor-camera          "0.8"
snap editor-captions        editor-captions        "3.0"
snap export                 export                 "0.8"
snap export-progress        export-progress        "0.8"
snap settings-general       settings-general       ""
snap settings-recording     settings-recording     ""
snap settings-about         settings-about         ""
snap settings-update        settings-update        ""

if [ "$sync_site" = 1 ] && [ -d "$root/site/public" ]; then
  echo "==> Syncing shared screenshots to site/public/images/"
  mkdir -p "$root/site/public/images"
  for name in home editor editor-zoom editor-cursor editor-camera editor-captions export settings-about; do
    cp "$out/${name}-dark.png" "$out/${name}-light.png" "$root/site/public/images/"
  done
fi

echo "==> Done. Images in docs/images/:"
ls -lh "$out"/*.png
