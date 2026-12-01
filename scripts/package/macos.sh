#!/usr/bin/env bash
# Builds Dollyscope.app and a drag-to-Applications DMG in dist/.
#
#   scripts/package/macos.sh [--universal] [--skip-build]
#
# --universal   build arm64 + x86_64 and lipo them (release builds); default is this Mac's arch.
# --skip-build  reuse the binaries already in target/.
#
# Signing (optional; without it the app is ad-hoc signed and Gatekeeper warns on first open):
#   MACOS_SIGN_IDENTITY   "Developer ID Application: Your Name (TEAMID)" (in the login or CI keychain)
# Notarization (optional, needs signing): either a keychain profile made with
#   `xcrun notarytool store-credentials`  -> MACOS_NOTARY_PROFILE
# or App Store Connect API key values     -> MACOS_NOTARY_KEY (path to .p8), MACOS_NOTARY_KEY_ID, MACOS_NOTARY_ISSUER
#
# FFmpeg comes from $FFMPEG_DIR (default third_party/ffmpeg/current): its dylibs go into
# Contents/Frameworks, where the binary's @rpath finds them.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$root"

universal=0
skip_build=0
for arg in "$@"; do
  case "$arg" in
    --universal) universal=1 ;;
    --skip-build) skip_build=1 ;;
    *) echo "unknown option $arg" >&2; exit 2 ;;
  esac
done

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
build_number="${BUILD_NUMBER:-$(git rev-list --count HEAD 2>/dev/null || echo 1)}"
ffmpeg="${FFMPEG_DIR:-$root/third_party/ffmpeg/current}"
ffmpeg="$(cd "$ffmpeg" && pwd -P)"
export FFMPEG_DIR="$ffmpeg"
export DOLLYSCOPE_PACKAGING=1
export MACOSX_DEPLOYMENT_TARGET=13.0

host_arch="$(uname -m)"
if [ "$universal" = 1 ]; then
  targets=(aarch64-apple-darwin x86_64-apple-darwin)
  arch_label="universal"
else
  if [ "$host_arch" = arm64 ]; then targets=(aarch64-apple-darwin); arch_label="arm64"; else targets=(x86_64-apple-darwin); arch_label="x86_64"; fi
fi

if [ "$skip_build" = 0 ]; then
  for t in "${targets[@]}"; do
    rustup target add "$t" >/dev/null 2>&1 || true
    cargo build --release --locked -p dollyscope-app --target "$t"
  done
fi

dist="$root/dist"
app="$dist/Dollyscope.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$app/Contents/Frameworks"

bins=()
for t in "${targets[@]}"; do bins+=("target/$t/release/dollyscope"); done
if [ "${#bins[@]}" -gt 1 ]; then
  lipo -create "${bins[@]}" -output "$app/Contents/MacOS/Dollyscope"
else
  cp "${bins[0]}" "$app/Contents/MacOS/Dollyscope"
fi

# CFBundleShortVersionString must be numeric (1.0.0); the full version (1.0.0-beta.1) goes in the
# Get Info string.
sed -e "s/@VERSION@/${version%%-*}/" -e "s/@BUILD@/$build_number/" -e "s/@FULLVERSION@/$version/" packaging/macos/Info.plist.in > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist" >/dev/null
cp packaging/icons/macos/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
printf 'APPL????' > "$app/Contents/PkgInfo"

# FFmpeg: real files only (follow the version symlinks), named as the binary's load commands expect.
for lib in $(otool -L "$app/Contents/MacOS/Dollyscope" | awk '/@rpath\/lib(av|sw)/ {print $1}' | sed 's#@rpath/##'); do
  cp -L "$ffmpeg/lib/$lib" "$app/Contents/Frameworks/$lib"
done
# FFmpeg libraries load each other through @rpath too; give them one that finds their siblings.
for f in "$app/Contents/Frameworks/"*.dylib; do
  for dep in $(otool -L "$f" | awk '/@rpath\/lib(av|sw)/ {print $1}' | sed 's#@rpath/##'); do
    [ -f "$app/Contents/Frameworks/$dep" ] || cp -L "$ffmpeg/lib/$dep" "$app/Contents/Frameworks/$dep"
  done
  install_name_tool -add_rpath @loader_path "$f" 2>/dev/null || true
done

# Licenses and the source offer travel with the binary.
mkdir -p "$app/Contents/Resources/licenses"
cp "$ffmpeg/COPYING.LGPLv2.1" "$app/Contents/Resources/licenses/FFmpeg-COPYING.LGPLv2.1"
cp "$ffmpeg/BUILDINFO.txt" "$app/Contents/Resources/licenses/FFmpeg-BUILDINFO.txt"
[ -f THIRD_PARTY_NOTICES.md ] && cp THIRD_PARTY_NOTICES.md "$app/Contents/Resources/licenses/"
[ -f EULA.md ] && cp EULA.md "$app/Contents/Resources/licenses/"

# Sign inside-out. Without an identity, ad-hoc sign (required on Apple silicon after install_name_tool).
identity="${MACOS_SIGN_IDENTITY:--}"
sign_flags=(--force --sign "$identity")
if [ "$identity" != "-" ]; then sign_flags+=(--options runtime --timestamp); fi
for f in "$app/Contents/Frameworks/"*.dylib; do codesign "${sign_flags[@]}" "$f"; done
codesign "${sign_flags[@]}" --entitlements packaging/macos/entitlements.plist "$app/Contents/MacOS/Dollyscope"
codesign "${sign_flags[@]}" --entitlements packaging/macos/entitlements.plist "$app"
codesign --verify --deep --strict "$app"

# The app must start from its bundle with nothing but system libraries and its own Frameworks.
if otool -L "$app/Contents/MacOS/Dollyscope" | grep -E '/(opt|usr/local)/|third_party' ; then
  echo "error: the binary links something outside the bundle" >&2; exit 1
fi

dmg="$dist/Dollyscope-$version-macos-$arch_label.dmg"
stage="$(mktemp -d)"
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
rm -f "$dmg"
hdiutil create -quiet -volname "Dollyscope" -srcfolder "$stage" -fs HFS+ -format UDZO -imagekey zlib-level=9 -ov "$dmg"
rm -rf "$stage"
if [ "$identity" != "-" ]; then codesign --force --sign "$identity" --timestamp "$dmg"; fi

notarize() {
  if [ -n "${MACOS_NOTARY_PROFILE:-}" ]; then
    xcrun notarytool submit "$dmg" --keychain-profile "$MACOS_NOTARY_PROFILE" --wait
  else
    xcrun notarytool submit "$dmg" --key "$MACOS_NOTARY_KEY" --key-id "$MACOS_NOTARY_KEY_ID" --issuer "$MACOS_NOTARY_ISSUER" --wait
  fi
  xcrun stapler staple "$dmg"
}
if [ "$identity" != "-" ] && { [ -n "${MACOS_NOTARY_PROFILE:-}" ] || [ -n "${MACOS_NOTARY_KEY:-}" ]; }; then
  notarize
else
  echo "note: not notarized (no Developer ID identity / notary credentials); Gatekeeper will ask people to confirm on first open"
fi

(cd "$dist" && shasum -a 256 "$(basename "$dmg")" > "$(basename "$dmg").sha256")
echo "built $dmg"
