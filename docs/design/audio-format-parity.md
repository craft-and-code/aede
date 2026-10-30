# Expanded native audio formats

This unpublished source follow-up expands the shared `aede-audio` reader used by Aède and native clients. It removes real decoder gaps rather than suppressing validation. Audio and tags remain read-only. Installed Phémios/FlacCompagnon Apps and embedded engines require their normal source publication and rebuild; no physical output or cross-platform execution is inferred from host tests.

## Implemented behavior

| Format | Current source behavior | Evidence / boundary |
| --- | --- | --- |
| FLAC | Static approved libFLAC 1.5.0; integer precision through 32 bits, including stereo correlation with a 33-bit side channel; original-integer MD5 remains before f32 conversion | Real explicitly signalled FLAC32 plus independent original PCM; existing CRC, MD5, seeking, multichannel and original-sample regressions. The pinned frame reader recognizes the standard 32-bit header code. Packet decoding requires exactly one complete frame, without ignored trailing bytes. |
| WAV / AIFF / AIFC PCM | Integer and floating representations use the shared native reader | Six distinct channels at 48 kHz: 16/24/32-bit WAV/AIFF, little-endian AIFC, float32/64 WAV/AIFC. WAVE masks must name exactly the declared channels; missing multichannel positions and Ambisonic coefficients are refused. AIFC float identity must agree with its declared precision. Unsupported compression and unspecified layouts are not reinterpreted as PCM. |
| ALAC in M4A | Mono/stereo and explicitly declared Apple layouts through eight channels; playback can explicitly opt into Apple order when chan is absent. Contradictory/malformed declarations remain refused | Existing 3–8-channel original PCM16 plus new six-channel PCM24. Apple specifies no speaker designation above stereo when the cookie omits `chan`; the owned PCM24 reference now declares its known layout explicitly. Cookie version, precision, packet budgets and MP4 timing remain checked. |
| AAC | Approved scalar `rusty_aac` 1.1.0 replaces the LC-only codec; the shared edit adapter preserves priming and padding; raw ADTS uses an exact access-unit inventory | Independent LC six-channel, indexed configurations 7/11/12/14 and Apple AudioToolbox HE-AAC v1/v2 stereo, with exact output counts and bounded float error; existing long/short/high-rate LC seek and edit regressions remain. Configuration 7 preserves its normative front-wide order. Raw LC MPEG-2/4 ADTS includes all coded samples, with leading ID3v2/trailing ID3v1 support. Protected ADTS CRC/multiple raw blocks, unknown PCE/other height layouts, implicit format changes and ambiguous/complex edits remain explicit compatibility cases. 960-frame configuration is admitted, but is not claimed as independently encoded audio qualification. |
| Monkey’s Audio | Existing current integer backend plus approved SDK for historical, multichannel, floating `MACF` and big-endian wrapper sources | Six-channel PCM24/32 and float32 match original independent PCM exactly; stereo AIFF/big-endian source and historical references remain. Above stereo the original WAV speaker mask is required. Complete codec frames pass CRC before bounded 4,096-frame output visits. |
| WavPack | Integer/float/hybrid PCM, 1–8 channels with a source-established speaker mask; validated multiblock channel groups; explicitly selected correction pair | Six-channel PCM24 is exact both lossless and hybrid with `.wvc`. A selected invalid correction is an error. Ordinary single-source opening keeps the hybrid base; automatic companion lookup is deliberately absent because catalogue/cache identity currently names one original file. `PcmStreamDecoder::open_with_wavpack_correction` requires both selections and caller-owned identities. WavPack DSD is outside this PCM adapter. |
| Musepack | Native SV7/SV8, known playable count and synthesis delay | Newly generated mppenc 1.16 SV7 plus existing mpcenc r475 SV8 independently checked against aligned FFmpeg PCM. The reference API still requires files below 2 GiB; allocation/count bounds are retained. |
| DSF / uncompressed DFF | DSD64/128/256/512 at 2.8224/5.6448/11.2896/22.5792 MHz, one through six named channels | Original DSF LSB/MSB and DFF bits, exact duration, separated channel tones and listening filtering; raw DoP words at high clocks are verified in software. Listening is 88.2-kHz PCM; measurement is source clock / 8. Other layouts/clock families and actual DAC carrier-rate acceptance remain separate. |
| Matroska / WebM audio | Catalogue by EBML signature; real audio codec/tags; shared FLAC, ALAC, AAC, PCM, Vorbis, Opus and MPEG readers | Real FLAC/ALAC/AAC/PCM/Vorbis MKA and Opus WebM PCM references. Opus TOC counts, all lacing types, codec delay and signed block padding are handled; leading block padding adds to codec pre-skip. AAC delay/padding and bounded per-packet Vorbis end padding are applied. Other nonzero codec delays/crops and leading Vorbis crops are explicit refusals. Selected-track content encodings and CodecState changes are also refused; they are not implemented by the pinned reader. The selected audio track does not depend on the filename suffix. Unsupported audio codecs remain explicit errors. |
| Speex | Removed from catalogue admission, native decoding, static sources and distribution notices | One original encoded input remains as a refusal fixture, including misleading suffixes. Existing source files are untouched. |

