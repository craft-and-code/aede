# Original format qualification corpus

All audio is generated test material; no third-party recording is included. Tests consume these bytes without invoking media executables. Source audio and tags remain unchanged during decoding.

`generate.py` records the source construction and test-only commands. Encoders used for this snapshot: FFmpeg 9.0.2 (PCM/ALAC/AAC/FLAC/Opus and container muxing), macOS AudioToolbox through FFmpeg `aac_at` (HE-AAC v1 profile 4 / v2 profile 28), WavPack 5.9.0 and Monkey’s Audio SDK 13.43. A separately built mppenc 1.16 produces SV7. Encoded byte-for-byte reproducibility can depend on encoder/platform builds, container timestamps and codec seeds; review changes against original PCM and independent reference decoding before replacing hashes.

The normal signal has 10,001 frames at 48 kHz, stereo or six channels. Each signed PCM32 sample is `int(0.25 * 2147483647 * sin(2π * (997 + 431 * channel) * frame / 48000))`. The frequencies distinguish every channel. PCM/WAV/AIFF/AIFC/ALAC and ordinary lossless formats are compared with independent FFmpeg little-endian interleaved `.f32` references. Integer conversion/quantization follows the source encoder. Modern APE multichannel and MACF are beyond FFmpeg's admitted APE profiles: their reference is the independently decoded original PCM WAV, not output from the implementation under test. The `.wv`/`.wvc` correction pairs likewise compare every sample to that original PCM. `corrected384` reinterprets the same source integers at 384 kHz and covers a custom WavPack clock whose metadata is carried only by the base stream.

HE files compare against independently decoded **container-declared** playable PCM. AudioToolbox/FFmpeg may retain encoder tail silence in that declared window; no missing original-input duration is guessed. The tests require matching output counts and at most 2e-6 absolute AAC sample error. Matroska Opus permits 2e-4 against FFmpeg's independent Opus implementation (observed maximum about 1.82e-4); this tolerance does not allow a sample shift or changed length. Vorbis and Musepack also permit 2e-4; original lossless comparisons permit only 1.2e-7 for float conversion rounding.

`stereo-vorbis.mka` remuxes the repository's owned libvorbis 1.3.7 `aede-core/tests/playback_fixtures/vorbis-stereo-10001.ogg`; its source/encoder are retained alongside that fixture. AAC MKA preserves explicit codec delay and final block discard padding. WebM Opus verifies exact sample count after Opus pre-skip and final padding. FLAC/ALAC/PCM MKA cover codec identity, original properties and sample interleaving.

`stereo-sv7.mpc` uses the first 9,601 frames, converted to PCM16. mppenc 1.16 is obtained from [the Debian source archive](https://deb.debian.org/debian/pool/main/m/mppenc/mppenc_1.16.orig.tar.gz), upstream MD5 `4be0bbb97dd960d26c3459f20550549f`. Its historical Apple/PPC endian assumption was corrected to the compiler's actual byte order in the **temporary reference build only**. FFmpeg's SV7 decoder retains a 481-frame synthesis prefix: reference generation crops it and retains the next 9,601 frames. The production reference library supplies the original playable length; no ad hoc trim is added to production.

`stereo32.flac` contains 1,031 stereo PCM32 frames at 96 kHz, encoded with reference FLAC 1.5.0 mid/side selection. Left is `((frame * 104729 * 251) % 2**32) - 2**31`, right is `-left-1`. The retained `.s32le` original matches independent FFmpeg decoding exactly. The playback regression verifies both original sample values and the original STREAMINFO MD5. No float reference substitutes for the integer integrity check.

`sha256.json` records every retained encoded and PCM byte file. These tools are development references, not product dependencies. No decoder, SDK executable or external media process is installed by the product.

The six-channel ALAC cookie explicitly carries Apple's MPEG_5_1_D layout.
`generate.py::alac_layout` inserts that declaration from the owned input's
known roles and updates MP4 extents/offsets; it does not derive roles from an
unlabelled channel count. Decoding never changes user files.

`generate_matroska.py` adds three-, four- and eight-channel Vorbis references
using the repository's libvorbis encoder (now accepting 1–8 channels). It also
rewrites the first original Opus SimpleBlock as a BlockGroup with -2 ms signed
DiscardPadding. Its independent PCM oracle removes another 96 frames after
FFmpeg's Opus pre-skip; this checks addition rather than overlapping crops.
The multichannel Vorbis references require at most 2e-6 error (observed below
8e-8) and expose residue classification reuse across different block lengths.
The separate coupling-vector regression checks reverse dependent steps.
Compile the test encoder against libvorbis/libogg, then provide its path as
`generate.py --vorbis-encoder ... --ape-sdk ... --mppenc ...`; the main generator
runs the additional Matroska generator before writing the final hash manifest.

The second review adds `stereo-pcm8.mka` and `stereo-pcm8-be.mka`. Matroska
requires **unsigned** samples at eight bits for both integer byte orders; the
big-endian mapping retains the same one-byte audio and independently decoded
little-endian oracle. `stereo-mp2.mka` qualifies the existing untrimmed MPEG
Layer II path: the generator removes CodecDelay and obsolete offsets/CRCs,
without changing compressed packets, and the independent `mp2float` decoder
retains all 10,368 coded PCM frames (216 ms). This does not promise original
input length or MPEG container trim support. The float decoder avoids using
FFmpeg's default fixed-point/PCM16 reconstruction as a higher-precision oracle.

`stereo-opus-full-tail.webm` changes the existing final BlockGroup padding to
the complete 20-ms Opus packet. Independent FFmpeg PCM retains exactly 9,288
frames and matches the original reference prefix. The native decoder must
consume that valid packet and reach clean EOF, while a separate control still
rejects additional audible packets after the declared playable end.

`generate_adts.py` remuxes the owned `surround-aac.m4a` LC access units into
`surround-lc.aac`. Its independent FFmpeg float reference retains all 11 coded
units (11,264 frames at 48 kHz, six channels), including encoder delay/tail;
it is not the MP4 edit window or the original 10,001-frame input. The same
access units with the MPEG-2 ID produce `surround-lc-mpeg2.aac`; independent
FFmpeg PCM is verified byte-identical to the MPEG-4 reference before removing
the temporary duplicate oracle. Tests also wrap owned copies in ID3v2/v1,
check stable transport properties and refuse missing final payload bytes.
The main generator runs this helper before writing the hash manifest.

`generate_channel_edges.py` adds LC AAC indexed configurations 7, 11, 12 and 14
at 48 kHz with 10,001 playable frames. Each input channel is a distinct sine at
`521 + 307 * channel` Hz, amplitude 0.2; LFE (channel 3) instead uses 83 Hz so
the encoder's LFE filter does not erase its identity. The declared layouts are
7.1(wide), 6.1(back), 7.1 and 5.1.2(back). FFmpeg writes configuration 0/PCE for
7.1(wide), so `wide-aac.mka` replaces only its initialization with indexed
configuration 7 (`11 b8`); the front SCE/CPE/CPE, rear CPE and LFE access units
remain unchanged. This does not qualify arbitrary PCE streams. Every AAC oracle
uses FFmpeg 9.0.2 `-strict strict` to preserve normative front-wide order instead
of its legacy configuration-7 compatibility convention. The other three cases
retain their encoder-produced M4A configuration and edits. The same helper adds
`stereo-float32.mka` and `stereo-float64.mka` from the existing owned stereo FLAC.
Independent FFmpeg float decoding supplies all six `.f32` references. The main
generator runs this helper before writing the hash manifest.
