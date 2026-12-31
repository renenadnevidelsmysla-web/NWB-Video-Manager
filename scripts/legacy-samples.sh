#!/usr/bin/env bash
# Generate short inputs with the system FFmpeg; the application bundle reads them.
set -eu
mkdir -p "$1/VIDEO_TS"
cd "$1/VIDEO_TS"
for spec in VOB:dvd:mpeg2video:ac3 VRO:vob:mpeg2video:mp2 DAT:vcd:mpeg1video:mp2 \
    M2P:mpeg:mpeg2video:mp2 M2V:mpeg2video:mpeg2video:none ASF:asf:wmv2:wmav2 \
    XVID:avi:mpeg4:mp3 F4V:f4v:libx264:aac 3GPP:3gp:h263:aac QT:mov:mjpeg:pcm_s16le \
    RM:rm:rv10:ac3 MTS:mpegts:mpeg2video:mp2 M2TS:mpegts:mpeg2video:ac3 DIF:dv:dvvideo:none; do
    IFS=: read -r ext fmt v a <<< "$spec"
    size=352x288
    case "$ext" in VOB|VRO|DIF) size=720x576;; esac
    audio=(-c:a "$a")
    if [ "$a" = none ]; then audio=(-an); fi
    ffmpeg -y -v error -f lavfi -i "testsrc2=s=$size:r=25" -f lavfi -i sine=r=44100 \
        -t 1 -c:v "$v" -threads 1 "${audio[@]}" -f "$fmt" "Клип.$ext"
done
