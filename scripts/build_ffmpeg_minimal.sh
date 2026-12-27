#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
source "$ROOT/scripts/ffmpeg-components.sh"
[[ "${MSYSTEM:-}" == UCRT64 && "${MINGW_PREFIX:-}" == /ucrt64 ]] || { echo 'Run in MSYS2 UCRT64, not MSYS or MINGW64.' >&2; exit 1; }
if [[ "${1:-}" == --install-deps ]]; then
  pacman -S --needed make curl tar xz diffutils gawk coreutils \
    mingw-w64-ucrt-x86_64-gcc mingw-w64-ucrt-x86_64-binutils mingw-w64-ucrt-x86_64-nasm \
    mingw-w64-ucrt-x86_64-clang mingw-w64-ucrt-x86_64-pkgconf mingw-w64-ucrt-x86_64-ffnvcodec-headers \
    mingw-w64-ucrt-x86_64-vmaf mingw-w64-ucrt-x86_64-libvpl mingw-w64-ucrt-x86_64-amf-headers mingw-w64-ucrt-x86_64-libass mingw-w64-ucrt-x86_64-freetype mingw-w64-ucrt-x86_64-harfbuzz mingw-w64-ucrt-x86_64-fribidi \
    mingw-w64-ucrt-x86_64-fontconfig mingw-w64-ucrt-x86_64-zlib mingw-w64-ucrt-x86_64-bzip2 \
    mingw-w64-ucrt-x86_64-xz mingw-w64-ucrt-x86_64-libxml2 mingw-w64-ucrt-x86_64-dav1d
fi
for exe in gcc clang nasm make pkg-config objdump strip curl tar cygpath; do command -v "$exe" >/dev/null || { echo "Missing tool: $exe (run with --install-deps)" >&2; exit 1; }; done
clang --print-targets | grep -i nvptx >/dev/null || { echo 'Clang lacks NVPTX target; scale_cuda cannot be compiled.' >&2; exit 1; }
VERSION="${NWB_FFMPEG_VERSION:-8.0.4}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+(\.[0-9]+)?$ ]] || exit 1
# Dedicated workspace; no modifications to full vendor/ffmpeg or dist.
WORK="$ROOT/.ffmpeg-build/$VERSION"
mkdir -p "$WORK"; cd "$WORK"
# Pin the headers locally. Newer system versions may require post-Pascal drivers.
if [[ ! -f nv13.tar.gz ]]; then
  curl -fsSL --retry 3 https://github.com/FFmpeg/nv-codec-headers/archive/refs/tags/n13.0.19.0.tar.gz -o nv13.tar.gz
