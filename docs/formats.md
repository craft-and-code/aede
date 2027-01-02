# Formats and optional tools

Aède distinguishes reading a file's tags/container from decoding its audio for playback or analysis. A format in the catalog table is not automatically a native playback format. Original files and tags remain read-only.

## Supported formats: reading the library

The primary readers handle these containers:

| Container | Codecs | Tags | Duration from |
| --- | --- | --- | --- |
| FLAC | FLAC | Vorbis Comment, leading ID3v2 | STREAMINFO |
| MP3 | MPEG 1/2/2.5 layers I–III | ID3v2.2/2.3/2.4, ID3v1 | Xing / VBRI / constant bitrate |
| MP4 | ALAC, AAC, AC-3, E-AC-3 | iTunes atoms, freeform `----` | `mvhd` |
| Ogg | Vorbis, Opus, FLAC | Vorbis Comment, FLAC picture indication | FLAC STREAMINFO or codec-specific granule timing |
| DSF / DFF | Raw DSD, DST in DFF | Bounded ID3 | Source bits or counted DST frames |
| SACD ISO | Raw DSD or DST | Declared album/track text | Timed track list |
| Blu-ray folder | LPCM | None; the folder names the album | Playlist chapters |
| WAV | PCM | `LIST/INFO`, `id3 ` chunk | `fmt ` + `data` |
| AIFF / AIFC | PCM | `NAME`/`AUTH`, `ID3 ` chunk | `COMM` |
| Matroska / WebM | FLAC, ALAC, AAC, PCM, Vorbis, Opus, MPEG audio, AC-3 and E-AC-3 with `experimental-ac3` | Segment title, Matroska tags | Source clock / container duration |

