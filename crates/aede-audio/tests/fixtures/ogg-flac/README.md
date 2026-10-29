# Owned Ogg FLAC corpus

These files contain original synthetic signals, never a commercial recording. `generate.py` reuses the existing owned mono FLAC and format-parity PCM24/PCM32 signals, encodes Ogg FLAC with Xiph FLAC 1.5.0, and creates independent FFmpeg 9.0 `f32le` references. The mono input includes an original 2×2 PNG and generic tags. No media program is required by tests or product decoding.

| File | Original source | Count per channel |
| --- | --- | --- |
| mono16.oga | 44.1 kHz, mono PCM16 | 44,100 |
| surround24.oga | 48 kHz, six-channel PCM24 | 10,001 |
| stereo32.oga | 96 kHz, correlated stereo PCM32 | 1,031 |

`.oga.f32` files are interleaved float32 little-endian independent references. `sha256.json` records all retained media bytes. The tests check catalogue STREAMINFO/tags/artwork, genuine integer PCM precision, source duration, unchanged bytes and exact decoded samples. Additional constructed Ogg tests cover unknown mapping-header count and unknown total samples without turning a metadata read into an integrity verdict.
