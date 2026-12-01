#!/usr/bin/env bash
# Builds a minimal, LGPL-only (v2.1+) shared FFmpeg for one target.
#
#   scripts/ffmpeg/build-ffmpeg.sh <target> [out-dir]
#
# targets: macos-arm64 | macos-x86_64 | macos-universal | linux-x86_64 | windows-x86_64 (mingw cross from Linux)
#
# Licensing: configured with --disable-gpl --disable-nonfree and without --enable-version3, so every
# library produced is LGPL-2.1-or-later. Only OS / hardware encoders are enabled for H.264 / HEVC
# (VideoToolbox, Media Foundation, NVENC, AMF, VA-API), so no software H.264/HEVC encoder ships.
# The one software video encoder is MJPEG (royalty-free baseline JPEG): recordings fall back to it
# on computers without a hardware H.264 encoder (see docs/openh264.md).
# The exact configure line is written to <out>/BUILDINFO.txt for the LGPL source offer.
set -euo pipefail

FFMPEG_VERSION="${FFMPEG_VERSION:-9.0.3}"
NV_CODEC_HEADERS_TAG="${NV_CODEC_HEADERS_TAG:-n13.0.19.0}"
AMF_TAG="${AMF_TAG:-v1.4.36}"
MACOS_MIN="${MACOS_MIN:-13.0}"

target="${1:?target required}"
root="$(cd "$(dirname "$0")/../.." && pwd)"
out="${2:-$root/third_party/ffmpeg/$target}"
work="${FFMPEG_WORK:-$root/target/ffmpeg-build}"
jobs="$( (command -v nproc >/dev/null && nproc) || sysctl -n hw.ncpu)"
mkdir -p "$work"

fetch_source() {
  local tarball="$work/ffmpeg-$FFMPEG_VERSION.tar.xz"
  if [ ! -f "$tarball" ]; then
    curl -fL --retry 3 -o "$tarball.part" "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz"
    mv "$tarball.part" "$tarball"
  fi
  echo "$tarball"
}

# Components shared by every target. Keep this list small: it is the whole surface we ship.
common_flags=(
  --disable-gpl --disable-nonfree
  --enable-shared --disable-static
  --disable-programs --disable-doc --disable-debug --disable-htmlpages --disable-manpages
  --disable-autodetect --disable-everything
  --disable-avdevice --disable-avfilter --disable-network
  --enable-avcodec --enable-avformat --enable-avutil --enable-swscale --enable-swresample
  --enable-decoder=h264,hevc,aac,pcm_s16le,pcm_f32le,pcm_s16be,mjpeg,png
  --enable-encoder=aac,pcm_s16le,png,mjpeg
  --enable-muxer=mp4,mov,matroska,wav,ipod
  --enable-demuxer=mov,matroska,wav,aac
  --enable-parser=h264,hevc,aac,mjpeg,png
  --enable-bsf=h264_mp4toannexb,hevc_mp4toannexb,extract_extradata,aac_adtstoasc,h264_metadata,hevc_metadata
  --enable-protocol=file
)

nv_headers() {
  local dir="$work/nv-codec-headers-$NV_CODEC_HEADERS_TAG"
  if [ ! -d "$dir" ]; then
    git clone --depth 1 --branch "$NV_CODEC_HEADERS_TAG" https://github.com/FFmpeg/nv-codec-headers.git "$dir"
  fi
  make -C "$dir" PREFIX="$work/deps" install >/dev/null
}

amf_headers() {
  local dir="$work/amf-$AMF_TAG"
  if [ ! -d "$dir" ]; then
    git clone --depth 1 --branch "$AMF_TAG" --filter=blob:none --sparse https://github.com/GPUOpen-LibrariesAndSDKs/AMF.git "$dir"
    git -C "$dir" sparse-checkout set amf/public/include
  fi
  mkdir -p "$work/deps/include/AMF"
  cp -R "$dir/amf/public/include/"* "$work/deps/include/AMF/"
}

build_one() {
  local name="$1" prefix="$2"; shift 2
  local src; src="$(fetch_source)"
  local bdir="$work/build-$name"
  rm -rf "$bdir" && mkdir -p "$bdir"
  tar xf "$src" -C "$bdir" --strip-components=1
  ( cd "$bdir"
    echo "configure $*" > "$work/configure-$name.txt"
    ./configure --prefix="$prefix" "${common_flags[@]}" "$@" || { tail -50 ffbuild/config.log; exit 1; }
    make -j"$jobs" >/dev/null
    make install >/dev/null
  )
  {
    echo "FFmpeg $FFMPEG_VERSION (https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz)"
    echo "License: LGPL-2.1-or-later (built with --disable-gpl --disable-nonfree, no --enable-version3)"
    echo "Built by scripts/ffmpeg/build-ffmpeg.sh for $name"
    echo "Configure flags: ${common_flags[*]} $*"
  } > "$prefix/BUILDINFO.txt"
  cp "$bdir/COPYING.LGPLv2.1" "$prefix/COPYING.LGPLv2.1"
}

