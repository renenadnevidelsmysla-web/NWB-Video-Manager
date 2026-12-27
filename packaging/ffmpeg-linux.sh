#!/bin/bash
set -euo pipefail
out="$PWD/runtime"
work=$(mktemp -d)
cd "$work"
curl -fLsS --retry 4 https://ffmpeg.org/releases/ffmpeg-9.1.tar.xz -o ff.tar.xz
curl -fLsS --retry 4 https://github.com/FFmpeg/nv-codec-headers/archive/refs/tags/n13.0.19.0.tar.gz -o nv.tgz
sha256sum -c <<'HASH'
1a4d394ae63d190a526cd052eb4415c156b5c5e2df37efab41a7de0b8fde2433  ff.tar.xz
86d15d1a7c0ac73a0eafdfc57bebfeba7da8264595bf531cf4d8db1c22940116  nv.tgz
HASH
tar xf nv.tgz
tar xf ff.tar.xz
make -C nv-codec-headers-n13.0.19.0 install PREFIX="$work/deps"
export PKG_CONFIG_PATH="$work/deps/lib/pkgconfig"
pkg-config --exact-version=13.0.19.0 ffnvcodec
git clone --filter=blob:none --sparse --depth 1 -b v1.5.3 https://github.com/GPUOpen-LibrariesAndSDKs/AMF.git amf
git -C amf sparse-checkout set amf/public/include
test "$(git -C amf rev-parse HEAD)" = 57ee0cfb0e1a08d9041f77435653794c1b012be0
ln -s "$work/amf/amf/public/include" "$work/deps/include/AMF"
git clone --depth 1 -b v3.0.0 https://github.com/Netflix/vmaf.git
meson setup build vmaf/libvmaf --prefix="$work/deps" --libdir=lib --buildtype=release -Denable_tests=false -Denable_docs=false
ninja -C build install
cd ffmpeg-9.1
./configure --prefix="$out" --disable-debug --disable-doc --disable-ffplay --disable-autodetect  --enable-shared --disable-static --enable-amf --extra-cflags="-I$work/deps/include" --enable-libvpl --enable-vaapi --enable-libdrm  --enable-ffnvcodec --enable-nvenc --enable-nvdec --enable-cuvid --enable-cuda-llvm --nvcc=clang  '--nvccflags=--cuda-gpu-arch=sm_52 -O2' --enable-libvmaf --enable-libass --enable-libfreetype  --enable-libfontconfig --enable-libharfbuzz --enable-libfribidi --enable-libdav1d --enable-zlib  --enable-bzlib --enable-lzma --enable-libxml2 || { tail -100 ffbuild/config.log; exit 1; }
make -j"$(nproc)" >build.log
make install >install.log
export LD_LIBRARY_PATH="$out/lib:$work/deps/lib"
mkdir "$out/licenses"
cp COPYING.LGPLv2.1 "$out/licenses/FFmpeg.txt"
cp ../vmaf/LICENSE "$out/licenses/VMAF.txt"
cp -L "$work"/deps/lib/libvmaf.so.* "$out/lib/"
ldd "$out/bin/ffmpeg" >libs
while read -r name arrow path rest; do
  case "$name" in
    libc.so.*|libm.so.*|libdl.so.*|libpthread.so.*|librt.so.*|libgcc_s.so.*|libstdc++.so.*) continue;;
  esac
  if [[ $arrow == '=>' && $path == /* && $path != "$out/"* ]]; then
    cp -L "$path" "$out/lib/$name"
    pkg=$(dpkg-query -S "$path" 2>/dev/null | head -1 | cut -d: -f1 || :)
    if [[ -f /usr/share/doc/$pkg/copyright ]]; then cp "/usr/share/doc/$pkg/copyright" "$out/licenses/$pkg.txt"; fi
  fi
done <libs
cd "$out"
rm -rf include share lib/pkgconfig
export LD_LIBRARY_PATH="$out/lib"
bin/ffprobe -version
bin/ffmpeg -encoders >encoders.txt
for e in hevc_amf av1_amf hevc_nvenc av1_nvenc hevc_vaapi av1_vaapi hevc_qsv av1_qsv; do grep -w "$e" encoders.txt; done
bin/ffmpeg -filters >filters.txt
for f in subtitles drawtext scale_cuda libvmaf afftdn; do grep -w "$f" filters.txt; done
bin/ffmpeg -v error -f lavfi -i testsrc2 -frames:v 4 -f null -
find . ! -type d ! -name .nwb-files -printf '%P\n' > .nwb-files
