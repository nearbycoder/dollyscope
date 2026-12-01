#!/usr/bin/env bash
# Regenerates the marketing site's demo clips from scratch, rendered by Dollyscope's own export
# pipeline: site/public/media/{hero,before,after}.mp4 and {hero,before,after}-poster.jpg.
#
#   1. render-frames.mjs renders "Fernwork" (scripts/demo/subject/, a fictional app, no real
#      screen involved) frame by frame in headless Chromium at 2x (3200x1800, 60 fps), together
#      with the pointer path, clicks and key presses that drive it.
#   2. app/examples/demo_recording.rs turns that into a Dollyscope project, as the recorder would:
#      screen.mp4 through media's Mp4Writer, input.json (pointer, clicks, keys, cursor shapes and
#      the recorder's on-screen activity analysis), recording.json, and project.json with auto
#      zoom detected from the input.
#   3. The same tool exports the project with pipeline::export (GPU compositor + VideoToolbox /
#      the OS encoder), 1600x900 at 60 fps, no audio:
#        after  Dollyscope's defaults on a 16:9 canvas with the Nightfall backdrop
#        before the plain-recorder look: no zoom, full-bleed, normal unsmoothed cursor, no ripples
#        hero   the defaults on the Tungsten backdrop, with keystroke chips on
#   4. ffmpeg re-encodes those masters for the web (libx264, CRF 21), cross-fades the hero's last
#      half second into its first so the autoplay loop has no jump, and grabs JPEG posters.
#   5. Copies the six files into site/public/media/ (the .vtt descriptions there are hand-written).
#
# Intermediates stay in target/demo/ (gitignored). Needs node with site/node_modules installed
# (npm ci in site/), a Chromium (Playwright's cached build, CHROME_PATH or Google Chrome), cargo,
# ffmpeg and ffprobe (with libx264; without it the pipeline masters are copied as they are).
#
#   scripts/demo/make-demo.sh                    # everything
#   SKIP_FRAMES=1 scripts/demo/make-demo.sh      # reuse target/demo/frames (faster iteration)
#   NO_COPY=1 scripts/demo/make-demo.sh          # leave site/public/media alone
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$root/target/demo"
frames="$work/frames"
project="$work/Fernwork demo.dollyscope"
masters="$work/export"
web="$work/web"
media="$root/site/public/media"

AFTER_BACKDROP="${AFTER_BACKDROP:-nightfall}"
HERO_BACKDROP="${HERO_BACKDROP:-tungsten}"
CRF="${CRF:-21}"
XFADE="${XFADE:-0.5}"
# Poster moments, in each web clip's own time.
SPLIT_POSTER_AT="${SPLIT_POSTER_AT:-3.8}" # the title is typed, zoomed in on the dialog
HERO_POSTER_AT="${HERO_POSTER_AT:-0.58}"  # pushing in on "New task": backdrop, corners and pointer
POSTER_MAX_BYTES=100000

say() { printf '\033[1m%s\033[0m\n' "$*"; }
die() {
  echo "make-demo: $*" >&2
  exit 1
}
for tool in node cargo ffmpeg ffprobe; do
  command -v "$tool" >/dev/null || die "$tool not found on PATH"
done
[ -d "$root/site/node_modules/playwright-core" ] || die "site/node_modules is missing: run npm ci in site/"
mkdir -p "$masters" "$web"

if [ -z "${SKIP_FRAMES:-}" ]; then
  say "1/5 Rendering the Fernwork frames"
  node "$root/scripts/demo/render-frames.mjs" --out "$frames" --scale 2
else
  [ -f "$frames/timeline.json" ] || die "SKIP_FRAMES is set but $frames has no timeline.json"
  say "1/5 Reusing $frames"
fi

say "2/5 Building the Dollyscope project"
demo() { (cd "$root" && cargo run --quiet -p dollyscope-app --example demo_recording -- "$@"); }
demo project "$frames" "$project"

say "3/5 Exporting with pipeline::export"
demo export "$project" after "$masters/after.mp4" --background "$AFTER_BACKDROP"
demo export "$project" before "$masters/before.mp4"
demo export "$project" after "$masters/hero.mp4" --background "$HERO_BACKDROP" --keys