case "$target" in
  macos-arm64|macos-x86_64)
    arch="${target#macos-}"
    clang_arch="$arch"; [ "$arch" = "arm64" ] || clang_arch="x86_64"
    extra=()
    if [ "$(uname -m)" != "$clang_arch" ]; then extra+=(--enable-cross-compile --target-os=darwin); fi
    build_one "$target" "$out" \
      --arch="$arch" --cc="clang -arch $clang_arch" \
      --extra-cflags="-mmacosx-version-min=$MACOS_MIN" --extra-ldflags="-mmacosx-version-min=$MACOS_MIN" \
      --install-name-dir=@rpath \
      --enable-pthreads --enable-videotoolbox --enable-audiotoolbox \
      --enable-encoder=h264_videotoolbox,hevc_videotoolbox,aac_at \
      --enable-hwaccel=h264_videotoolbox,hevc_videotoolbox \
      ${extra[@]+"${extra[@]}"}
    ;;
  macos-universal)
    "$0" macos-arm64 "$work/out-macos-arm64"
    "$0" macos-x86_64 "$work/out-macos-x86_64"
    rm -rf "$out" && mkdir -p "$out/lib"
    cp -R "$work/out-macos-arm64/include" "$out/include"
    cp "$work/out-macos-arm64/BUILDINFO.txt" "$out/BUILDINFO.txt"
    cp "$work/out-macos-arm64/COPYING.LGPLv2.1" "$out/"
    for f in "$work/out-macos-arm64/lib/"*.dylib; do
      b="$(basename "$f")"
      if [ -L "$f" ]; then cp -P "$f" "$out/lib/$b"; else lipo -create "$f" "$work/out-macos-x86_64/lib/$b" -output "$out/lib/$b"; fi
    done
    mkdir -p "$out/lib/pkgconfig"
    for pc in "$work/out-macos-arm64/lib/pkgconfig/"*.pc; do
      sed "s#$work/out-macos-arm64#$out#g" "$pc" > "$out/lib/pkgconfig/$(basename "$pc")"
    done
    ;;
  linux-x86_64)
    nv_headers
    export PKG_CONFIG_PATH="$work/deps/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
    build_one "$target" "$out" \
      --arch=x86_64 --enable-pthreads \
      --extra-ldflags="-Wl,-rpath,\$\$ORIGIN" \
      --enable-vaapi --enable-libdrm --enable-ffnvcodec --enable-nvenc --enable-nvdec \
      --enable-encoder=h264_vaapi,hevc_vaapi,h264_nvenc,hevc_nvenc \
      --enable-hwaccel=h264_vaapi,hevc_vaapi,h264_nvdec,hevc_nvdec \
      --extra-cflags="-I$work/deps/include"
    ;;
  windows-x86_64)
    nv_headers
    amf_headers
    export PKG_CONFIG_PATH="$work/deps/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
    build_one "$target" "$out" \
      --arch=x86_64 --target-os=mingw32 --cross-prefix=x86_64-w64-mingw32- --enable-cross-compile \
      --pkg-config=pkg-config \
      --enable-w32threads \
      --enable-mediafoundation --enable-d3d11va --enable-dxva2 \
      --enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-amf \
      --enable-encoder=h264_mf,hevc_mf,aac_mf,h264_nvenc,hevc_nvenc,h264_amf,hevc_amf \
      --enable-hwaccel=h264_d3d11va,hevc_d3d11va,h264_dxva2,hevc_dxva2,h264_nvdec,hevc_nvdec \
      --extra-cflags="-I$work/deps/include" \
      --extra-ldflags="-static-libgcc -Wl,-Bstatic -lwinpthread -Wl,-Bdynamic"
    # MSVC import libraries from the .def files FFmpeg writes for each DLL.
    if command -v x86_64-w64-mingw32-dlltool >/dev/null; then
      for def in "$work/build-$target"/lib*/*.def; do
        [ -f "$def" ] || continue
        lib="$(basename "$(dirname "$def")")"   # libavcodec
        dll="$(ls "$out/bin/${lib#lib}"-*.dll | head -1)"
        x86_64-w64-mingw32-dlltool -d "$def" -D "$(basename "$dll")" -l "$out/lib/${lib#lib}.lib" -m i386:x86-64
      done
    fi
    ;;
  *) echo "unknown target $target" >&2; exit 2 ;;
esac

echo "FFmpeg $FFMPEG_VERSION ($target) -> $out"
