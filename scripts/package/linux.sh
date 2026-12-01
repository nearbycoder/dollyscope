#!/usr/bin/env bash
# Builds the Linux packages in dist/: a .deb and an AppImage (x86_64).
#
#   scripts/package/linux.sh [--skip-build]
#
# Build on the oldest distro you support (CI uses Ubuntu 22.04, glibc 2.35). Needs dpkg-deb, curl
# and patchelf; downloads appimagetool on first use. FFmpeg comes from $FFMPEG_DIR (default
# third_party/ffmpeg/current) and is installed into lib/dollyscope next to bin/.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

skip_build=0
for arg in "$@"; do
  case "$arg" in
    --skip-build) skip_build=1 ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
ffmpeg="${FFMPEG_DIR:-$root/third_party/ffmpeg/current}"
ffmpeg="$(cd "$ffmpeg" && pwd -P)"
export FFMPEG_DIR="$ffmpeg"
export DOLLYSCOPE_PACKAGING=1

if [ "$skip_build" = 0 ]; then
  cargo build --release --locked -p dollyscope-app
fi
bin="target/release/dollyscope"

dist="$root/dist"
work="$root/target/linux-package"
rm -rf "$work"
stage="$work/stage"
mkdir -p "$stage/usr/bin" "$stage/usr/lib/dollyscope" "$stage/usr/share/applications" "$stage/usr/share/metainfo" "$stage/usr/share/doc/dollyscope" "$dist"

install -m 0755 "$bin" "$stage/usr/bin/dollyscope"
strip --strip-unneeded "$stage/usr/bin/dollyscope" || true

# FFmpeg: copy exactly the sonames the binary (and FFmpeg itself) needs.
needed() { readelf -d "$1" | sed -n 's/.*(NEEDED).*\[\(lib\(av\|sw\)[^]]*\)\]/\1/p'; }
queue=("$stage/usr/bin/dollyscope")
while [ "${#queue[@]}" -gt 0 ]; do
  f="${queue[0]}"; queue=("${queue[@]:1}")
  for so in $(needed "$f"); do
    if [ ! -f "$stage/usr/lib/dollyscope/$so" ]; then
      cp -L "$ffmpeg/lib/$so" "$stage/usr/lib/dollyscope/$so"
      chmod 0644 "$stage/usr/lib/dollyscope/$so"
      patchelf --set-rpath '$ORIGIN' "$stage/usr/lib/dollyscope/$so"
      queue+=("$stage/usr/lib/dollyscope/$so")
    fi
  done
done
# Only the packaged search paths: no build-machine directories.
patchelf --set-rpath '$ORIGIN/../lib/dollyscope' "$stage/usr/bin/dollyscope"

install -m 0644 packaging/linux/com.dollyscope.app.desktop "$stage/usr/share/applications/"
install -m 0644 packaging/linux/com.dollyscope.app.metainfo.xml "$stage/usr/share/metainfo/"
cp -R packaging/icons/linux/hicolor "$stage/usr/share/icons/" 2>/dev/null || { mkdir -p "$stage/usr/share/icons"; cp -R packaging/icons/linux/hicolor "$stage/usr/share/icons/hicolor"; }
cp "$ffmpeg/COPYING.LGPLv2.1" "$stage/usr/share/doc/dollyscope/FFmpeg-COPYING.LGPLv2.1"
cp "$ffmpeg/BUILDINFO.txt" "$stage/usr/share/doc/dollyscope/FFmpeg-BUILDINFO.txt"
[ -f THIRD_PARTY_NOTICES.md ] && cp THIRD_PARTY_NOTICES.md "$stage/usr/share/doc/dollyscope/"
[ -f LICENSE ] && cp LICENSE "$stage/usr/share/doc/dollyscope/"
cat > "$stage/usr/share/doc/dollyscope/copyright" <<EOF
Dollyscope $version — MIT License, see LICENSE.
Bundled FFmpeg libraries: LGPL-2.1-or-later, see FFmpeg-COPYING.LGPLv2.1 and FFmpeg-BUILDINFO.txt.
Other components: see THIRD_PARTY_NOTICES.md.
EOF

