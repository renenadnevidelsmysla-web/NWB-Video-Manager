#!/bin/bash
set -euo pipefail
out=NWB_VIDEO_11_2_0_Linux_x86_64
mkdir -p "$out/licenses"
cp -a runtime "$out/"
cp packaging/linux/* assets/icons/heart.png target/release/nwb-video "$out/"
cp README_EN.md README_RU.md "$out/"
cp assets/fonts/*.txt "$out/licenses/"
for file in ffmpeg ffprobe; do install -m755 packaging/media-wrapper "$out/$file"; done
chmod +x "$out"/*.sh
(
  export HOME=$(mktemp -d)
  cd "$out"
  ./install.sh
  cd "$HOME/.local/opt/nwb-video"
  test -s README_EN.txt && test -s README_RU.txt
  ./ffmpeg -version | grep 'ffmpeg version 9.1'
  ./ffmpeg -v error -f lavfi -i testsrc2 -frames:v 4 -c:v mpeg4 "$HOME/test.mkv"
  ./ffprobe -v error -show_streams "$HOME/test.mkv" | grep codec_name=mpeg4
  ./uninstall.sh
  test ! -e "$HOME/.local/opt/nwb-video/runtime"
)
tar czf "$out.tar.gz" "$out"