fi
echo '86d15d1a7c0ac73a0eafdfc57bebfeba7da8264595bf531cf4d8db1c22940116  nv13.tar.gz' | sha256sum -c -
tar xf nv13.tar.gz
make -C nv-codec-headers-n13.0.19.0 install PREFIX="$WORK/nv13"
export PKG_CONFIG_PATH="$WORK/nv13/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
pkg-config --exact-version=13.0.19.0 ffnvcodec
ARCHIVE="ffmpeg-$VERSION.tar.xz"
if [[ ! -f "$ARCHIVE" ]]; then curl --fail --location --proto '=https' --retry 3 "https://ffmpeg.org/releases/$ARCHIVE" -o "$ARCHIVE.part"; mv "$ARCHIVE.part" "$ARCHIVE"; fi
if [[ -n "${NWB_FFMPEG_SHA256:-}" ]]; then printf '%s  %s\n' "$NWB_FFMPEG_SHA256" "$ARCHIVE" | sha256sum -c -; fi
sha256sum "$ARCHIVE" > source-sha256.txt
if [[ ! -d "ffmpeg-$VERSION" ]]; then tar -xf "$ARCHIVE"; fi
SRC="$WORK/ffmpeg-$VERSION"; PREFIX="$WORK/install"
mkdir -p "$WORK/obj"
cd "$WORK/obj"
# Minimal output encoders and filters, but keep every available native input
# decoder, demuxer, parser, protocol and BSF. Keep lavfi for self-tests.
join_csv() { local IFS=,; echo "$*"; }
CFG=(--prefix="$PREFIX" --arch=x86_64 --target-os=mingw32 --cc=gcc --cxx=g++ --enable-shared --disable-static
     --disable-debug --disable-doc --disable-ffplay --disable-autodetect --enable-small
     --disable-encoders --enable-encoder="$(join_csv "${ENCODERS[@]/#mov_text/movtext}")"
     --disable-filters --enable-filter="$(join_csv "${FILTERS[@]}")"
     --disable-muxers --enable-muxer="$(join_csv "${MUXERS[@]}")"
     --enable-libvpl --enable-amf --enable-d3d11va --enable-dxva2 --enable-w32threads --enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-cuvid --enable-cuda-llvm --nvcc=clang
     "--nvccflags=--cuda-gpu-arch=sm_52 -O2"
     --enable-libvmaf --enable-libass --enable-libfreetype --enable-libharfbuzz --enable-libfribidi --enable-libfontconfig
     --enable-zlib --extra-libs=-lz --enable-bzlib --enable-lzma --enable-libxml2 --enable-libdav1d)
# Select optional input-only external libraries based on the user's actual baseline.
# Do not link redundant alternatives for codec IDs that have native decoders.
BASE="$ROOT/vendor/ffmpeg/bin/ffmpeg.exe"
if [[ -n "${NWB_REFERENCE:-}" ]]; then BASE="$(cygpath -u "$NWB_REFERENCE")"; fi
EXTRA_PKGS=()
if [[ -f "$BASE" ]]; then
  "$BASE" -hide_banner -decoders > "$WORK/baseline-decoders.txt" 2>&1
  "$BASE" -hide_banner -demuxers > "$WORK/baseline-demuxers.txt" 2>&1
  "$BASE" -hide_banner -protocols > "$WORK/baseline-protocols.txt" 2>&1
  optional() {
    local feature="$1" package="$2" token="$3"
    if grep -Eq "(^|[[:space:],])${token}([[:space:],]|$)" "$WORK"/baseline-{decoders,demuxers,protocols}.txt; then
      if pacman -Si "mingw-w64-ucrt-x86_64-$package" >/dev/null 2>&1 || pacman -Q "mingw-w64-ucrt-x86_64-$package" >/dev/null 2>&1; then
        EXTRA_PKGS+=("mingw-w64-ucrt-x86_64-$package")
        CFG+=("--enable-$feature")
        case "$feature" in
          libdavs2|libdvdnav|libdvdread) CFG+=(--enable-gpl);;
          libaribb24) CFG+=(--enable-version3);;
        esac
      else
        echo "Optional package not found: $package (baseline uses $token); coverage check will decide."
      fi
    fi
  }
  optional libjxl libjxl libjxl
  optional libgme libgme libgme
  optional libopenmpt libopenmpt libopenmpt
  optional libmodplug libmodplug libmodplug
  optional liblc3 liblc3 liblc3
  optional libilbc libilbc libilbc
  optional libaribcaption libaribcaption libaribcaption
  optional libaribb24 libaribb24 libaribb24
  optional libzvbi libzvbi libzvbi_teletextdec
  optional libdavs2 davs2 libdavs2
  optional libuavs3d uavs3d libuavs3d
  optional libbluray libbluray bluray
  optional libdvdnav libdvdnav dvdvideo
  optional libdvdread libdvdread dvdvideo
  optional libssh libssh sftp
  optional libsrt srt srt
  optional gnutls gnutls https
  if (("${#EXTRA_PKGS[@]}" > 0)); then
    pacman -S --needed "${EXTRA_PKGS[@]}"
  fi
fi
# Optional additional flags can be passed explicitly as argv, not eval.
if [[ "${1:-}" == --install-deps ]]; then shift; fi
CFG+=("$@")
printf '%q ' "$SRC/configure" "${CFG[@]}" > "$WORK/configure-command.txt"; printf '\n' >> "$WORK/configure-command.txt"
# Clean only our own configure/build prefix. Previous candidate stays untouched.
if [[ -f config.mak || -f ffbuild/config.mak ]]; then make distclean; fi
"$SRC/configure" "${CFG[@]}" 2>&1 | tee "$WORK/configure.log"
make -j"${NWB_BUILD_JOBS:-4}" 2>&1 | tee "$WORK/build.log"
rm -rf -- "$PREFIX"
make install 2>&1 | tee "$WORK/install.log"
# Staging is inside this private build directory; unique per attempt.
STAGE="$(mktemp -d "$WORK/candidate.XXXXXX")"; BIN="$STAGE/bin"; REPORT="$STAGE/report"
mkdir -p "$BIN" "$REPORT"
cp "$PREFIX/bin/ffmpeg.exe" "$PREFIX/bin/ffprobe.exe" "$BIN/"
shopt -s nullglob
dlls=("$PREFIX/bin/"*.dll); (("${#dlls[@]}" > 0)) || { echo 'Shared FFmpeg DLLs missing' >&2; exit 1; }
cp "${dlls[@]}" "$BIN/"
# Ensure the portable fontconfig DLL has a configuration even without MSYS2.
cat > "$BIN/fonts.conf" <<'EOF'
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
<fontconfig>
  <dir>WINDOWSFONTDIR</dir>
  <cachedir prefix="xdg">fontconfig</cachedir>
