# Original integer PCM32 vectors

The mono/stereo 96 kHz files contain 4,233 frames crossing the reader's 4,096-frame boundary. Their original signed values cycle through i32 endpoints, zero, ±1 and values adjacent to 2^24. Stereo channels use distinct offsets. `generate.py` writes the independent integer WAV vectors, encodes with reference flac 1.5.0, decodes to signed little-endian raw PCM and requires complete byte identity. The manifest records source PCM MD5/SHA-256, rate, count and valid precision. Tests read committed files; the reference executable is not required to run them.

These software source fixtures do not qualify a device, integer network route or physical capture. They contain generated mathematical signals, no private recordings.
