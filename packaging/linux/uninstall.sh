#!/bin/bash
set -eu
dir="$HOME/.local/opt/nwb-video"
rm -f -- "$HOME/.local/share/applications/nwb-video.desktop" "$dir"/{nwb-video,check-gpu.sh,uninstall.sh,README_RU.txt,heart.png} "$dir"/licenses/{LICENSE-CJK,LICENSE-Noto,NOTICE}.txt
rmdir "$dir/licenses" "$dir" 2>/dev/null || true
echo "Настройки, очередь и видео сохранены."
