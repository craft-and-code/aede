# Data-image audio fixtures

This dedicated optical corpus sits outside the ordinary `tests/fixtures` music library so generic recursive scan tests do not ingest additional albums or deliberately unsupported images.

`generate.py` uses macOS `hdiutil makehybrid` to create ISO 9660, Joliet, UDF 1.02, bridge and unsupported UDF 1.50 images. It retains the existing `tests/fixtures/track.flac` bytes and an owned 441-frame stereo PCM16 WAV. Rock Ridge names and a two-extent FLAC variant are derived from the generated ISO directory records without changing audio payloads.

`sha256.json` records every image's size and digest. Routine tests read these checked-in images; they neither require `hdiutil` nor rewrite the corpus. The unsupported UDF image verifies an explicit refusal, not a fallback to another filesystem namespace.
