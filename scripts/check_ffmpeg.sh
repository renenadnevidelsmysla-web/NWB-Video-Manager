#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
source "$(dirname "${BASH_SOURCE[0]}")/ffmpeg-components.sh"
NWB_EXTERNAL_VMAF="$(realpath "$(dirname "${BASH_SOURCE[0]}")/vmaf_v0.6.1.json")"
# Usage: check_ffmpeg.sh <candidate ffmpeg> <candidate ffprobe> <report dir> [baseline ffmpeg]
F="$(realpath "$1")"; P="$(realpath "$2")"; R="$(realpath -m "$3")"
BASE="${4:-}"
mkdir -p "$R"
# Build tooling is never required by the executables. On Windows, test with a
# stripped PATH to ensure all non-system runtime DLLs are really beside them.
run_candidate() {
  if [[ "${MSYSTEM:-}" == UCRT64 ]]; then
    local system_dir bin_dir fonts_conf
    system_dir="$(cygpath -u "${SystemRoot:-C:\\Windows}")/System32"
    bin_dir="$(dirname "$F")" || return 1
    fonts_conf="$(cygpath -w "$bin_dir/fonts.conf")" || return 1
    PATH="$bin_dir:$system_dir" FONTCONFIG_FILE="$fonts_conf" MSYS2_ARG_CONV_EXCL='*' "$@"
  else "$@"; fi
}
run_candidate "$F" -version > "$R/version.txt" 2>&1
run_candidate "$P" -version > "$R/ffprobe-version.txt" 2>&1
for kind in encoders decoders filters muxers demuxers codecs hwaccels; do
  run_candidate "$F" -hide_banner "-$kind" > "$R/$kind.txt" 2>&1
done
# Parse component names, not human-readable descriptions or flag legends.
# awk interval syntax is available in MSYS2 gawk; use explicit fixed prefix.
awk '$1 ~ /^[VAS][.A-Z][.A-Z][.A-Z][.A-Z][.A-Z]/ && $2 != "=" {print $2}' "$R/encoders.txt" | sort -u > "$R/encoder-names.txt"
awk '{for(i=2;i<=NF;i++) if($i ~ /^[AVN|]+->[AVN|]+$/ && $(i-1) ~ /^[a-zA-Z0-9_]+$/) {print $(i-1); break}}' "$R/filters.txt" | sort -u > "$R/filter-names.txt"
format_names() { awk '{sub(/\r$/, "")} $1 ~ /^[DE.d]+$/ && $2 != "=" && $2 !~ /^-+$/ {n=split($2,a,","); for(i=1;i<=n;i++)print a[i]}' "$1" | sort -u; }
codec_names() { awk '{sub(/\r$/, "")} $1 ~ /^D[.E][VASDT][.A-Z][.A-Z][.A-Z]/ && $2 != "=" {print $2}' "$1" | sort -u; }
format_names "$R/muxers.txt" > "$R/muxer-names.txt"
format_names "$R/demuxers.txt" > "$R/demuxer-names.txt"
codec_names "$R/codecs.txt" > "$R/decoder-codecs.txt"
missing=0
require_names() {
  local file="$1"; shift
  local name
  for name in "$@"; do
    if ! grep -Fxq "$name" "$file"; then printf 'MISSING %s: %s\n' "$(basename "$file")" "$name" >&2; missing=1; fi
  done
}
require_names "$R/encoder-names.txt" "${ENCODERS[@]}"
require_names "$R/filter-names.txt" "${FILTERS[@]}"
require_names "$R/muxer-names.txt" mp4 mov image2 null rawvideo s16le matroska
run_candidate "$F" -hide_banner -protocols | tr -d "\r" | grep -E "^ *pipe *$" > "$R/pipe.txt" || missing=1
require_names "$R/decoder-codecs.txt" "${DECODER_CODECS[@]}"
require_names "$R/demuxer-names.txt" "${DEMUXERS[@]}"
tr -d '\r' < "$R/hwaccels.txt" > "$R/hwaccel-names.txt"
require_names "$R/hwaccel-names.txt" cuda
awk '$1 ~ /^[VAS][.A-Z][.A-Z][.A-Z][.A-Z][.A-Z]/ {print $2}' "$R/decoders.txt" | sort -u > "$R/decoder-names.txt"
require_names "$R/decoder-names.txt" h264_cuvid hevc_cuvid av1_cuvid
[[ "$missing" == 0 ]] || exit 1
# Compare codec IDs, not alternative implementations (e.g. native vs libdav1d).
if [[ -n "$BASE" && -f "$BASE" ]]; then
  BASE="$(realpath "$BASE")"
  "$BASE" -hide_banner -codecs > "$R/baseline-codecs.txt" 2>&1
  "$BASE" -hide_banner -demuxers > "$R/baseline-demuxers.txt" 2>&1
