# Synthetic fixtures

These media files are isolated from `../fixtures`, the fixed catalogue used by CLI and core regression snapshots. Adding a tag-writing fixture must not change that reference library.

`tag-edit-video.mp4` is an original, half-second 32×32 blue H.264 frame programme with a generated 440 Hz AAC tone. It contains no third-party media. Created with FFmpeg using `color=c=blue:s=32x32:r=4:d=0.5` and `sine=frequency=440:sample_rate=48000:duration=0.5`, libx264/yuv420p, AAC, `-shortest`, title `Synthetic tag fixture` and `-movflags +faststart`. Tag-edit tests verify the retained movie clock, original backup and a changed media-byte detection.

The additional original test movies use the same synthetic programme:

- `tag-edit-video.mkv`: copied H.264/AAC streams plus a second AAC stream, a half-second synthetic SRT caption and a plain-text synthetic attachment. Global title/artist/album/comment are fictional.
- `tag-edit-video.webm`: VP9 (`libvpx-vp9`) and stereo Opus (`libopus`).
- `tag-edit-video.avi`: MPEG-4 Part 2 (`mpeg4`) and stereo PCM16.
- `tag-edit-video.multichannel.mkv`: 32×32 blue H.264 at 8 fps for 0.25 s plus six distinct generated sine waves (220/330/440/110/550/660 Hz), encoded losslessly as FLAC PCM24 at 96 kHz, 5.1. It has the same fictional title/comment.

FFmpeg generated these assets; neither FFmpeg nor FFprobe is a product dependency. `tag-edit-video-packets.json` records independently inspected original first-packet positions, lengths and SHA-256 values for mutation tests. The source tags, targeted stream metadata, subtitles and attachment survive writes. The optional independent check in `tools/check-tag-video.py` compares every packet's encoded SHA-256, position, timing and complete stream descriptors, including codec initialization, precision, clock, speaker layout and attachment data.
