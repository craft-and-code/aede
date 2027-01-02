#!/usr/bin/env bash
# Regenerate the Blu-ray PCM clips and their independently decoded references.
# At 48 kHz every packet boundary has an exact 90-kHz timestamp. Requires FFmpeg; the committed files were produced by FFmpeg 9.1.
set -euo pipefail
cd "$(dirname "$0")"
clip() { # name layout channels rate sample-format raw-format seconds
    local tones=""
    for ((i = 0; i < $3; i++)); do
        tones+="${tones:+|}0.$((i + 1))*sin(2*PI*$((210 + 130 * i))*t)"
    done
    ffmpeg -v error -y -f lavfi -i "aevalsrc=$tones:s=$4:d=$7:c=$2" \
        -c:a pcm_bluray -sample_fmt "$5" -streamid 0:4352 -bitexact \
        -mpegts_m2ts_mode 1 -f mpegts "$1.m2ts"
    ffmpeg -v error -y -i "$1.m2ts" -c:a "pcm_$6" -f "$6" "$1.pcm"
}
clip stereo24 stereo 2 48000 s32 s32le 0.1
clip surround16 "5.1(side)" 6 48000 s16 s16le 0.05
clip surround71 "7.1" 8 48000 s16 s16le 0.05