say "4/5 Web encodes and posters"
duration() { ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$1"; }
if ffmpeg -hide_banner -encoders 2>/dev/null | grep -q ' libx264 '; then
  # Re-encode only: the pictures are the pipeline's. BT.709 limited range, like the masters.
  encode() { # <in> <out> [filter graph producing [v]]
    local graph=()
    [ -n "${3:-}" ] && graph=(-filter_complex "$3" -map "[v]")
    ffmpeg -loglevel error -y -i "$1" ${graph[@]+"${graph[@]}"} -an -c:v libx264 -preset slow -crf "$CRF" -profile:v high -pix_fmt yuv420p \
      -g 120 -colorspace bt709 -color_primaries bt709 -color_trc bt709 -color_range tv -movflags +faststart "$2"
  }
  encode "$masters/after.mp4" "$web/after.mp4"
  encode "$masters/before.mp4" "$web/before.mp4"
  # Loop seam: drop the first XFADE seconds and dissolve the last XFADE seconds into them. Both
  # ends are zoomed out with the pointer at rest in the same spot, so only the new card fades.
  len="$(duration "$masters/hero.mp4")"
  offset="$(awk -v l="$len" -v x="$XFADE" 'BEGIN { printf "%.4f", l - 2 * x }')"
  encode "$masters/hero.mp4" "$web/hero.mp4" \
    "[0:v]split[a][b];[a]trim=start=$XFADE,setpts=PTS-STARTPTS[main];[b]trim=end=$XFADE,setpts=PTS-STARTPTS[head];[main][head]xfade=transition=fade:duration=$XFADE:offset=$offset[v]"
else
  echo "  ffmpeg has no libx264: using the pipeline masters as they are (larger files, hero loop not cross-faded)"
  cp "$masters/after.mp4" "$masters/before.mp4" "$masters/hero.mp4" "$web/"
fi

# JPEG (JFIF) is BT.601 full range; convert explicitly or greens come out too bright.
poster() { # <video> <time> <out>
  local q
  for q in 3 4 5 6 7 8 10 12 15; do
    ffmpeg -loglevel error -y -ss "$2" -i "$1" -frames:v 1 \
      -vf "scale=in_color_matrix=bt709:in_range=tv:out_color_matrix=bt601:out_range=pc" -color_range pc -q:v "$q" "$3"
    [ "$(wc -c <"$3")" -le "$POSTER_MAX_BYTES" ] && return 0
  done
  echo "  warning: $3 is still over $POSTER_MAX_BYTES bytes at q=$q"
}
poster "$web/after.mp4" "$SPLIT_POSTER_AT" "$web/after-poster.jpg"
poster "$web/before.mp4" "$SPLIT_POSTER_AT" "$web/before-poster.jpg"
poster "$web/hero.mp4" "$HERO_POSTER_AT" "$web/hero-poster.jpg"

# The split needs both clips the same size and length.
probe() { ffprobe -v error -select_streams v:0 -show_entries stream=width,height,nb_frames,r_frame_rate -of csv=p=0 "$1"; }
[ "$(probe "$web/before.mp4")" = "$(probe "$web/after.mp4")" ] || die "before.mp4 and after.mp4 differ: $(probe "$web/before.mp4") vs $(probe "$web/after.mp4")"

if [ -z "${NO_COPY:-}" ]; then
  say "5/5 Copying into site/public/media"
  for f in hero before after; do
    cp "$web/$f.mp4" "$web/$f-poster.jpg" "$media/"
  done
else
  say "5/5 NO_COPY set: results are in $web"
fi
for f in hero before after; do
  printf '  %-7s %s, %.2f s, %.2f MB, poster %d KB\n' "$f" "$(probe "$web/$f.mp4" | cut -d, -f1,2 | tr , x)" \
    "$(duration "$web/$f.mp4")" "$(awk -v b="$(wc -c <"$web/$f.mp4")" 'BEGIN { print b / 1e6 }')" "$(($(wc -c <"$web/$f-poster.jpg") / 1024))"
done
