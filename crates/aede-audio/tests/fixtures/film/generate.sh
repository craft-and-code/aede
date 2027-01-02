#!/usr/bin/env bash
# Rebuild the fictional concert films used by the film chapter tests.
set -euo pipefail
cd "$(dirname "$0")"
cat > chapters.txt <<'META'
;FFMETADATA1
title=Example Concert
ARTIST=Example Artist
[CHAPTER]
TIMEBASE=1/1000
START=0
END=2000
title=First Song
[CHAPTER]
TIMEBASE=1/1000
START=2083
END=4500
title=Second Song
[CHAPTER]
TIMEBASE=1/1000
START=4501
END=11000
title=Chapter 03
META
# Disc copies carry plain AC-3 frames, without the encoder delay that a direct encode declares.
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "sine=frequency=300:beep_factor=4:sample_rate=48000:duration=11" \
  -c:a ac3 -b:a 64k -ac 1 sound.ac3
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "color=black:size=32x32:rate=25:duration=11" -i sound.ac3 -i chapters.txt \
  -map 0:v -map 1:a -map_metadata 2 -map_chapters 2 \
  -c:v mpeg2video -g 250 -b:v 8k -c:a copy -fflags +bitexact concert.mkv
# A second sound track with other speakers, as films often carry; only the first one plays.
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "anullsrc=channel_layout=stereo:sample_rate=48000:duration=1" \
  -c:a ac3 -b:a 96k other.ac3
sed -i.bak 's/^title=Second Song$/title=Zażółć/' chapters.txt
ffmpeg -hide_banner -loglevel error -y \
  -f lavfi -i "color=black:size=32x32:rate=25:duration=11" -i sound.ac3 -i chapters.txt -i other.ac3 \
  -map 0:v -map 1:a -map 3:a -map_metadata 2 -map_chapters 2 \
  -c:v mpeg4 -g 250 -b:v 8k -c:a copy -fflags +bitexact concert.mp4
rm chapters.txt chapters.txt.bak sound.ac3 other.ac3