elif [[ -s "$R/baseline-codecs.txt" && -s "$R/baseline-demuxers.txt" ]]; then
  echo "Reusing the baseline inventory from this candidate report."
else
  echo "Missing baseline. Pass the previous ffmpeg.exe as second argument to recheck_ffmpeg.bat." >&2
  exit 2
fi
  codec_names "$R/baseline-codecs.txt" > "$R/baseline-decoder-codecs.txt"
  format_names "$R/baseline-demuxers.txt" > "$R/baseline-demuxer-names.txt"
  [[ -s "$R/baseline-decoder-codecs.txt" && -s "$R/baseline-demuxer-names.txt" ]] || exit 2
  comm -23 "$R/baseline-decoder-codecs.txt" "$R/decoder-codecs.txt" > "$R/missing-input-codecs.txt"
  comm -23 "$R/baseline-demuxer-names.txt" "$R/demuxer-names.txt" > "$R/missing-input-formats.txt"
  if [[ -s "$R/missing-input-codecs.txt" || -s "$R/missing-input-formats.txt" ]]; then
    known_codecs="adpcm_circus adpcm_citrix adpcm_ima_escape adpcm_ima_hvqm2 adpcm_ima_hvqm4 adpcm_ima_magix adpcm_ima_pda adpcm_n64 adpcm_psxc adpcm_rhetorex ahx astc avs2 avs3 codec2 dvb_teletext evc imm6 jpegxs pcm_dvda pcm_pamf rw2 webp_anim"
    known_formats="astc avisynth hxvs jpeg_mpf jpegxs_pipe ktx lcevc mvr rw2_pipe vapoursynth webp_anim"
    for kind in codecs formats; do
      list=known_$kind
      printf '%s\n' ${!list} | sort -u > "$R/known-$kind.txt"
      comm -23 "$R/missing-input-$kind.txt" "$R/known-$kind.txt" > "$R/new-$kind.txt"
    done
    if [[ -s "$R/new-codecs.txt" || -s "$R/new-formats.txt" ]]; then
      echo "New missing components. Check $R/new-*.txt" | tee "$R/coverage-verdict.txt" >&2
      cat "$R/new-codecs.txt" "$R/new-formats.txt" >&2
      exit 2
    fi
    echo "Only known differences accepted." > "$R/coverage-verdict.txt"
  else
    echo "No missing listed baseline codec IDs or demuxer aliases." > "$R/coverage-verdict.txt"
  fi
echo "Component and baseline checks passed."
# Run software-only functional test even on a machine without NVIDIA.
# Files stay in a private report subdirectory; tests don't touch real videos.
T="$R/smoke"; mkdir -p "$T"; cd "$T"
ff() { run_candidate "$F" -hide_banner -loglevel error -y "$@"; }
probe() { run_candidate "$P" -v error "$@"; }
ff -f lavfi -i testsrc2=size=320x180:rate=10 -f lavfi -i sine=frequency=440:sample_rate=48000 -t 1 -c:v mpeg4 -c:a aac source.mp4
echo "Testing audio mix"
ff -i source.mp4 -i source.mp4 -filter_complex '[0:a]afftdn=nr=12:nf=-40:tn=1:gs=5,volume=-6dB,alimiter=limit=0.5:attack=5:release=100:level=0:latency=1[a];[1:a]volume=-12dB[b];[a][b]amix=inputs=2:duration=longest:normalize=0,alimiter=limit=0.98:level=0:latency=1[m]' -map '[m]' -c:a aac -f matroska mix.mka
probe -select_streams a -show_entries stream=codec_name -of csv=p=0 mix.mka | grep -q 'aac'
echo "Testing audio delay, LUFS and lossless extraction"
ff -i source.mp4 -map 0:a:0 -c:a copy -f matroska original.mka
ff -i original.mka -af 'adelay=150:all=1,loudnorm=I=-16:TP=-1.5:LRA=11,aresample=48000' -c:a aac -f matroska processed.mka
probe -v error -select_streams a -show_entries stream=codec_name -of csv=p=0 processed.mka | grep -q aac
# 4.5: actually load the metrics and default VMAF model, test editor filters.
cp "$NWB_EXTERNAL_VMAF" ./vmaf_v0.6.1.json
for metric in ssim libvmaf; do
  metric_filter=ssim=shortest=1
  if [[ $metric == libvmaf ]]; then metric_filter=libvmaf=model=path=vmaf_v0.6.1.json:shortest=1; fi
  echo "Testing $metric"
  run_candidate "$F" -hide_banner -nostats -loglevel info -i source.mp4 -i source.mp4 -filter_complex "[0:v][1:v]${metric_filter}[out]" -map '[out]' -an -threads:v 1 -c:v rawvideo -f null - 2>"$R/$metric.log" || { cat "$R/$metric.log" >&2; exit 1; }
