# Compatible audio files

These capabilities describe the reviewed Aède audio sources used by the native CLI and Phémios. Recent additions require an application and embedded engine that include them; a source update alone does not update an installed application. Browser playback and network players retain their own codec support.

## Native decoding

Native means decoding inside the application, without a decoder subprocess. Recognition of a filename is not proof that every profile of its codec can be played.

| File or codec | Admitted characteristics |
| --- | --- |
| FLAC | Integer PCM through 32 bits, including correlated stereo32; original-integer CRC/MD5 checks remain separate from floating-point DSP. |
| Ogg FLAC | Native catalogue metadata, artwork indication and playback, including PCM32. |
| WAV PCM | Integer PCM and IEEE float32/64; explicit named speakers for multichannel input. |
| AIFF / AIFC PCM | Integer PCM, supported little-endian AIFC, float32/64 and qualified multichannel declarations. Other compression is not treated as PCM. |
| ALAC in M4A / MP4 | 16/20/24/32-bit PCM, mono/stereo and explicitly declared Apple layouts through eight channels. Missing multichannel roles require the explicit compatibility option below. |
| AAC in M4A / MP4 | AAC-LC and qualified HE-AAC v1/v2; priming, padding and supported edit windows are retained. |
| Raw AAC / ADTS | Qualified MPEG-2/4 AAC-LC, with counted coded frames and supported leading/trailing ID3 tags. |
| MPEG audio | Layers I, II and III, including MP3 with declared encoder delay/padding. |
| Ogg Vorbis / Opus | Native Vorbis; Opus mapping families zero/one through eight channels, with qualified pre-skip/end trimming. |
| Monkey's Audio / APE | Historical/current integer profiles and qualified floating MACF/multichannel sources with source-established speaker roles. |
| WavPack | Integer/float PCM through eight named channels, including hybrid base playback. An explicitly selected correction pair is available in the shared API; catalogue playback does not automatically find a neighbouring `.wvc`. |
| Musepack | SV7/SV8 mono/stereo; the current reference reader requires files smaller than 2 GiB. |
| DSF / uncompressed DFF | DSD64/128/256/512 in the 44.1-kHz family, one through six named channels. Listening converts to filtered 88.2-kHz PCM by default, with explicit 176.4/352.8-kHz profiles; analysis keeps a separate wideband profile. |
| DST inside DFF | Native scalar DST64/128/256, with original-bit CRC where present. |
| SACD ISO | Raw DSD or DST in 2,048-byte sectors; separate catalogue tracks, selected PCM/DoP playback and source-relative seeking. |
| Data ISO 9660 / UDF | Ordinary audio files in ISO 9660, Joliet, Rock Ridge or UDF 1.02; separate catalogue tracks, selected PCM playback and original-file exports. Each member retains its codec limits. |
| Matroska / WebM audio | Supported FLAC, ALAC, AAC, PCM, Vorbis, Opus and MPEG audio tracks; the selected codec and timing determine admission. |

Ambiguous channel roles, corrupt/truncated audio, unsupported codec configurations and unqualified timing are refused. Sequential Vorbis links with unchanged clocks/layouts are supported; other Ogg chaining remains outside admission. Speex has been removed. WavPack DSD, WMA/ASF, TTA, Shorten and Dolby/DTS codecs are not added by this list. Data images are distinct from SACD images; newer UDF revisions and nested optical images remain unsupported.

## ALAC compatibility choice

The default requires declared roles above stereo. `aede play ... --assume-alac-layout` or Phémios Playback Settings can instead assume Apple's standard order when that declaration is absent. This applies to newly opened native playback; malformed or contradictory declarations remain refused. The option changes neither the file nor its metadata.

## File precision, DSP and physical output

Decoding FLAC32 is distinct from sending original 32-bit integers to a DAC: ordinary processing uses `f32` PCM. The narrow [strict bit-perfect profile](../cli/play.md#playback-policies-and-strict-output) admits original 16/24/32-bit mono/stereo FLAC/WAV through its dedicated integer route. DoP transports original DSD words separately from PCM effects and requires a compatible device.

The shared rate converter and authenticated native PCM source route admit 8–384 kHz; Phémios's current native device route admits 8–192 kHz. A source clock or bit-depth label is not a promise about the negotiated physical output. Known multichannel input may be mapped to stereo; it does not imply multichannel DAC output. [Channel mapping](channels.md), [resampling](resampling.md) and [output diagnostics](output.md) explain these boundaries.

## Data-image files

A data image remains one physical source file. Its audio members have separate catalogue identities and internal names, never invented host filesystem paths. Metadata and playback stage only the selected audio member in a private temporary file, without extracting the complete image. Original-file copies stream that member directly, preserving its encoded bytes and tags. Destination paths retain its internal folders beneath `<image>.files/`; conversion follows the ordinary codec/encoder rules. See [copy](../cli/copy.md) and the [data-image contract](../design/data-images.md).

## SACD track copies and physical discs

Each selected ISO track can be exported as original-bit DFF, or converted to filtered PCM24/88.2 kHz by default with `--compress flac` or `--compress wav`. WAV is native with a RIFF 4 GiB ceiling; FLAC uses the existing FFmpeg encoder. Destination playlists reference the individual outputs. PCM conversion is not preservation of the original DSD bits. `--dsd-pcm-rate 176400` or `352800` selects another clock, retaining the 30-kHz filter. See [copy](../cli/copy.md).

An ISO reader does not add optical SACD-layer access to Audio CD playback. Phémios's CD-DA/CUE route remains stereo PCM16 at 44.1 kHz; the CD layer of a hybrid disc is different from its SACD layer. The [engineering format matrix](../design/audio-format-matrix.md) records the detailed profiles and evidence.

Sequential Ogg/Vorbis chains are native when sample rate and speaker layout stay constant. The catalogue aggregates duration; each link retains its own trimming. The reader validates pages and refuses multiplexing, corruption and missing endings. Opening scans compressed pages without retaining the complete programme in memory.