## Comparison and source boundaries

The Tune comparison used its public source snapshot [`3394e47b4e218c1d140396bd9ff3930ef4040314`](https://github.com/renesenses/tune-server-rust/tree/3394e47b4e218c1d140396bd9ff3930ef4040314), especially `tune-core/src/audio/support.rs`, `formats.rs` and `wavpack.rs`. A marketing extension list is not a complete decoder contract. In that snapshot Tune also explicitly refuses WavPack DSD/multichannel in its native adapter; Musepack is not a catalogued native format. This work therefore does not equate every retained safety or device limit with a missing Tune feature.

<div id="format-comparison--2026-10-29" data-legacy-anchor></div>

### Format comparison — 2026-10-30

The retained public-source check resolves to [`13d156d7006bea5883163c941ec79123ea2bd2c7`](https://github.com/renesenses/tune-server-rust/tree/13d156d7006bea5883163c941ec79123ea2bd2c7), committed on 2026-10-29. Its [library admission contract](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/support.rs), [decoder routing](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/decode.rs), WavPack, DFF, SACD and data-ISO interfaces were rechecked. Its locked Symphonia components remain 0.6.0. The public [feature inventory](https://mozaiklabs.fr/fonctionnalites) describes rc7/rc8, whereas this source snapshot includes rc9 work; a feature announcement and a specific decoder route can have different boundaries.

The Aède column includes the locally verified native audio and data-image source committed at `62268a659853af37282e7bce24f0479030f55afb`. Phémios shared-library dependencies still pin `32419821df77a7f23de77a0124314ab9730a54b3`; its new DSD listening selector uses the additive engine JSON protocol. Installed applications and published stable-source preparation remain separate. Tune was inspected, not executed as an application. The earlier isolated probe of its exact Symphonia 0.6.0 dependency versions passed original mono PCM32 but failed the valid correlated-stereo32 reference. That is dependency-level evidence, not a Tune application conformance result or a failure of ordinary 16/24-bit stereo. Aède uses libFLAC 1.5.0 with independent/correlated stereo32 regressions; the correlated side channel may need 33 signed bits internally (RFC 9639 appendix A.2).

| Local file/profile | Shared Aède source candidate | Tune public source / delivery boundary |
| --- | --- | --- |
| FLAC | Native through PCM32, including correlated stereo | 32-bit header recognized; exact locked decoder fails on our valid correlated PCM32 reference |
| Ogg FLAC | Native STREAMINFO, comments, embedded-art indication and playback; mono16/surround24/correlated stereo32 references | Native decoder and Ogg catalogue route |
| WAV PCM integer/float | Native; explicit multichannel positions required | Native |
| AIFF/AIFC PCM integer/float | Native; qualified CHAN roles above stereo | Native |
| ALAC in M4A | Native mono/stereo and explicitly declared Apple 3–8-channel layouts; default-off option assumes Apple standard speaker order only when the multichannel declaration is absent | Native through eight channels; Symphonia also assumes standard roles when a multichannel cookie omits chan |
| AAC-LC in M4A | Native, qualified edit windows | Native |
| HE-AAC v1/v2 in M4A | Native, independent stereo references | HE decoder is explicitly added for HLS radio; local-file parity not established |
| Raw AAC/ADTS | Native and catalogued, exact qualified coded counts | Native decoder; absent from the library admission list |
| MP3, Ogg Vorbis, Opus | Native, within the documented profiles | Native |
| Monkey's Audio integer | Native historical/current profiles | Native, including a patched historical entropy path |
| Monkey's Audio floating MACF | Native, original PCM references | Explicitly refused by the active APE decoder route |
| WavPack integer/float mono/stereo | Native | Native |
| WavPack multichannel PCM | Native, named layouts through eight channels | Explicitly refused by the incremental adapter |
| WavPack hybrid / correction | Native; correction pair must be explicitly selected | Hybrid explicitly refused |
| Musepack SV7/SV8 | Native mono/stereo, current reader below 2 GiB | Recognized but unsupported |
| DSF / uncompressed DFF, DSD64/128 | Native, one through six source-declared channels, 44.1-kHz family | Native |
| DSF / uncompressed DFF, DSD256/512 | Native, same source layout/clock boundary | Native source-rate paths include these tiers |
| Matroska / WebM audio | Native for the listed codecs, with qualified timing | Native for the selected supported audio codecs |
| WavPack DSD | Unsupported | Explicitly refused |
| DST inside DFF | Native scalar DST64/128/256; original-bit CRC where present, exact seeks | Native with the shipped `dst` build feature |
| SACD ISO | Native raw DSD and DST from 2,048-byte sectors, stereo/5ch/6ch areas; separate catalogue tracks, checked native PCM/DoP selection and individual original-bit DFF exports plus explicit PCM24 FLAC/WAV conversion plans | Native raw DSD; DST ISO still uses an external extraction fallback |
| Chained Ogg/Vorbis with unchanged rate/channels | Native bounded sequential links; per-link trimming, aggregate duration and cross-link progressive seeks; unique serials and unchanged clock/layout required | Rebuilds the decoder at a compatible chain boundary |
| Data ISO 9660/UDF containing ordinary audio files | Native ISO 9660/Joliet/Rock Ridge and UDF 1.02 indexing; distinct tracks over one physical image, staged member PCM and direct original-byte exports | Native image filesystem reader and virtual audio-file catalogue paths |
| DSD-to-PCM listening profile | Filtered 88.2 kHz by default; explicit 176.4/352.8 kHz for listening and PCM24 FLAC/WAV export; same 30-kHz low-pass; wideband analysis separate | Default rate selector chooses 176.4 kHz for DSD64 and 352.8 kHz for DSD128/256/512 |
| WMA/ASF | Unsupported | Advertised on the [professional page](https://mozaiklabs.fr/pro), but explicitly refused by the current source admission contract |
| Speex | Removed | No admitted native profile |

WavPack limits follow its [active adapter](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/wavpack.rs).
DFF DST and SACD ISO are separate paths: the [DFF reader](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/dff.rs)
documents the shipped optional decoder, while the [ISO reader](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/sacd.rs)
still refuses DST zones for direct reading. A file's source DSD tier does not
prove native-DSD/DoP output on a physical DAC. Browser, network-renderer and
conversion/export capabilities are separate from this local decoder table.

The [qualified data-image reader](data-images.md), compatible chained Vorbis and explicit higher DSD listening/export clocks are implemented in the locally verified source; a higher clock alone is not a sound-quality measurement. [Data-image support](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/iso9660.rs), [compatible Ogg chain rebuilding](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/decode.rs#L176) and [DSD rate selection](https://github.com/renesenses/tune-server-rust/blob/13d156d7006bea5883163c941ec79123ea2bd2c7/tune-core/src/audio/dsd_to_pcm.rs#L242) supply the evidence. WavPack DSD and WMA/ASF are not currently admitted by either source contract. Automatic `.wvc` discovery remains absent from Aède's catalogue; its explicit shared correction-pair API does not imply a client setting.

Source-invalid, unbounded or ambiguous files are still refused. No codec name promises every possible container arrangement or hardware route. The newly admitted DST and SACD readers are detailed below; other formats retain their documented boundaries. CD/CUE's separate stereo PCM16/44.1-kHz contract is unchanged.

## Qualification and provenance

[`format-parity/README.md`](../../crates/aede-audio/tests/fixtures/format-parity/README.md) records original signals, encoders, independent PCM, rounding tolerances and retained byte hashes. The tests consume checked-in bytes without invoking codec executables. The static-library sources, archive hashes, patches and redistribution licenses are recorded in the [vendor notes](../../crates/aede-audio/vendor/README.md). The [format matrix](audio-format-matrix.md) remains the cross-application inventory.

The spectrum generation changes so older images are not reused across decoder admission changes. No application build, dependency publication, native Windows/Linux execution or DAC/listening acceptance is claimed by these source changes.

## Specification and implementation review — 2026-10-29

The review covers the families in [the supported-format inventory](../formats.md),
including unchanged MPEG/Ogg paths, and the expanded adapters above. Container,
codec, original integer integrity, derived float PCM and physical output are
separate checks. Public specifications and reference-library interfaces take
precedence over forum advice. Checked-in owned media and independent PCM remain
the executable evidence; reading a specification alone is not conformance proof.

| Family | Primary material checked | Implementation conclusion |
| --- | --- | --- |
| FLAC, native/Ogg/MKA | [RFC 9639](https://www.rfc-editor.org/rfc/rfc9639.html), libFLAC 1.5.0 public decoder API/source | 32-bit frame signalling and 33-bit stereo side reconstruction use the reference decoder. CRC remains mandatory, original-integer MD5 is distinct from float conversion, and zero STREAMINFO sample count means unknown. Existing demuxer limits still apply. |
| RIFF/WAVE PCM | [Microsoft RIFF/WAVE specification](https://mmsp.ece.mcgill.ca/Documents/AudioFormats/WAVE/Docs/riffmci.pdf), [WAVEFORMATEXTENSIBLE](https://learn.microsoft.com/en-us/previous-versions/windows/desktop/ee419020(v=vs.85)) | Valid precision, storage width, endian representation and ordered speaker mask remain separate. Six-channel integer/float PCM references exercise actual interleaving; an extension does not admit arbitrary compressed WAVE. |
| AIFF/AIFC PCM | Apple's [AIFF 1.3](https://mmsp.ece.mcgill.ca/Documents/AudioFormats/AIFF/Docs/AIFF-1.3.pdf) and [AIFF-C](https://mmsp.ece.mcgill.ca/Documents/AudioFormats/AIFF/Docs/AIFF-C.9.26.91.pdf), archived by McGill | COMM/SSND extents, even padding, source frame count and compression identity remain authoritative. Real big/little-endian and floating references pass. **Corrected:** multichannel roles come from qualified CHAN tags or a matching bitmap, not a channel-count guess; missing/unknown multichannel layouts are explicit refusals. This is PCM qualification, not every historical AIFC compression type. |
| ALAC / M4A / CAF / MKA | [Apple cookie specification](https://github.com/macosforge/alac/blob/master/ALACMagicCookieDescription.txt), reference ALACAudioTypes/decoder | **Corrected:** an absent chan above stereo gives unspecified roles. Default native admission requires declared Apple layouts; an explicit playback-only option may assume Apple order when chan is absent, preserving cookie/clock/timeline validation. Owned surround24 files carry explicit known roles. |
| AAC / ADTS / MP4 / MKA | [Apple AAC priming](https://developer.apple.com/documentation/quicktime-file-format/background_aac_encoding), [rusty_aac source](https://github.com/Remade-With-Rust/remade_ffmpeg_rs), pinned 1.1.0 API/configuration | LC and explicit HE v1/v2 references qualify the advertised extension. MP4 media edits, output clocks and packet dimensions are checked. Other parser-admitted object types/960-frame syntax are not independent audio qualification; PCE, implicit rate changes and complex edits stay outside the claimed corpus. |
| MPEG layers I–III / MP3 | [LAME VBR tag implementation](https://github.com/lameproject/lame/blob/master/libmp3lame/VbrTag.c), [FFmpeg MP3 demuxer](https://github.com/FFmpeg/FFmpeg/blob/master/libavformat/mp3dec.c), pinned Symphonia source/release notes | Existing LAME delay/padding and layer metadata remain tested. **Corrected:** generic decoder errors and codec-local EOF can no longer become successful source EOF. Layer recognition does not establish every MPEG variant or encoder as qualified playback. |
| Vorbis / Ogg / MKA | [Xiph Vorbis I](https://www.xiph.org/vorbis/doc/Vorbis_I_spec.html), especially sections 4.3.5 and 4.3.9, libvorbis 1.3.7 encoder | **Corrected:** codec-header speaker roles, reverse dependent coupling and current-block residue classification extents. Three/four/eight-channel real references now match independent PCM; excessive per-packet end crops fail instead of being clamped. |
| Opus / Ogg / WebM | [RFC 6716](https://www.rfc-editor.org/rfc/rfc6716.html), [RFC 7845](https://www.rfc-editor.org/rfc/rfc7845.html), Matroska A_OPUS mapping | Family-zero/one roles, 48-kHz counts and TOC duration are retained. **Corrected:** signed leading block padding adds to pre-skip. Matroska CodecDelay must be present and agree with OpusHead. |
| WavPack | [Reference user documentation](https://www.wavpack.com/wavpack_doc.html), [library API](https://www.wavpack.com/WavPack5LibraryDoc.pdf), retained 5.9.0 source | Multiblock groups, original mask, float normalization and explicit correction-pair selection remain checked. Both ordinary/custom-rate corrected references match independent source PCM. WavPack-DSD and legacy v3 are not added. |
| Monkey's Audio | [Official SDK](https://monkeysaudio.com/developers.html), [13.43 version history](https://monkeysaudio.com/versionhistory.html), retained public interface/header constants | Current/historical integer, float MACF and byte-order flags follow SDK source facts. Complete frames pass CRC before bounded PCM visits; multichannel mask comes from the original wrapper. |
| Musepack | [Official SV7/SV8 tool descriptions](https://www.musepack.net/index.php?pg=lin), retained r475 stream-info/decoder APIs | Independent aligned SV7/SV8 references preserve playable counts and synthesis delay. Signed-32-bit reader and allocation bounds remain explicit. The old C backend still needs broader sanitizer/fuzz and native-platform qualification before publication. |
| DSF / DFF / DoP | [Sony DSF 1.01](https://dsd-guide.com/sites/default/files/white-papers/DSFFileFormatSpec_E.pdf), [Philips DSDIFF 1.5](https://www.sonicstudio.com/pdf/dsd/DSDIFF_1.5_Spec.pdf), [DoP 1.1](https://dsd-guide.com/dop-open-standard) | Source count, bit order, blocked/interleaved bytes and DSD/16 carrier clocks remain separate. DSD256/512 tests cover software words and filtered PCM; the documents do not certify this FIR design or a physical DAC. |
| Matroska / WebM | [RFC 9559](https://www.rfc-editor.org/rfc/rfc9559.html), [codec mappings](https://www.matroska.org/technical/codec_specs.html), pinned demuxer | EBML extents, lacing and nanosecond padding are checked before decoding. **Corrected:** nonzero delays/crops outside qualified codec timing are refused explicitly instead of being ignored. Positive Vorbis padding must fit its decoded packet; larger/laced cross-packet trims need separate qualification. |
| Speex | Catalogue/decode/native source and notice inventory | Removed; the retained encoded input verifies refusal. No legacy decoder is linked. |

Specialist searches included Hydrogenaudio's [WavPack technical notes](https://wiki.hydrogenaudio.org/index.php?title=Wavpack)
and [hybrid-mode discussion with the reference author's replies](https://hydrogenaudio.org/index.php/topic,129232.0.html).
They highlighted correction-file handling and reference-decoder choice; those
conclusions were checked against WavPack's own API/documentation and exact PCM,
not treated as normative from forum statements. Direct forum access can be
restricted; indexed results do not establish a complete forum review.

The [Symphonia release history](https://github.com/pdeljanov/Symphonia/releases)
and [upstream Matroska padding report](https://github.com/pdeljanov/Symphonia/issues/576)
were also checked. Later upstream releases contain additional MPEG/parser fixes;
a successful local gate is not proof that all upstream reports are resolved in
0.5.5. This change keeps versions explicit rather than silently upgrading the
whole decoder framework. Ordinary errors and caught panics retire the shared
codec; that containment is not a full third-party security audit.

AIFF CHAN tag/bitmap interpretation also follows Apple’s [Core Audio channel layout specification](https://developer.apple.com/library/archive/documentation/MusicAudio/Reference/CAFSpec/CAF_spec/CAF_spec.html). Only tags whose declared order matches the exposed mask are admitted; other orders require a separately qualified permutation.

### Regression-backed corrections

Before-fix tests demonstrated invented ALAC roles, lost Opus leading padding,
ignored unsupported Matroska trims, ignored AIFF CHAN roles, wrong Vorbis masks, corrupt multichannel
Vorbis PCM and silently successful generic codec failures. All use sibling test
modules. A separate exact vector test fails for forward dependent coupling;
real encoded references expose the residue reuse defect independently. Source
bytes remain unchanged. Vendor original/patch manifests and fixture hashes are
checked by the offline gate; no external decoder executable is needed by tests.

Newly checked source capability is not an installed-App delivery claim. Physical
listening, DAC/carrier acceptance, native Windows/Linux execution, broad codec
conformance corpora and target concurrency/throughput remain separate checks.

## Second code review

A further pass checks the container/codec boundaries against real reference
media, including endings with no audible samples and catalogue/playback
agreement. Confirmed gaps are corrected:

- Matroska catalogue identities now retain MPEG Layer I/II as `mp1`/`mp2` rather
  than refusing identities already recognized by the demuxer. Real untrimmed
  stereo MP2 verifies metadata and every decoded sample against FFmpeg's float
  decoder. Nonzero MPEG container delays/crops remain outside native admission.
- Both integer Matroska mappings now recognize unsigned eight-bit PCM, following
  [the codec mapping](https://www.matroska.org/technical/codec_specs.html).
  Little/big-endian references retain identical normalization and exact length.
- A complete final Opus access unit marked as padding is decoded and validated
  even when previous packets already produced the declared playable count.
  Independent PCM verifies clean EOF; extra audible packets remain errors.
- For the existing unblocked AIFF/AIFC PCM profile, COMM's frame count must agree
  with SSND's PCM extent. A mismatch is refused before audio publication, rather
  than using a duration inferred only from sound-data size. Sound offsets/block
  alignment remain explicitly unsupported by the pinned reader.

Local PCM-derived caches also carry a separate admission revision, alongside
linked decoder provenance. Old spectrograms, server waveforms, acoustic vectors
and cached loudness therefore cannot bypass changed admission merely because
the original file stamp is unchanged. Regression-backed cache renewal retains
old artifacts, imported attributed reports and personal labels. Imported report
provenance remains the linked analysis engine's separate policy.

Each correction has a regression that failed before its implementation. The
expanded corpus keeps original/independent PCM and checked hashes; no new
product dependency or source-file modification is introduced. Other reviewed
families retain their existing qualification and platform/hardware boundaries.

## Container and completion review

Additional regressions cover four previously silent omissions:

- Matroska `ContentEncodings` on the selected audio track are refused before
  PCM. Compression/header restoration and encryption require an actual inverse
  transformation, as specified by [RFC 9559, section 5.1.4.1.31](https://www.rfc-editor.org/rfc/rfc9559.html#section-5.1.4.1.31).
  The pinned reader otherwise skips the declaration and passes transformed
  bytes directly to the codec.
- A selected track's `CodecState` change is likewise refused before PCM; the
  [codec mapping](https://www.matroska.org/technical/codec_specs.html#initialization)
  requires the new initialization to take effect. An owned Opus reference with
  a declared gain change demonstrates the former silent acceptance. A separate
  audio/video control retains exact audio PCM when only the unselected video
  declares these features.
- The FLAC bridge verifies complete packet consumption using libFLAC's decoded
  byte position, accounting for internal read-ahead. A packet with extra bytes
  or two frames is refused and retires the codec. Valid consecutive packets
  remain independently decodable. [RFC 9639, section 10.2](https://www.rfc-editor.org/rfc/rfc9639.html#section-10.2)
  assigns one FLAC frame to each Matroska frame.
- PCM with an exact sample-clock count must cover that count at EOF. Truncated
  integer/float WAV references no longer complete successfully. A bounded RIFF
  extent check also rejects missing chunks/padding and partial PCM frames
  before analysis or playback receives samples, including when a shortened
  outer form hides an incomplete data chunk. PCM/float block alignment must
  match its channel/storage dimensions, following Microsoft's [RIFF layout](https://learn.microsoft.com/en-us/windows/win32/xaudio2/resource-interchange-file-format--riff-)
  and [WAVEFORMATEX rules](https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/ns-mmeapi-waveformatex).
  The common codec guard checks overflow,
  completion and reset; the progressive reader honors failed finalization for
  every codec. Coarse container duration hints remain outside this exact-count
  check. Independent PCM also qualifies the linked analysis visitor's Matroska
  integer paths, preserving their actual counted length.

Nine additional cases exercise these rules; seven failed before the relevant
corrections. The audio/video and analysis controls protect valid Matroska PCM.
The local PCM admission revision advances so caches created under the old
acceptance rules cannot hide these errors. Original audio, vendor versions and
independent PCM reference bytes are unchanged.

## ADTS timing and FLAC completion

Real raw AAC references exposed an incorrect exact-count check over the pinned
reader's bitrate estimate. The shared ADTS reader now inventories complete
access units with constant memory, then decodes progressively from the retained
descriptor. It validates frame extents and a stable profile, clock, channel
configuration and MPEG version. Partial final packets and later source read
failures are errors. No priming or gapless edit is invented: LC exposes every
coded 1,024-frame unit. The [FFmpeg ADTS header reader](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/adts_header.c)
cross-checks header fields and coded-frame semantics; independent FFmpeg PCM
qualifies both owned MPEG-4 and MPEG-2 LC transports.

A large leading ID3v2 tag previously made the upstream duration estimator
underflow. Shared bounded ID3 traversal now precedes ADTS admission. Leading
ID3v2 and trailing ID3v1 are excluded from the audio byte count; catalogue tags,
duration and bitrate use the same inventory as analysis/playback. Codec-state
changes, protected ADTS CRC, multiple raw blocks per packet and interleaved ID3
remain outside native qualification. Unsupported profiles retain the separate
metadata fallback; header inspection does not certify decodability.

Native FLAC's packet builder previously discarded invalid CRC fragments while
resynchronizing, including an incomplete final frame. A missing optional
STREAMINFO sample count/MD5 could then hide a shortened decode. The reviewed
reader now refuses those discards and preserves non-EOF I/O errors; ordinary
clean EOF and explicit seek resynchronization remain. CRC framing follows
[RFC 9639, section 9.3](https://www.rfc-editor.org/rfc/rfc9639.html#section-9.3),
independently of whether a stream-wide count or digest is provided.

Six new regressions failed before their corresponding corrections: raw AAC
count, ADTS extent/header admission, ID3/MPEG transport compatibility, catalogue
timing, unknown-length FLAC truncation and CRC failure before later valid audio.
The catalogue/analysis case also checks independent PCM, retained ID3 titles
and metadata-independent bitrate. The local PCM admission revision advances;
vendor patch manifests and encoded/reference hashes remain verified.

### Channel and representation review — 2026-10-29

Five initially failing regressions cover cases absent from the earlier corpus:

- Indexed AAC configuration 7 was labelled ordinary 7.1 and its front/front-wide
  pairs were interchanged by the backend's compatibility convention. The shared
  inspector now exposes `0xff` and the adapter restores normative speaker order.
  Real distinct-channel references also qualify configurations 11 (`0x13f`),
  12 (`0x63f`) and 14 (`0x503f`). The oracle uses FFmpeg's strict decoder;
  [its configuration-7 compatibility rule](https://github.com/FFmpeg/FFmpeg/blob/n9.0/libavcodec/aac/aacdec.c)
  explains why the default decoder is unsuitable for this reference. Legacy
  nonconforming configuration-7 encoders are not independently qualified.
- WAVE's reader silently repaired a mask whose population differed from the
  channel count, or invented multichannel speaker positions for a missing mask.
  Native admission now requires complete named positions above stereo and
  refuses reserved mask bits. Valid alternative layouts retain their own mask.
  This uses [WAVEFORMATEXTENSIBLE's speaker assignments](https://learn.microsoft.com/en-us/windows/win32/api/mmreg/ns-mmreg-waveformatextensible);
  a zero mask can describe unpositioned channels, but it does not establish
  speaker roles for this native playback profile.
- Ambisonic WAVE GUIDs previously selected ordinary PCM and inherited guessed
  speakers. Both integer and floating B-format are now refused before decoding.
  [The format author's specification, appendix A](https://www.rwdobson.com/Dobson-FileFormats-ICMC2000.pdf)
  defines coefficients requiring spatial decoding, outside this speaker path.
- Contradictory AIFC `fl32`/`fl64` and COMM sample precision could select a decoder
  width different from the width checked against SSND. Native admission now
  refuses the conflict; the existing independent float32/64 references still pass.
- Matroska's bit-depth-only hints misreported unsigned eight-bit PCM as signed,
  float32 as signed integer and float64 as unknown. Shared codec parameters now
  derive the numeric representation from the actual PCM codec identity. Real
  unsigned/float32/float64 references verify both properties and every sample.

An additional integration control checks catalogue properties, native playback,
linked analysis, exact frame counts and independent PCM for all four surround
AAC cases and both floating Matroska cases. All six new encoded/reference pairs
have retained hashes and an owned generator. These tests require no external
decoder at runtime. The local PCM admission revision advances again so affected
derived caches are recomputed; retained reports and human annotations remain.

### Container-origin review — 2026-10-29

The registered format probe can select audio after leading bytes or ID3. Earlier
WAVE/AIFF/Matroska checks examined only byte zero, so their interpretation could
disagree with the actual reader. Three initially failing regressions demonstrate
lost AIFF speaker roles, refused Matroska AAC timing and an ADTS count estimated
as 10,240 instead of the original 11,264 coded frames after a scanned prefix.

Shared admission now locates the same marker with the same registry, skips ID3
bodies by checked extents and restores the retained file cursor. WAVE/AIFF form
extents are relative to that origin. Matroska block offsets and SeekPositions
retain the actual file/segment bases, following the [element specification](https://www.matroska.org/technical/elements.html).
Native scanned ADTS reuses the complete access-unit inventory, without guessing
duration from bitrate. The catalogue's bounded ADTS inspector still recognizes
only a stream start or contiguous leading ID3; native discovery does not grant
new catalogue admission for arbitrary file prefixes.

Owned AIFF, WAVE and Matroska references now retain every sample through both
plain prefixes and valid ID3 metadata. The AIFF control retains its distinct
side-speaker bitmap; WAVE still refuses missing multichannel positions. A linked
playback/analysis control compares all samples and exact counts for four file
families. A separate MP4 control retains refusal of an unqualified leading UUID
box: the pinned MP4 reader does not admit that arrangement, and this change does
not introduce a parser or timing fallback for it. Original fixtures, their
hashes and all source tags remain unchanged. Local PCM cache admission advances
so older derived artifacts cannot conceal the corrected speaker/timing rules.

## Ogg FLAC, DST and SACD follow-up — 2026-10-29

Ogg FLAC now reuses the native FLAC STREAMINFO and Vorbis-comment readers, preserving integer precision, original duration and embedded-art indication. On-demand extraction reassembles bounded Ogg FLAC metadata and reuses Lofty's picture parser, so the marked cover is actually available without rewriting the source. Lossless FLAC/WAV export retains every original PCM32 bit; legacy cached unknown-precision entries still refuse lossless planning. A known STREAMINFO count takes precedence over the tail; unknown counts use a matching CRC-valid Ogg granule. The existing metadata window remains bounded. Original mono16, surround24 and correlated stereo32 encodings match independent PCM exactly.

The explicitly approved dst-decoder 0.1.2 and anyhow 1.0.102 enable scalar native DST in DFF and SACD images. The local adaptation disables SIMD by default and forbids unsafe Rust in that configuration; original archive/patch hashes, Apache-2.0 license and the additional ISO/Philips notice are retained. No decoder executable is installed or launched. DFF admission validates FRTE/frame extents/counts and all-or-none interleaved CRCs. The DSDIFF polynomial protects the original interleaved DSD bits, before filtering. DST is admitted at DSD64/128/256; raw DSD512 remains separate.

Native SACD input validates master/area TOCs, named stereo/5ch/6ch configurations, timed/sector track tables and bounded sector packets. It supports raw formats 2/3 and DST, retains the actual image descriptor and never extracts a temporary audio file. Default opening chooses the stereo programme where present. `RawSource::from_sacd_track` and `PcmStreamDecoder::open_sacd_track` select an explicit zero-based area/track. The catalogue now keeps one physical image and creates a separate Track/Recording for every track in the preferred area. Source selections retain and revalidate exact TOC boundaries; PCM, DoP, queues, relative seeks, waveforms, normalization identities and private history use that selection. No virtual filesystem path is invented. See [catalogue storage and migration](sacd-catalogue.md).

DSF's seven standard channel types and DFF's admitted named orders now retain one through six channels and their genuine mask. Source one-bit depth/clock remain distinct from listening PCM. Compressed DSD does not report an invented uncompressed encoded bitrate. DoP device admission remains its narrower mono/stereo output contract.

The owned [DST](../../crates/aede-audio/tests/fixtures/dst/README.md) and [SACD](../../crates/aede-audio/tests/fixtures/sacd/README.md) corpora preserve every original bit. An independent encoder plus FFmpeg qualify compressed frames; a separately built SACD extractor verifies every track of every logical-sector image. These development tools are absent from routine tests and runtime. Cancellation, late read/CRC errors and invalid track selections remain errors; no failed frame's replacement silence is published as successful audio. Existing reference PCM/filter coefficients are unchanged. Source qualification is distinct from native-platform throughput, installed Apps, device output and full Scarlet Book certification.

For ALAC, requiring an explicit chan above stereo by default prevents assigning unknown speakers contrary to [Apple's cookie description](https://github.com/macosforge/alac/blob/master/ALACMagicCookieDescription.txt); it does not reduce the eight-channel ceiling. Tune's Symphonia parser explicitly documents its default-role assumption as a limitation. Tune's refusal of floating APE is likewise its adapter policy, not a Monkey's Audio format restriction. The shared reader keeps its independently referenced floating MACF support.

## PCM export and interruption settings

Separate SACD tracks export as original-bit DFF or explicit filtered PCM24 at 88.2 kHz in WAV/FLAC. Raw and DST stereo/multichannel fixtures retain exact selected counts and identical quantized PCM across WAV/FLAC, including normative side-surround metadata. WAV has an explicit RIFF 4 GiB ceiling; FLAC uses the existing encoder over bounded native PCM. Protected native/Ogg FLAC probing admits RFC 9639 speaker-mask declarations rather than relabelling source positions. The configurable 0–100 ms PCM command ramp retains 5 ms by default and never changes natural joins or DoP words. These are independently implemented first-party changes; the Tune sources cited above remain comparison evidence.

## Sequential Vorbis links

The shared native decoder follows Xiph's [Ogg/Vorbis framing rules](https://www.xiph.org/vorbis/doc/oggstream.html): sequential complete logical streams with distinct serials, three headers per link and an unchanged clock/speaker layout. A bounded page scan validates CRCs, sequence/continuation flags and EOS before opening byte-limited link readers. Each link gets its own decoder delay/final-granule trimming; a demuxer reset is never mistaken for EOF. PCM admission revision v10 expires older derived caches while retaining attributed source reports. No full compressed file or decoded programme is held in memory; opening/indexing does read all compressed pages to establish these boundaries. Metadata retains first-link tags and aggregates playable duration. A per-file metadata revision forces one fresh Vorbis read for legacy cached rows even if bytes/timestamps are unchanged; inaccessible rows keep their old marker until successfully read. Rate/layout changes, multiplexing, reused serials, incomplete tails and malformed pages remain explicit refusals. Ogg Opus/FLAC chaining is a separate unsupported profile.

Original encoded Vorbis fixtures verify exact concatenated samples, short links, independent Xiph reference samples, prefix crops, link-relative seeking, aggregate duration, corruption and permanent retirement on cancelled reads. This is software verification, not a claim about every encoder or hardware output.