done
grep -q 'All:' "$R/ssim.log"
grep -q 'VMAF score:' "$R/libvmaf.log"
ff -i source.mp4 -vf 'cropdetect=24:2:0:skip=0,crop=300:160:10:10,transpose=clock,hflip,setpts=(PTS-STARTPTS)/1.25' -af 'atempo=1.25' -c:v mpeg4 -c:a aac edited.mp4
ff -i source.mp4 -i source.mp4 -filter_complex '[0:V:0]format=rgb24[a];[1:V:0]format=rgb24[b];[a][b]hstack=shortest=1[out]' -map '[out]' -an -threads:v 1 -frames:v 1 -c:v rawvideo -f rawvideo pipe:1 > split.rgb
[[ "$(wc -c < split.rgb)" -eq 345600 ]]
# Player pipes after a seek: packed RGB and 40 ms stereo PCM.
ff -ss 0.2 -i source.mp4 -map 0:V:0 -an -vf 'scale=160:90:flags=bilinear,setsar=1,fps=25:round=up' -pix_fmt rgb24 -threads:v 1 -frames:v 1 -c:v rawvideo -f rawvideo pipe:1 > frame.rgb
ff -ss 0.2 -i source.mp4 -map 0:a:0 -vn -af 'aresample=48000:async=1:first_pts=0' -ac 2 -ar 48000 -t 0.04 -c:a pcm_s16le -f s16le pipe:1 > audio.pcm
[[ $(wc -c < frame.rgb) -eq 43200 && $(wc -c < audio.pcm) -eq 7680 ]]
echo 'RGB24 and PCM seek passed' > "$R/player.txt"
printf '1\n00:00:00,000 --> 00:00:00,800\nTest\n' > test.srt
ff -i source.mp4 -i test.srt -map 0 -map 1:s -c copy -c:s mov_text withsubs.mp4
ff -i withsubs.mp4 -map 0:s:0 -c:s subrip -f srt extracted.srt
grep -q Test extracted.srt
cat > test.ass <<'ASS' 
[Script Info]
ScriptType: v4.00+
PlayResX: 320
PlayResY: 180
[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,1,2,10,10,10,1
[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:00.80,Default,,0,0,0,,Test
ASS
ff -i source.mp4 -an -frames:v 1 -pix_fmt rgb24 -c:v rawvideo -f rawvideo plain.rgb
for kind in ass srt; do
  renderer=subtitles; if [[ "$kind" == ass ]]; then renderer=ass; fi
  ff -i source.mp4 -an -vf "$renderer=filename='test.$kind'" -frames:v 1 -pix_fmt rgb24 -c:v rawvideo -f rawvideo "burn-$kind.rgb"
  if cmp -s plain.rgb "burn-$kind.rgb"; then echo "Missing rendered text: $kind" >&2; exit 1; fi
  ff -i source.mp4 -itsoffset 0.1 -i "test.$kind" -map 0:v:0 -map 1:s:0 -c copy -f matroska "sub-$kind.mkv"
  ff -i "sub-$kind.mkv" -map 0:s:0 -c:s copy -f "$kind" "extract.$kind"
  test -s "extract.$kind"
  probe -select_streams s:0 -show_entries stream=codec_name -of csv=p=0 "sub-$kind.mkv" | tr -d '\r' | grep -Ex 'ass|subrip' > "$R/sub-$kind.txt"
done
ff -display_rotation 90 -i source.mp4 -c copy rotated.mp4
ff -i rotated.mp4 -map 0:V:0 -frames:v 1 -vf 'scale=180:320,setsar=1' preview.png
ff -i rotated.mp4 -map 0:V:0 -frames:v 1 -vf 'scale=50:90,setsar=1,pad=160:90:(ow-iw)/2:(oh-ih)/2:black' -q:v 5 thumb.jpg
# Use a native Windows font copied into cwd to avoid drive-letter escaping.
FONT=""
if [[ "${MSYSTEM:-}" == UCRT64 ]]; then FONT="$(cygpath -u "${SystemRoot:-C:\\Windows}")/Fonts/arial.ttf"; fi
[[ -f "$FONT" ]] || FONT="/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
[[ -f "$FONT" ]] || { echo "Test font not found" >&2; exit 1; }
cp "$FONT" test-font.ttf
ff -i rotated.mp4 -i source.mp4 -i preview.png \
  -filter_complex "[0:V:0]setpts=PTS-STARTPTS,scale=180:320,setsar=1,fps=10,format=yuv420p,settb=AVTB[v0];[1:V:0]setpts=PTS-STARTPTS,scale=180:102,setsar=1,pad=180:320:(ow-iw)/2:(oh-ih)/2:black,fps=10,format=yuv420p,settb=AVTB[v1];[v0][v1]concat=n=2:v=1:a=0,drawtext=fontfile=test-font.ttf:text=NWB:fontsize=16:x=5:y=5:fontcolor=white[vout];[0:a:0]asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:channel_layouts=mono,apad=whole_dur=1,atrim=0:1[a0];[1:a:0]asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:channel_layouts=mono,apad=whole_dur=1,atrim=0:1[a1];[a0][a1]concat=n=2:v=0:a=1,volume=-3dB[aout]" \
  -map '[vout]' -map '[aout]' -c:v:0 mpeg4 -c:a aac -map 2:v:0 -c:v:1 mjpeg -pix_fmt:v:1 yuvj420p -disposition:v:1 attached_pic -metadata:s:v:0 rotate=0 -movflags +faststart result.mp4
[[ "$(probe -select_streams V:0 -show_entries stream=width,height -of csv=p=0 result.mp4 | tr -d '\r')" == "180,320" ]]
[[ "$(probe -select_streams a:0 -show_entries stream=codec_name -of csv=p=0 result.mp4 | tr -d '\r')" == "aac" ]]
probe -show_entries stream_disposition=attached_pic -of csv=p=0 result.mp4 | tr -d '\r' | grep -Fxq 1
echo "CPU pipeline smoke test passed." > "$R/cpu-smoke.txt"
# The driver may not expose AV1 encode on older NVIDIA cards. Record each
# real test separately, never claim hardware passed from component listings.
if ff -i source.mp4 -an -c:v hevc_nvenc -preset p5 -rc vbr -cq 23 -b:v 0 hevc.mp4 > "$R/gpu-hevc.log" 2>&1; then
  echo 'HEVC NVENC: PASS' > "$R/gpu-verdict.txt"
else echo 'HEVC NVENC: FAILED/UNAVAILABLE' > "$R/gpu-verdict.txt"; fi
if [[ -s hevc.mp4 ]] && ff -hwaccel cuda -hwaccel_output_format cuda -i hevc.mp4 -an -vf 'scale_cuda=160:90:format=nv12:interp_algo=lanczos' -c:v hevc_nvenc scaled.mp4 > "$R/gpu-cuda.log" 2>&1; then
  echo 'NVDEC + scale_cuda + NVENC: PASS' >> "$R/gpu-verdict.txt"
else echo 'NVDEC + scale_cuda + NVENC: FAILED/UNAVAILABLE' >> "$R/gpu-verdict.txt"; fi
if ff -i source.mp4 -an -c:v av1_nvenc -preset p5 -rc vbr -cq 23 -b:v 0 av1.mp4 > "$R/gpu-av1.log" 2>&1; then
  echo 'AV1 NVENC: PASS' >> "$R/gpu-verdict.txt"
else echo 'AV1 NVENC: FAILED/UNAVAILABLE' >> "$R/gpu-verdict.txt"; fi
for enc in hevc_qsv av1_qsv hevc_amf av1_amf; do
  if [[ "$enc" == *_qsv ]]; then
    opts=(-preset medium -global_quality 28 -b:v 0)
  else
    qp=28
    if [[ "$enc" == av1_amf ]]; then qp=140; fi
    opts=(-quality balanced -rc cqp -qp_i "$qp" -qp_p "$qp")
  fi
  if ff -f lavfi -i testsrc2=size=1280x720:rate=30,format=nv12 -frames:v 4 -an -c:v "$enc" -pix_fmt +nv12 "${opts[@]}" "$enc.mp4" > "$R/gpu-$enc.log" 2>&1; then
    echo "$enc PASS" >> "$R/gpu-verdict.txt"
  else
    echo "$enc FAILED/UNAVAILABLE" >> "$R/gpu-verdict.txt"
  fi
done
cat "$R/gpu-verdict.txt"
# Reports retain logs but no big test media.
cd "$R"; rm -rf -- "$T"