Extensions: `.flac`, `.mp3`, `.m4a`, `.m4b`, `.mp4`, `.alac`, `.ogg`, `.oga`, `.opus`, `.wav`, `.wave`, `.aif`, `.aiff`, `.aifc`, `.mka`, `.mkv`, `.webm`, `.weba`, `.dsf`, `.dff`, `.iso`. Builds with `experimental-ac3` also scan `.m4v`. A `BDMV` folder is read through its playlists; see [Blu-ray folders](cli/scan.md#blu-ray-folders).

Other recognized formats are read through the `lofty` fallback when a primary reader does not match:

| Container | Codecs | Tags | Duration from |
| --- | --- | --- | --- |
| AAC | AAC | ID3v2, ID3v1 | ADTS frame headers |
| WavPack | WavPack | APEv2, ID3v1 | Block headers |
| Monkey's Audio | APE | APEv2, ID3v1 | Descriptor |
| Musepack | Musepack SV7/SV8 | APEv2, ID3v1 | Stream header |

Extensions: `.aac`, `.ape`, `.wv`, `.mpc`, `.mp+`, `.mpp`.

WavPack losslessness follows the selected stream's declared properties, including hybrid lossy streams. Lossy streams have no reported lossless PCM depth; the shared reader additionally accepts an explicitly selected `.wv`/`.wvc` pair. Single-source catalogue opening does not discover correction files automatically. For fallback formats, the primary tag (such as APEv2 in WavPack) precedes legacy alternatives such as ID3v1, while unique secondary values remain available. Rereading metadata with `scan --full` applies these rules to already cached entries.

Floating-point WavPack retains its known codec and losslessness, but its PCM precision is left unknown because the shared properties cannot describe that representation. The PCM representation check examines at most 64 WavPack block headers to identify the first audio block; an unresolved representation also leaves precision unknown. Conversion to FLAC/WAV then refuses before encoding. Unchanged copying and explicit lossy conversion remain available; floating-point WavPack conversion support is not added.

### Parser precision and resilience

The dedicated readers retain details needed by later operations, including LAME encoder delay/padding, Opus pre-skip, channel layout and ALAC stream information. Regression fixtures cover malformed/truncated inputs and real files produced by media tools. A successful metadata read still does not verify every audio sample or establish file integrity; use [integrity checks](integrity.md) or attributed [acoustic analysis](imported-analyses.md) for their respective questions.

For MPEG audio, the reported codec follows the parsed layer (`mp1`, `mp2` or `mp3`), rather than assuming Layer III from the `.mp3` filename. This does not add file extensions or guarantee a new playback decoder.

The MP4 metadata reader handles sound-description layouts 0 and 1. Extended QuickTime layouts use different fields, so newer descriptions retain unknown channel/rate/precision properties instead of treating compatibility constants as audio facts; see [Apple's version 2 layout](https://developer.apple.com/documentation/quicktime-file-format/sound_sample_description_version_2). Playback-decoder support remains a separate profile.

Nested MP4 item, data and free-form boxes must fit completely inside their parent metadata range. Complete preceding values remain available, and a rejected inner payload does not prevent reading later complete outer items. Short unknown child boxes remain skippable. A supplied positional label field keeps an empty slot when unusable, preserving identifier alignment. Artwork presence requires complete nonempty data; empty or truncated cover entries cannot count as a picture. This presence hint is separate from picture decoding. Use `scan --full` to refresh old metadata caches; original files remain unchanged.

MP4 scalar data types 21 (signed) and 22 (unsigned) share big-endian decoding for their declared 1–4-byte values, including free-form fields. The sign is retained; an empty or oversized integer supplies no numeric value rather than zero or a truncated prefix. Positional label/identifier fields retain an empty slot when unusable. Other text, artwork and structural track/disc fields keep their existing rules. Use `scan --full` to refresh old metadata caches without modifying source files.

MP4 text data type 2 is decoded as UTF-16BE, as defined by [Apple’s well-known types](https://developer.apple.com/documentation/quicktime-file-format/well-known_types). Ordinary text and free-form values share that decoding, preserving Unicode names, dates, credits and lyrics. UTF-8 and artwork retain their existing handling. Invalid surrogate sequences use replacement characters and an incomplete final code unit is ignored. Use `scan --full` to refresh previously cached metadata; original audio and tags are unchanged.

Incremental scans refresh outdated reader metadata for ordinary files and audio members inside images. The required revision is the highest one among their readers. Unchanged-byte integrity survives this refresh; a retained fingerprint requires unchanged programme durations, including every image member.

Matroska and WebM use the segment title when no usable `TITLE` tag is available, matching the tag editor. An incremental scan refreshes older Matroska metadata automatically.

Xing, VBRI and LAME metadata must fit inside the first MPEG frame: a following frame cannot complete a duration count or gapless field. A complete header remains readable when later audio is truncated; integrity checks remain separate. Existing MPEG catalogue entries refresh these derived facts once on the next incremental scan. Unchanged-byte integrity evidence survives; a changed programme duration invalidates its old prefix fingerprint.

A constant-bitrate MP3 whose `Info` tag omits the frame count or declares it as zero retains the size-based duration estimate when the first frame is complete. A usable frame count still takes priority. Use `scan --full` to refresh existing cached metadata. [LAME's `Info` tag implementation](https://android.googlesource.com/platform/external/lame/%2B/refs/heads/jumper-stable-alt/libmp3lame/VbrTag.c)

Xing, Info, VBRI and their gapless extensions are read only in Layer III. Layers I and II keep their own bitrate and size-based timing even if their payload contains the same markers. Use `scan --full` to refresh cached entries. [FFmpeg's MPEG audio reader](https://www.ffmpeg.org/doxygen/trunk/mp3dec_8c_source.html)

ID3v2.3 unsynchronisation is undone at tag scope; ID3v2.4 is undone at frame scope after consuming the encoded frame size, so following frames keep their boundaries. Group identity and optional data-length headers are removed before decoding text. Legacy ID3 `TDAT`/`TDA` day/month values are retained as `recordingdaymonth`, separately from year-bearing `date` values.

The native ID3v1 reader falls back to Latin-1 when the text bytes are not valid UTF-8; existing UTF-8 tags and primary ID3v2 values retain their priority. Comments and unsynchronised lyrics keep the content descriptor separate from the body: an empty body or missing descriptor terminator cannot turn the descriptor into body text. ID3v2.3 `TCON` preserves literal opening parentheses escaped as `((`, including refinements after a numeric genre, as defined in the [ID3v2.3 frame specification](https://mutagen-specs.readthedocs.io/en/latest/id3/id3v2.3.0.html). Use `scan --full` to reread existing cached tags.

Parenthesized genre text such as `(Live)` stays intact, including after a legacy numeric genre code. [ID3v2.4 genre values](https://mutagen-specs.readthedocs.io/en/latest/id3/id3v2.4.0-frames.html#tcon)

When ID3v2 supplies no comment, the native reader uses the ID3v1 or ID3v1.1 comment. The shorter ID3v1.1 comment leaves its track-number byte separate. A catalogue track can use that number when ID3v2 provides no usable position, including when it only declares a total. Use `scan --full` to recover these comments or track numbers in an existing catalogue. [ID3v1 specification](https://id3.org/ID3v1)

The ID3 UFID owner identifies its database namespace, as described by [ID3](https://mutagen-specs.readthedocs.io/en/latest/id3/id3v2.4.0-frames.html); [Picard maps the MusicBrainz recording ID](https://picard-docs.musicbrainz.org/en/latest/appendices/tag_mapping.html) to `UFID:http://musicbrainz.org`. Aède also retains its HTTPS, scheme/host-case and single trailing-slash compatibility. Other owners cannot provide this identity merely by containing “musicbrainz” in a host, path or query. This applies to legacy UFI too. Use `scan --full` to refresh cached tag reads; original tags/audio stay unchanged.

ID3 custom and MP4 free-form MusicBrainz keys are normalized once. The release-track identifier stays separate from the recording identifier; it cannot create or split canonical recording identities. The compatibility `Track.mbid` field still names the recording. Use `scan --full` to reread these tags in an existing metadata cache.

Artist identifiers require one unfiltered credited name and one identifier. Removing a compilation placeholder such as Various Artists cannot make a multi-name album-artist field unambiguous or assign its identifier to the remaining real name. Compilation display and unique-name admission retain their rules. A normal scan rebuilds these graph identities from retained tags without rewriting source tags or requiring a full metadata read.

For legacy FLAC files with a leading ID3v2 tag, native Vorbis comments take precedence and distinct ID3 fields/values remain available. Both path and opened-file metadata reads apply this rule.

Label names and MusicBrainz label identifiers retain their original positions, including empty and repeated slots, after key normalization. A nonblank name receives only the identifier at its own position within the same tag block; an empty name creates no label. Native and secondary tag blocks keep independent pairs. Other textual fields retain their trimming and deduplication rules. The [Vorbis comment field list](https://www.xiph.org/vorbis/doc/v-comment.html) permits repeated fields; pairing these two lists is Aède's catalogue rule. Use `scan --full` to reread previously cached tags.

Path-based metadata, embedded-artwork extraction and native integrity/resolution readers refuse nonregular audio sources before opening them, including static FIFOs; links to ordinary files remain supported. They recheck the opened descriptor, but this metadata/open sequence does not prevent concurrent path replacement.

MP4 stream properties are read from audio tracks, so a video track cannot replace them. Extensible PCM WAV distinguishes valid sample bits from storage width; unsupported compressed AIFC has no inferred PCM precision or duration.

WAV bitrate uses the declared byte rate in kbit/s, including when its value in bits per second exceeds 32 bits. Use `scan --full` to refresh an earlier catalogue entry.

WAV files with repeated `fmt ` or `data` chunks are reported as malformed. When both chunks are present once, duration uses their data size and byte rate regardless of chunk order.

For extensible WAV, all extra bytes declared by `cbSize` must fit in the `fmt ` payload. An alignment byte or the next chunk cannot complete the extension. Use `scan --full` to recheck cached entries. [Microsoft WAVEFORMATEX reference](https://learn.microsoft.com/windows/win32/api/mmreg/ns-mmreg-waveformatex)

An AIFF/AIFC clock that cannot be represented as a positive catalogue rate leaves the rate, duration and bitrate unknown. Other readable tags, channel counts and precision remain available. Use `scan --full` to refresh previously cached metadata; this does not rewrite the source header.

For AAC in MP4, the approved scalar Rust decoder covers qualified LC and explicit HE-AAC v1/v2 configurations. Rates above 65535 Hz use the bounded `esds` decoder configuration because they cannot fit the sample entry's 16.16 field. Ordinary-rate entries retain their existing interpretation; the output rate/channel configuration is resolved before decoding. Unsupported or ambiguous configurations remain explicit failures. Truncated or unsupported configurations do not replace the entry's rate. Reread existing cached metadata with `scan --full` to apply the corrected high rate.

Ogg duration lookup follows complete page boundaries. Its end window uses the existing page CRC to recognise a page while resynchronising at an unknown byte boundary; this bounded lookup is not a whole-file integrity check and does not decode the audio.

Ogg page timing ignores negative granule positions. Vorbis and Ogg FLAC use their own timing independently of Opus pre-skip. Broken packet continuations and packets cut short at the actual end of the file cannot supply tags. The scan can still retain complete fields from a long comment at its bounded read limit. Use `scan --full` to refresh metadata already in the catalogue for these Ogg and WAV changes.

In multiplexed Ogg files, Aède selects the first supported audio stream among the initial stream headers. Ogg FLAC cover extraction uses the same stream. Multiplexed Vorbis retains its metadata and leaves duration unknown when the single-stream timing inspector cannot qualify it. [Ogg stream grouping](https://www.rfc-editor.org/rfc/rfc3533.html#section-4)

Ogg FLAC accepts a complete metadata block before the Vorbis comments. It can index a stream with another metadata block and no comments. [FLAC mapping in Ogg](https://www.rfc-editor.org/rfc/rfc9639.html#section-10.1)

Opus duration uses the shared header-only inspector's programme length, excluding the initial granule origin and pre-skip. Timing follows the same logical stream as its tags, including multiplexed files. The [RFC 7845 §4.5 origin offset](https://www.rfc-editor.org/rfc/rfc7845.html#section-4.5) adds no audio duration. Playback admission is separate. Use `scan --full` to refresh previously cached durations.

## Dependencies and playback

MP4 and Matroska AC-3 and E-AC-3 playback requires an Aède build with `cargo build -p aede-cli --features experimental-ac3`. Standard builds can read MP4 catalogue metadata for these codecs. The [qualification notes](design/native-audio-qualification.md#ac-3-and-e-ac-3) describe the formats admitted for experimental playback.

`lofty` handles the secondary tag-reading formats. FlacCompagnon's Rust library provides in-process acoustic analysis. These are library dependencies; the user does not install a standalone FlacCompagnon executable to use `aede analyze`.

The progressive player has native FLAC through 32 bits including correlated stereo, integer/float PCM WAV and AIFF/AIFC, LAME MP3 and native Vorbis. The shared source candidate also covers the additional qualified profiles in the [format follow-up](design/native-audio-qualification.md). AAC and ALAC try the shared native reader first. The unpublished candidate includes Opus families zero/one and Matroska/WebM audio; Opus and AAC/ALAC profiles outside native admission retain optional FFmpeg decoding. Other catalogued formats are not thereby promised a supported player path. The [global format matrix](design/audio-format-matrix.md) distinguishes the local candidates, native profiles and remaining compatibility decoders across the three applications. The [play command](cli/play.md) documents current supported selections and errors.

The shared Matroska reader refuses content compression/encryption and mid-track codec-state changes on the selected audio track. These declarations cannot be ignored safely. RIFF/WAVE extents, padding and complete PCM frames are checked before decoding. Exact PCM sample counts are checked through EOF; truncated WAV audio is an error, even when the container reader reports an ordinary end of input.

Native WAVE playback requires explicit speaker positions above stereo and refuses
inconsistent or reserved masks. Ambisonic B-format needs spatial decoding and
is refused by this speaker path. AIFC float identity must agree with its declared
precision. Qualified AAC includes indexed configurations 7, 11, 12 and 14, with
normative front-wide order for configuration 7. Matroska PCM retains its actual
unsigned, signed or floating representation.

When native format discovery skips a prefix, WAVE/AIFF/Matroska checks use the
selected container's actual position. Speaker layouts and AAC timing therefore
retain the same interpretation as an unprefixed source. Native ADTS found by
the probe also uses exact coded counts. This does not extend catalogue sniffing
to every prefixed container or admit otherwise unsupported MP4 arrangements.

Qualified raw AAC/ADTS uses complete access-unit counts for catalogue duration,
analysis and playback. LC MPEG-2/4 with one unprotected raw block per packet
retains every coded sample, including encoder delay/padding; no original-length
edit is guessed. Leading ID3v2 and trailing ID3v1 retain their metadata. Protected
CRC, multiple raw blocks and interleaved ID3 remain outside native qualification.

CPAL provides native output when the build/platform/device supports it; ffplay is the fallback. Linux musl release archives use ffplay, while GNU Linux source builds can use ALSA output. FFmpeg is also an external tool for `copy --compress` and applicable spectrogram/decoder paths. Fingerprinting needs `fpcalc` or an FFmpeg build containing Chromaprint; ordinary FFmpeg installation does not promise that feature.

### Why preserve decoder details?

Trimming and frame bounds support continuous software processing and prevent encoder padding from becoming unintended playback frames. They do not alone prove seamless physical playback on every audio device. Hardware join/drain timing and target NAS performance remain validation work. Do not describe the current player as universally bit-perfect or physically gapless.

See [installation](manual/install.md), [play](cli/play.md), [copy](cli/copy.md) and [fingerprint](cli/fingerprint.md) for practical setup and command options.

Speex has been removed from catalogue recognition and native decoding. Existing source files are untouched. DSF/uncompressed DFF now decode DSD64/128/256/512 in the 44.1-kHz clock family with one through six named channels. DFF DST64/128/256 and SACD logical-sector raw/DST reading are native. The catalogue represents each ISO as its preferred complete programme; the shared reader also exposes explicit area/track selection without extracting audio. Native output/DAC acceptance and installed-App delivery remain separate.
