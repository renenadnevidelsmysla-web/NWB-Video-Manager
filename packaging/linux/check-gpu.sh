#!/bin/bash
set -eu
cd -- "$(dirname -- "$0")"
if [[ ${NWB_SYSTEM_FFMPEG:-0} != 1 && -x ./ffmpeg && -x ./ffprobe ]] &&
   ./ffmpeg -version >/dev/null && ./ffprobe -version >/dev/null; then
  export PATH="$PWD:$PATH"
fi
if command -v nvidia-smi >/dev/null; then
  nvidia-smi --query-gpu=name,driver_version --format=csv || true
fi
for tool in ffmpeg ffprobe; do
 command -v "$tool" || { echo "Отсутствует $tool"; exit 1; }
 "$tool" -version | head -1
done
node=${NWB_VAAPI_DEVICE:-/dev/dri/renderD128}
echo "VA-API: $node"
ls -l /dev/dri/renderD* 2>/dev/null || true
list=$(ffmpeg -hide_banner -encoders)
ok=0
for api in nvenc qsv amf vaapi; do
 for v in hevc av1; do
  c=${v}_$api
  if ! grep -qw "$c" <<< "$list"; then echo "$c — нет в FFmpeg"; continue; fi
  for bits in 8 10; do
   fmt=nv12; device=(); upload=
   [[ $api == nvenc ]] && fmt=yuv420p
   [[ $bits == 10 ]] && fmt=p010le
   pix=+$fmt
   case "$api" in
    nvenc) opts=(-preset p5 -rc vbr -cq 28 -b:v 0);;
    qsv) opts=(-preset slow -global_quality 28 -b:v 0);;
    amf) q=28; [[ $v == av1 ]] && q=140; opts=(-quality balanced -rc cqp -qp_i "$q" -qp_p "$q");;
    vaapi) device=(-vaapi_device "$node"); upload=,hwupload; pix=vaapi
        opts=(-rc_mode CQP -qp 28)
        [[ $v == av1 ]] && opts=(-rc_mode CQP -global_quality 140);;
   esac
   printf '%s %s bit: ' "$c" "$bits"
   if timeout -k 2 10 ffmpeg "${device[@]}" -nostdin -v error -f lavfi -i "testsrc2=size=1280x720:rate=30,format=$fmt$upload" -frames:v 4 -an -c:v "$c" -pix_fmt "$pix" "${opts[@]}" -f null -; then echo OK; ok=$((ok+1)); else echo 'Ошибка'; fi
  done
 done
done
echo "Успешных режимов: $ok"
