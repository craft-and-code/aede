#!/usr/bin/env bash
# Regenerate synthetic AC-3/E-AC-3 streams and independently decoded references.
# Requires FFmpeg; the committed files were produced by FFmpeg 9.1.
set -euo pipefail
cd "$(dirname "$0")"
stream() { # name layout channels codec bitrate container
    local tones=""
    for ((i = 0; i < $3; i++)); do
        # LFE, the fourth channel of 5.1, keeps only low frequencies.
        local hertz=$((300 + 170 * i))
        if (($3 == 6 && i == 3)); then hertz=60; fi
        tones+="${tones:+|}0.$((i + 1))*sin(2*PI*$hertz*t)"
    done
    ffmpeg -v error -y -f lavfi -i "aevalsrc=$tones:s=48000:d=0.128:c=$2" \
        -c:a "$4" -b:a "$5" -bitexact -metadata title="Example" "$1.$6"
    ffmpeg -v error -y -i "$1.$6" -c:a pcm_s16le -f s16le "$1.pcm"
}
stream stereo stereo 2 ac3 192k mka
stream surround "5.1(side)" 6 ac3 448k mka
stream enhanced "5.1(side)" 6 eac3 448k mp4
stream enhanced-stereo stereo 2 eac3 192k mka
# Other speaker layouts: tests recognize each channel by its tone alone.
stream mode1 mono 1 ac3 128k mka
stream mode3 "3.0" 3 eac3 256k mka
stream mode4 "3.0(back)" 3 ac3 256k mka
stream mode5 "4.0" 4 eac3 384k mka
stream mode6 "quad(side)" 4 ac3 384k mka
stream mode7 "5.0(side)" 5 eac3 448k mka
rm mode?.pcm
