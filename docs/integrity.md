# Are the files still intact?

`aede check` verifies the checksums carried by supported audio containers. It reads the selected catalogued files without modifying them and without requiring a reference copy. This is a container-integrity check, not a full acoustic analysis.

| Container | What is verified |
| --- | --- |
| FLAC | CRC-16 of frames and CRC-8 of frame headers |
| Ogg (Vorbis, Opus) | Page CRC-32, logical-stream page order, packet boundaries and beginning/end markers |
| MP3, MP4, WAV, AIFF and other unsupported checks | No checksum supported by this command |

An unsupported checksum result does not mean that the format can never contain a checksum, nor that the file has been proved healthy. The distinction is what this Aède implementation checks.

FLAC checks also compare verified frame samples with a known STREAMINFO total, catching loss of whole frames whose surviving CRCs still match. A zero total remains unknown, as defined in [RFC 9639 §8.2](https://www.rfc-editor.org/rfc/rfc9639.html#section-8.2); this adds no decoded-audio MD5 verdict. Use `check --full` to refresh earlier stored verdicts under the stronger check.

The check also verifies each frame number or starting sample position, including when the total sample count is unknown. That detects reordered or repeated frames whose checksums still match. [RFC 9639 §9.1.5](https://www.rfc-editor.org/rfc/rfc9639.html#section-9.1.5)

Ogg checks require consecutive pages and beginning/end markers for every observed logical stream, including chained or multiplexed streams. Packet continuation between pages must agree with the segment lengths, and the final page must complete any pending packet. Missing or repeated whole pages cannot pass merely because surviving CRCs match. These boundaries come from [RFC 3533 §4](https://www.rfc-editor.org/rfc/rfc3533.html#section-4). Use `check --full` to refresh earlier Ogg verdicts.

Each page must also use Ogg version 0 with the reserved header flags unset. A matching CRC alone cannot establish that the header is valid.

A beginning-of-stream page must carry the start of a nonempty identification packet. An empty end page can still close a stream whose last packet is complete. [RFC 3533 §3](https://www.rfc-editor.org/rfc/rfc3533.html#section-3)

For compatibility with legacy taggers, Aède accepts one complete 128-byte ID3v1 trailer after a closed Ogg stream. It is not counted as an audio page. Short, overlong or unrecognized trailers remain damaged, and a trailer cannot close an unfinished stream.

The report distinguishes:

- **Not verified:** no current verdict has been established.
- **No checksum:** this command has no supported container checksum to verify.
- **Intact:** the supported checks matched for the inspected file.
- **Damaged:** a supported check failed; inspect the reported frame/page and reason.

Unreadable files are reported separately and retain no successful verdict. The current handler can finish with process exit code 0 while reporting unreadable files or damaged verdicts. Read the report; exit status alone is not an integrity certificate. `doctor` also reports held damage and files still unverified.

Verification requires the complete stream. The current reader refuses more than 2 GiB of FLAC audio frames after metadata, or more than 2 GiB for an entire Ogg file. These files are reported as read errors, without a new verdict; a checked prefix never establishes that the whole file is intact. A file whose size changes while it is being read is also refused. A failed recheck removes that file's previous verdict, so the next ordinary check retries it; fingerprints and analyses are retained. Earlier versions could record a prefix-only verdict at the read limit. Existing verdicts remain reusable until explicitly rechecked: run `check --full` on folders containing large files verified by an earlier version.

## Reuse and current scope

Verdicts live in `conclusions.json` and attach to unchanged catalogued files. A regular scan preserves current conclusions. A normal check reuses a stored verdict after confirming that the source is still present and that its size and modification time match the catalogue. When a file is missing or changed, the report marks it unverified and keeps the stored verdict. An explicit `--full` recheck reads the files again and follows the failed-recheck policy above.

Before recording a verdict, `check` compares the opened file's size and modification date with the catalogue, including fractional seconds when available. If they differ, run `aede scan` before retrying. Changes detected during verification also prevent a new verdict.

```sh
aede check
aede check "/path/to/music/album" --full
```

Folder restrictions select catalogued files under those folders. Scan new music first. An intact container checksum does not prove that the file was never re-encoded, that it matches a separate original, or that the drive will retain it indefinitely.

## The Physical Toll: How long it takes, and how to start small

Verification reads the selected files; storage throughput and file size dominate large-library time. No fixed duration is promised for a NAS or drive. Start with one album/folder and expand once you understand the report.

Completed batches are saved every 250 files and when the run completes. Stopping a locally running check with Ctrl-C loses at most the batch in progress; the next run can reuse saved current verdicts. This preserves completed work, not protection against storage failure. Back up conclusions and original music separately.

On Unix with a matching local server, check delegates to it. Closing the CLI or pressing its Ctrl-C disconnects display but does not stop the accepted check. Explicit `cancel` supports delegated scan/fetch only. Graceful server shutdown waits for accepted commands, including check. See [operating guidance](operating.md).

### The Limits of the Container

FLAC's audio MD5 describes decoded audio and needs a decode to compare. The container-only `aede check` command does not verify it. Playback now compares it during its normal decode, while `aede analyze` or imported [FlacCompagnon reports](imported-analyses.md#what-another-tool-found) can provide a separately attributed decoded-audio MD5 result.

A CRC pass and a decoded MD5 mismatch can coexist: they test different properties. A mismatch needs investigation; it does not by itself prove a particular editing history. Spectral source-quality inferences are also distinct from either checksum.

## FLAC audio MD5 during playback

`aede play` and native PCM playback verify a present FLAC STREAMINFO audio MD5
using the same progressive decode that supplies audio. The shared reference FLAC
codec, accessed through the Symphonia decoder interface, computes it from original integer samples before conversion to
`f32`, downmix, gain, sample-rate conversion or other DSP. There is no extra
full-file preflight decode and no change to music or tags.

![FLAC STREAMINFO supplies a reference; decoded integer PCM feeds MD5 before DSP and output. Comparison happens at complete EOF, with no returned DAC signal hashed.](../site/assets/audio/flac-md5.svg)

*Synthetic flow diagram: STREAMINFO reference and the original PCM checksum meet at EOF (end of file). The DSP/output branch is separate; this is not a checksum of the signal received by the DAC.*

This source check is independent of the local playback policy. Playback without
effects and playback with DSP use the float decoder's verified FLAC path;
strict playback uses the integer decoder's same FLAC validator. Choosing an
audio sink does not turn verification off: ffplay receives PCM already decoded
by Aède. FFmpeg decoding fallback is limited to supported Opus/AAC/ALAC sources,
not a way to retry FLAC after an integrity error. Strict source admission
admits native 16/24/32-bit mono/stereo FLAC; ordinary verified playback
also handles supported Ogg FLAC.

The checksum covers all decoded channels and samples; a zero checksum means
the value is unknown, as specified in [RFC 9639, section
8.2](https://www.rfc-editor.org/rfc/rfc9639.html#section-8.2). It can expose an
audio inconsistency even when container checks pass. MD5 is a consistency
check, not cryptographic proof of origin or authenticity; see [RFC
6151](https://www.rfc-editor.org/rfc/rfc6151.html).

The decoder's `flac_md5_status` distinguishes `Pending`, `Verified`,
`NoSignature` and `Mismatch`. Verification finishes only when decoding reaches EOF. Stopping
or skipping before EOF leaves a present checksum pending, without a successful whole-track
verdict. A zero STREAMINFO MD5 permits playback with `NoSignature`; it is not
reported as a verified digest. A mismatch is a decoding error, prevents natural
completion and discards any new full-track loudness result. The native PCM
route reports `decode_failed`; already delivered audio cannot be recalled.

Progressive seeking still decodes and discards the prefix before playing the
suffix. If that decoder subsequently reaches EOF, it has inspected the entire
track and can verify its MD5 even though the listening history remains
incomplete. Decoding verification and listening completion answer different
questions.

This runtime status does not write an integrity verdict or analysis to
`conclusions.json`. Existing Aède or FlacCompagnon conclusions do not bypass the
current decode's comparison. Other codecs retain their existing behavior.
Subsonic/OpenSubsonic streams original encoded bytes without this decode, so
decoded-audio verification there belongs to the client. The same limitation
applies to selected-original device casting. PCM WAV does not carry the FLAC
STREAMINFO audio digest; it must not be labelled MD5-verified simply because
strict playback accepts its integer samples.

Native and Ogg FLAC sources use the same integer-sample validator. Source frame
counts and frame format declarations are checked; missing, repeated or reordered
native frames are errors even without a stored signature. The admitted shared libFLAC 1.5.0 reference path supports integer precision through 32 bits, including correlated stereo with a 33-bit side channel and explicit 32-bit frame headers. Those profiles retain original-integer MD5 verification before f32 conversion; supported container/source boundaries still apply. Native
FLAC playback skips optional metadata bodies on the original opened descriptor and
exposes only STREAMINFO and encoded audio to the demuxer; large artwork is not
decoded or capped for playback. At most 65,536 metadata headers are accepted,
including zero-length blocks, to bound opening work. No source bytes are rewritten.

This is not a certificate for all container bytes. Optional metadata content,
trailing non-audio data and every Ogg page/link are outside the decoded MD5
verdict. Keep the separate container check when investigating structural errors.

The digest is accumulated during decoding and compared with STREAMINFO once
the complete source reaches EOF. It is not a continuous comparison between
Aède and the audio sink, and it does not hash a returned signal from the DAC.
A DSP output intentionally differs from the source reference. Exact adapters,
frame accounting and output-error checks establish separate software facts;
digital loopback capture is required to validate a physical route's sample
identity. A verified source MD5 does not establish that an operating-system
mixer, driver, receiver or DAC left the submitted audio unchanged.

For command syntax, threads, stored verdicts and practical limits see [check](cli/check.md). For read-back of newly copied destination files see [copy](cli/copy.md); it has different verification semantics.

For an explicit complete decoding test without playback, use [`check --decode-test`](cli/check.md#full-decode-test). This is separate from persisted container CRC verification.

## Rip journals and retained observations

Album EAC verification counts each journal once when several catalogue paths reach the same disc folder. A journal beside a disc prefers the tracks in that physical folder, even when they were scanned through a directory alias. If a recognized journal appears, disappears or changes during verification, the operation keeps the previous report and references. Rerun verification against the updated journal set.

A retained file observation records the byte count from the same source snapshot used to confirm the read. The integrity store refuses repeated JSON object keys and first observations whose digest differs from the reference they claim to establish.

Retained observations and rip references preserve exact catalogue paths, including literal tabs and line breaks in native filenames. Resuming a check reevaluates watched roots and exclusions before reusing a completed observation, even if its file snapshot is unchanged.

## Scoped shared playback evidence

Shared ordinary FLAC decoding now requests the embedded original-PCM MD5 verification, as the core FLAC route already did. Canonical lossless integer WavPack with 16/24/32-bit storage compares its embedded MD5 against original signed little-endian integers before f32 conversion. Alternate checksum domains, float and lossy variants remain explicitly unsupported; an absent reference is `missing_reference`. A wrong digest fails playback instead of becoming natural EOF. CRC evidence describes decoded audio frames, not every metadata byte. Interrupted, unsupported, missing-reference and failed evidence never become a global healthy verdict. SACD image evidence is limited to the selected programme.

Single-stream PCM format frames advertise `pcm_integrity: "sha256"`; EOF carries `pcm_sha256` and optional `source_integrity`. SHA-256 covers precisely the transmitted f32le bytes, including any server processing. Phémios hashes those received bytes before conversion/local DSP and compares only at matching epoch/frame count/EOF. Seek starts another digest; a partial visit stays partial. Older engines without that advertisement remain unverified. Queue streams and DoP do not advertise this comparison. This detects stream changes, not an authenticated source or DAC output. Original 32-bit integer PCM can lose low bits when converted to f32 before transport, even when transport SHA-256 matches.

[`aede integrity`](cli/integrity.md) performs a separate explicit whole-file SHA-256 comparison, with optional `ring` already approved and shared via `integrity-sha256`. Minimal builds can omit it. A first observation without a known reference does not certify the original rip.

Local PCM cache admission expires older derived metrics when native source checks become stricter. The MD5-verifying admission revision invalidates earlier local track/programme loudness and other PCM-derived cache entries without erasing attributed imported reports. Retained acoustic measurements are not source-integrity evidence; playback still performs its own scoped source checks.

## Integer playback transport

The explicit authenticated `s32le_v1` route uses the shared SDK’s `integer_sha256_v1`: canonical typed source/stream identity, ordered original-depth i32le PCM and terminal source range. Bounded frame headers also reject stream/epoch/order/precision mismatches. ACK-window reframing preserves the digest domain. Complete EOF comparison verifies received PCM only; a failed or abandoned prefix stays unverified. It does not prove device consumption, physical output or an original rip’s authenticity. FLAC source MD5 remains separate and WAV receives no fabricated source checksum. See the [integer route](design/integer-pcm-route.md).
