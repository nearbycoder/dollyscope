#!/usr/bin/env bash
# Installs/unpacks each package in dist/ into a temporary place and runs `dollyscope --self-test`
# from there, proving the packaged binary starts and loads its bundled FFmpeg (no build-tree paths).
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
dist="$root/dist"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

check() { # <binary> [args...]
  local report="$tmp/report-$RANDOM.txt"
  # Keep the build tree's FFmpeg out of reach so only the packaged copy can load.
  env -u FFMPEG_DIR -u DYLD_LIBRARY_PATH -u LD_LIBRARY_PATH "$@" --self-test "$report"
  grep -q '^FFmpeg ' "$report" || { echo "self-test wrote no report" >&2; exit 1; }
  echo "--- $(head -1 "$report") via $1"; cat "$report"
}

case "$(uname -s)" in
  Darwin)
    for dmg in "$dist"/*.dmg; do
      mnt="$tmp/mnt"; mkdir -p "$mnt"
      hdiutil attach -nobrowse -readonly -mountpoint "$mnt" "$dmg" >/dev/null
      cp -R "$mnt/Dollyscope.app" "$tmp/"
      hdiutil detach "$mnt" >/dev/null
      codesign --verify --deep --strict "$tmp/Dollyscope.app"
      plutil -lint "$tmp/Dollyscope.app/Contents/Info.plist" >/dev/null
      check "$tmp/Dollyscope.app/Contents/MacOS/Dollyscope"
      lipo -archs "$tmp/Dollyscope.app/Contents/MacOS/Dollyscope"
      rm -rf "$tmp/Dollyscope.app"
    done
    ;;
  Linux)
    for deb in "$dist"/*.deb; do
      dpkg-deb --info "$deb" >/dev/null
      dpkg-deb -x "$deb" "$tmp/deb"
      check "$tmp/deb/usr/bin/dollyscope"
    done
    for img in "$dist"/*.AppImage; do
      chmod +x "$img"
      APPIMAGE_EXTRACT_AND_RUN=1 check "$img"
    done
    ;;
  MINGW*|MSYS*|CYGWIN*)
    for zip in "$dist"/*-portable.zip; do
      7z x -y -o"$(cygpath -w "$tmp/portable")" "$(cygpath -w "$zip")" >/dev/null
      check "$tmp/portable/Dollyscope/dollyscope.exe"
    done
    for setup in "$dist"/*-setup.exe; do
      dir="$tmp/installed"
      # NSIS: /S silent, /D= install dir (must be last, unquoted).
      cmd //c "$(cygpath -w "$setup") /S /D=$(cygpath -w "$dir")"
      for _ in $(seq 1 60); do [ -f "$dir/Uninstall.exe" ] && break; sleep 1; done
      check "$dir/dollyscope.exe"
      reg query 'HKCU\Software\Classes\dollyscope\shell\open\command' >/dev/null
      cmd //c "$(cygpath -w "$dir/Uninstall.exe") /S _?=$(cygpath -w "$dir")"
      [ ! -f "$dir/dollyscope.exe" ] || { echo "uninstall left the app behind" >&2; exit 1; }
    done
    ;;
esac
echo "packages OK"
