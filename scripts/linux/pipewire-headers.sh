#!/usr/bin/env bash
# Installs PipeWire 1.2.7's *headers* into third_party/pipewire with pkg-config files that link the
# system's libpipewire-0.3. The Rust `pipewire`/`libspa` crates need newer headers than Ubuntu
# 22.04's PipeWire 0.3.48, while building on 22.04 keeps the packages compatible with glibc 2.35
# distros. Linking the old system library means any function newer than 0.3.48 fails the build
# instead of failing on people's computers (the app only uses long-standing PipeWire calls).
#
#   scripts/linux/pipewire-headers.sh            # then: export PKG_CONFIG_PATH=$PWD/third_party/pipewire/lib/pkgconfig:$PKG_CONFIG_PATH
set -euo pipefail

VERSION="${PIPEWIRE_HEADERS_VERSION:-1.2.7}"
SHA256="${PIPEWIRE_HEADERS_SHA256:-e75568ed18bcbe75e9779af57cb9cc256fd7ebfaadc12bb347a0717055d1d3a9}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
out="$root/third_party/pipewire"
work="$root/target/pipewire-src"
mkdir -p "$work"

tarball="$work/pipewire-$VERSION.tar.gz"
if [ ! -f "$tarball" ]; then
  curl -fsSL --retry 3 -o "$tarball.part" "https://gitlab.freedesktop.org/pipewire/pipewire/-/archive/$VERSION/pipewire-$VERSION.tar.gz"
  mv "$tarball.part" "$tarball"
fi
actual="$( (command -v sha256sum >/dev/null && sha256sum "$tarball" || shasum -a 256 "$tarball") | cut -d' ' -f1)"
[ "$actual" = "$SHA256" ] || { echo "pipewire-$VERSION.tar.gz checksum mismatch ($actual)" >&2; rm -f "$tarball"; exit 1; }

rm -rf "$work/pipewire-$VERSION" "$out"
tar xzf "$tarball" -C "$work"
src="$work/pipewire-$VERSION"
mkdir -p "$out/include/pipewire-0.3/pipewire" "$out/include/spa-0.2" "$out/lib/pkgconfig"
cp -R "$src/spa/include/spa" "$out/include/spa-0.2/"
cp "$src"/src/pipewire/*.h "$out/include/pipewire-0.3/pipewire/"
cp -R "$src/src/pipewire/extensions" "$out/include/pipewire-0.3/pipewire/"
IFS=. read -r major minor micro <<<"$VERSION"
sed -e "s/@PIPEWIRE_VERSION_MAJOR@/$major/g" -e "s/@PIPEWIRE_VERSION_MINOR@/$minor/g" -e "s/@PIPEWIRE_VERSION_MICRO@/$micro/g" \
    -e "s/@PIPEWIRE_API_VERSION@/0.3/g" "$src/src/pipewire/version.h.in" > "$out/include/pipewire-0.3/pipewire/version.h"

cat > "$out/lib/pkgconfig/libspa-0.2.pc" <<PC
prefix=$out
includedir=\${prefix}/include
Name: libspa
Description: Simple Plugin API (PipeWire $VERSION headers)
Version: $VERSION
Cflags: -I\${includedir}/spa-0.2 -D_REENTRANT
PC
cat > "$out/lib/pkgconfig/libpipewire-0.3.pc" <<PC
prefix=$out
includedir=\${prefix}/include
Name: libpipewire
Description: PipeWire $VERSION headers, linked against the system libpipewire-0.3
Version: $VERSION
Requires: libspa-0.2
Libs: -lpipewire-0.3
Cflags: -I\${includedir}/pipewire-0.3 -D_REENTRANT
PC
grep -q '@' "$out/include/pipewire-0.3/pipewire/version.h" && { echo "version.h has unreplaced placeholders" >&2; exit 1; }
echo "PipeWire $VERSION headers -> $out (add $out/lib/pkgconfig to PKG_CONFIG_PATH)"
