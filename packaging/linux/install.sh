#!/bin/bash
set -eu
cd -- "$(dirname -- "$0")"
if [[ $(uname -m) != x86_64 || $EUID -eq 0 ]]; then echo "Запустите от обычного пользователя Linux x86_64"; exit 1; fi
if [[ -x ./ffmpeg && -x ./ffprobe && -d runtime ]]; then
  ./ffmpeg -version >/dev/null && ./ffprobe -version >/dev/null || exit 1
  bundled=1
else
  bundled=0
  for f in ffmpeg ffprobe; do command -v "$f" >/dev/null || { echo "Установите FFmpeg и FFprobe"; exit 1; }; done
fi
dir="$HOME/.local/opt/nwb-video"
menu="$HOME/.local/share/applications"
mkdir -p "$dir/licenses" "$menu"
if (( bundled )); then
  mkdir -p "$dir/runtime"
  cp -a runtime/. "$dir/runtime/"
  install -m755 ffmpeg ffprobe "$dir/"
fi
install -m755 nwb-video check-gpu.sh uninstall.sh "$dir/"
install -m644 heart.png README_EN.txt README_RU.txt "$dir/"
if [[ -f README_EN.md && -f README_RU.md ]]; then install -m644 README_EN.md README_RU.md "$dir/"; fi
install -m644 licenses/*.txt "$dir/licenses/"
cat >"$menu/nwb-video.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=NWB VIDEO
Exec="$dir/nwb-video"
Icon=$dir/heart.png
Terminal=false
Categories=AudioVideo;Video;
DESKTOP
echo "Готово. Откройте NWB VIDEO в меню приложений."