</fontconfig>
EOF
# PE import closure: copy only third-party DLLs actually imported by the
# executables and their recursive dependencies. Never copy Windows or NVIDIA
# driver system files; those are supplied by Windows / NVIDIA driver.
declare -A seen=() packages=()
queue=("$BIN/ffmpeg.exe" "$BIN/ffprobe.exe" "$BIN/"*.dll)
SYS="$(cygpath -u "${SystemRoot:-C:\\Windows}")/System32"
for ((i=0; i<${#queue[@]}; i++)); do
  f="${queue[i]}"; key="$(basename "$f" | tr '[:upper:]' '[:lower:]')"
  [[ ${seen[$key]+yes} ]] && continue
  seen[$key]=1
  objdump -p "$f" > "$REPORT/$key.imports.txt"
  while IFS= read -r dep; do
    dep="${dep%$'\r'}"; low="${dep,,}"
    [[ "$low" == api-ms-win-* || "$low" == ext-ms-win-* ]] && continue
    [[ -f "$BIN/$dep" ]] && continue
    if [[ -f "$MINGW_PREFIX/bin/$dep" ]]; then
      cp "$MINGW_PREFIX/bin/$dep" "$BIN/$dep"
      queue+=("$BIN/$dep")
      owner="$(pacman -Qoq "$MINGW_PREFIX/bin/$dep" 2>/dev/null || true)"
      [[ -z "$owner" ]] || packages[$owner]=1
    elif [[ -f "$SYS/$dep" || "$low" == nvcuda.dll || "$low" == nvencodeapi64.dll || "$low" == nvcuvid.dll ]]; then
      printf '%s\n' "$dep" >> "$REPORT/system-imports.txt"
    else
      echo "Missing imported DLL: $dep (from $f)" >&2; exit 1
    fi
  done < <(awk '/DLL Name:/ {print $3}' "$REPORT/$key.imports.txt")
done
# Strip FFmpeg binaries only (dependency DLLs already package-stripped).
strip --strip-unneeded "$BIN/ffmpeg.exe" "$BIN/ffprobe.exe"
for f in "${dlls[@]}"; do strip --strip-unneeded "$BIN/$(basename "$f")"; done
mkdir -p "$STAGE/licenses/ffmpeg"
cp "$SRC"/COPYING* "$STAGE/licenses/ffmpeg/"
for pkg in "${!packages[@]}"; do
  pacman -Q "$pkg" >> "$REPORT/runtime-packages.txt"
  mkdir -p "$STAGE/licenses/$pkg"
  while IFS= read -r path; do
    [[ -f "$path" ]] && cp "$path" "$STAGE/licenses/$pkg/" || true
  done < <(pacman -Qlq "$pkg" | grep '/share/licenses/' || true)
done
cp "$WORK/source-sha256.txt" "$WORK/configure-command.txt" "$REPORT/"
printf 'https://ffmpeg.org/releases/%s\n' "$ARCHIVE" > "$REPORT/source-url.txt"
pacman -Q > "$REPORT/build-packages.txt"
cp "$WORK/obj/ffbuild/config.log" "$REPORT/config.log"
cp "$WORK/obj/config.h" "$REPORT/config.h"
cp "$WORK/obj/config_components.h" "$REPORT/config_components.h"
# Write original and candidate binary sizes; do not promise a target MB.
du -sk "$BIN" > "$REPORT/candidate-size-KiB.txt"
if [[ -d "$ROOT/vendor/ffmpeg/bin" ]]; then du -sk "$ROOT/vendor/ffmpeg/bin" > "$REPORT/baseline-size-KiB.txt"; fi
echo "Candidate: $STAGE"
bash "$ROOT/scripts/check_ffmpeg.sh" "$BIN/ffmpeg.exe" "$BIN/ffprobe.exe" "$REPORT" "$BASE"
# Successful validation marker; install only into a new dedicated vendor tree.
touch "$STAGE/validated.ok" "$STAGE/hardware-5.1.ok"
mkdir -p "$ROOT/vendor"
DEST="$ROOT/vendor/ffmpeg-minimal"
if [[ -e "$DEST" ]]; then
  echo "Existing minimal bundle kept at $DEST; validated candidate is $STAGE."
  echo "Rename the old minimal folder yourself before promoting the new candidate."
else
  mv "$STAGE" "$DEST"
  echo "Validated minimal bundle: $DEST"
fi
