#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
version="${NWB_FFMPEG_VERSION:-8.0.4}"
name="${NWB_CANDIDATE:-}"
[[ "$version" =~ ^[0-9]+\.[0-9]+(\.[0-9]+)?$ && "$name" =~ ^candidate\.[[:alnum:]]+$ ]] || { echo "Usage: recheck_ffmpeg.bat candidate.qJDNZD"; exit 1; }
stage="$PWD/.ffmpeg-build/$version/$name"
mkdir -p "$PWD/vendor"
dest="$PWD/vendor/ffmpeg-minimal"
[[ -f "$stage/bin/ffmpeg.exe" && -f "$stage/bin/ffprobe.exe" && -d "$stage/licenses" && -f "$stage/bin/fonts.conf" ]] || { echo "Incomplete or missing candidate: $stage"; exit 1; }
echo "Checking $stage"
base="$PWD/vendor/ffmpeg/bin/ffmpeg.exe"
if [[ -n "${NWB_REFERENCE:-}" ]]; then base="$(cygpath -u "$NWB_REFERENCE")"; fi
bash scripts/check_ffmpeg.sh "$stage/bin/ffmpeg.exe" "$stage/bin/ffprobe.exe" "$stage/report" "$base"
if [[ -e "$dest" ]]; then
  echo "Existing vendor/ffmpeg-minimal preserved. Rename it and retry."
  exit 1
fi
touch "$stage/validated.ok" "$stage/hardware-5.1.ok"
mv -T "$stage" "$dest"
echo "Installed. Run build_minimal_windows.bat"
