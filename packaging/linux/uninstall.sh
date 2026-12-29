#!/bin/bash
set -eu
dir="$HOME/.local/opt/nwb-video"
rm -f -- "$HOME/.local/share/applications/nwb-video.desktop" "$dir"/{nwb-video,check-gpu.sh,uninstall.sh,README_EN.txt,README_RU.txt,README_EN.md,README_RU.md,heart.png} "$dir"/licenses/{LICENSE-CJK,LICENSE-Noto,NOTICE}.txt
if [[ -f "$dir/runtime/.nwb-files" && ! -L "$dir/runtime" ]]; then
  while IFS= read -r item; do
    [[ "$item" =~ ^(lib/|bin/|licenses/)?[a-zA-Z0-9_+.-]+$ ]] && rm -f -- "$dir/runtime/$item"
  done <"$dir/runtime/.nwb-files"
  rm -f -- "$dir/runtime/.nwb-files" "$dir/ffmpeg" "$dir/ffprobe"
  rmdir "$dir/runtime"/{lib,bin,licenses} "$dir/runtime" 2>/dev/null || true
fi
rmdir "$dir/licenses" "$dir" 2>/dev/null || true
echo "Настройки, очередь и видео сохранены."
