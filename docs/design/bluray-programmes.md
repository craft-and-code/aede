# Blu-ray programmes

`aede-audio::bluray` reads decrypted `BDMV` folders. It parses playlists (`PLAYLIST/*.mpls`), demultiplexes one audio stream from the 192-byte transport packets of the named clips (`STREAM/*.m2ts`) and decodes linear PCM. It adds no dependency, extracts nothing and has no decryption code. Encrypted packets are refused.

## Source identity

The physical `AudioFile` is the playlist. Each chapter is a timed member of it, stored beside [data-image members](data-images.md) with filesystem `bluray`, a `chapter-NNN` coordinate and its programme-relative `start`/`end` in PCM frames. A member's size is the sum of its programme's clips, so opening a chapter detects a replaced clip even when the playlist is unchanged. Playback reopens the playlist and requires the same interval, format and size.

Catalogue format 5 is written only when a library has disc chapters. CUE catalogues keep format 4 and the others keep format 3, so earlier engines continue to read them.

The server decodes a chapter waveform on demand. A playlist timestamp alone cannot qualify a cached waveform for its audio clips.

Chapter checkpoints do not carry `cue_frames`: that persisted field is validated as CD sectors by existing engines.

## Selection rules

- A programme lasts at least 60 seconds and never repeats a clip. Looping menus fail the second rule.
- A playlist with the same clips, times and streams as an earlier one is the same programme.
- The first angle is used. Streams that need a second clip are ignored.
- Stereo LPCM is preferred, as the stereo area is for [SACD](sacd-catalogue.md).
- Trailing clips without the selected stream are dropped. A clip without it anywhere else is an error.

## Timing

Playlists count at 45 kHz and packets at 90 kHz. Chapter boundaries are rounded once on the programme clock, so adjacent chapters neither repeat nor lose a frame. After a seek, position comes from the packet timestamp; within a visit, packets less than a millisecond from contiguous are joined. Up to one second of absent audio is silent, as when a stream ends just before its picture. A longer gap, a missing packet or a changed format is an error, and a failed reader stays failed.

Seeking bisects the clip on the stream's own timestamps. It does not depend on the `CLIPINF` index.

## Picture playback by a client

`VideoDisc` describes the same programmes for a client that plays the picture itself: the clips in order with their start and duration, the chapters, and every audio and subtitle stream with its codec and language. A clip starts at the presentation time that its `CLIPINF` file states, because a player reports positions relative to it. The description opens no decoder. An encrypted disc is refused, and playlists that cannot be read are counted, not hidden.

## Evidence

FFmpeg-encoded clips cover 16-bit and 24-bit PCM in stereo, 5.1 and 7.1, compared sample by sample with FFmpeg's decoder; `tests/fixtures/bluray` retains the generators. Three 3-second chapter openings from a real 24-bit/96 kHz disc were also identical to FFmpeg's output, and every chapter of two such discs was read at its beginning and its exact end. That does not establish other authoring tools, 192 kHz discs, multi-clip seamless branching on a real disc, or Windows and Linux execution.