# ---------------------------------------------------------------- .deb
deb_root="$work/deb"
cp -a "$stage" "$deb_root"
mkdir -p "$deb_root/DEBIAN"
installed_kb="$(du -sk "$deb_root/usr" | cut -f1)"
cat > "$deb_root/DEBIAN/control" <<EOF
Package: dollyscope
Version: $version
Architecture: amd64
Maintainer: Dollyscope Contributors <https://github.com/nearbycoder/dollyscope>
Installed-Size: $installed_kb
Depends: libc6 (>= 2.35), libgcc-s1, libasound2 | libasound2t64, libpipewire-0.3-0 | libpipewire-0.3-0t64, libfontconfig1, libva2, libva-drm2, libdrm2, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcursor1, libxrandr2, libxi6, libwayland-client0 | libwayland-client0t64, libwayland-cursor0 | libwayland-cursor0t64
Recommends: libvulkan1, mesa-vulkan-drivers, xdg-desktop-portal, pipewire
Suggests: intel-media-va-driver | mesa-va-drivers
Section: video
Priority: optional
Homepage: https://nearbycoder.github.io/dollyscope-site/
Description: Screen recordings that look professionally edited
 Dollyscope records your screen and turns it into a polished demo: smooth
 zooms that follow your clicks and typing, a gliding cursor with click
 ripples, and cinematic backdrops. Every effect stays editable. Free,
 open source, and everything runs on your computer.
EOF
deb="$dist/dollyscope-linux-amd64.deb"
dpkg-deb --root-owner-group -Zxz --build "$deb_root" "$deb"

# ---------------------------------------------------------------- AppImage
appdir="$work/Dollyscope.AppDir"
cp -a "$stage" "$appdir"
cp packaging/linux/com.dollyscope.app.desktop "$appdir/com.dollyscope.app.desktop"
cp packaging/icons/linux/hicolor/256x256/apps/com.dollyscope.app.png "$appdir/com.dollyscope.app.png"
ln -sf com.dollyscope.app.png "$appdir/.DirIcon"
# Libraries most desktops already have. The AppImage carries copies but only uses one when the
# system lacks it, so the system's (matching its drivers and daemons) wins.
fallback="$appdir/usr/lib/dollyscope/fallback"
for so in libva.so.2 libva-drm.so.2 libpipewire-0.3.so.0 libasound.so.2; do
  src="$(/sbin/ldconfig -p | awk -v s="$so" '$1 == s && /x86-64/ {print $NF; exit}')"
  if [ -n "$src" ]; then mkdir -p "$fallback/$so"; cp -L "$src" "$fallback/$so/$so"; fi
done
cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
has_lib() { { /sbin/ldconfig -p 2>/dev/null || ldconfig -p 2>/dev/null; } | grep -q " $1 "; }
for dir in "$here"/usr/lib/dollyscope/fallback/*; do
  [ -d "$dir" ] || continue
  if ! has_lib "$(basename "$dir")"; then
    LD_LIBRARY_PATH="$dir${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
  fi
done
export LD_LIBRARY_PATH
exec "$here/usr/bin/dollyscope" "$@"
EOF
chmod 0755 "$appdir/AppRun"

tool="$root/target/appimagetool-x86_64.AppImage"
if [ ! -x "$tool" ]; then
  curl -fsSL -o "$tool" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
  chmod +x "$tool"
fi
appimage="$dist/Dollyscope-linux-x86_64.AppImage"
rm -f "$appimage"
ARCH=x86_64 "$tool" --appimage-extract-and-run --no-appstream "$appdir" "$appimage"

(cd "$dist" && for f in "$(basename "$deb")" "$(basename "$appimage")"; do sha256sum "$f" > "$f.sha256"; done)
echo "built $deb"
echo "built $appimage"
