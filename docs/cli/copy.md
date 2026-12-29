# copy — Copy a selection to a player, card, or other destination

The local owner's unchecked album tracks are omitted from every copy selection, including queries and collections. An entirely unchecked selection refuses before any destination write. Copied M3U/M3U8 companions retain only selected audio and refer to its final destination names, even without `--playlists`; the flag additionally creates a selection playlist. Source files and existing destination files are not deleted when a track is unchecked.

When remapping a companion playlist, drive-letter paths use letters A–Z. An entry such as `1:/01.flac` can name a directory relative to the playlist on Unix.

copy prepares a separate destination, preserving the source folder tree. Without --query or --collection it selects the whole library. The destination must already exist and have no overlap with any watched root (neither inside it, equal to it nor above it); excluded subfolders inside a watched root are still covered by that guard. Aède never creates the base destination, so an unplugged drive cannot silently become a new folder on the internal disk.

Start with --dry-run. Existing plain copies matching the current source’s size are skipped without content reread, even with --verify. An empty copy is skipped only when the planned size was also zero. If a file needs copying and its size changed since the scan, run `aede scan` before retrying. Existing nonempty converted outputs are also skipped without full validation. --replace deliberately writes and verifies them again when --verify is supplied; size/existence alone does not prove identity. --extras cover copies the selected cover only, images all images, all all sidecars, and none only audio. A real transfer probes character restrictions safely. Preview creates no probe and uses conservative name adaptation; --safe-names or --raw-names override that choice.

Conversion uses FFmpeg except for native DSD-to-WAV export. Only lossless sources are encoded, while already-lossy audio is copied as it stands. --quality is refused without --compress or for lossless targets. --verify rereads ordinary copies and validates converted outputs; it cannot prove that lossy output equals the source. Errors list failed files and return failure after completed copies are kept. Insufficient space and empty selections are reported. Sources and their tags are never rewritten.

Before a planned conversion, Aède checks that the current source is still lossless. If it has been replaced by lossy audio since the scan, Aède asks for a fresh scan and preserves any existing destination file. The same check applies before a fresh comparison encode for `--verify-existing`.

Selected SACD ISO tracks are exported individually as uncompressed DFF with their original DSD bits, clock, speaker roles and boundaries; DST is decompressed natively. No FFmpeg is needed. The source ISO stays unchanged. Numbered filenames carry the track title; embedded tags are not generated. `--playlists` references the destination DFFs. `--verify-existing` compares a freshly generated DFF and needs temporary space. `--compress flac` or `--compress wav` converts each selected track to filtered PCM24 at 88.2 kHz by default, preserving its channels. WAV is native and needs no FFmpeg; FLAC uses the existing FFmpeg encoder. This is a DSD-to-PCM conversion; WAV over the RIFF 4 GiB ceiling and other compression targets are refused.

Ordinary audio files inside supported ISO 9660/Joliet/Rock Ridge or UDF 1.02 data images export individually, retaining their exact encoded bytes and tags. Their internal folder tree appears below `<image>.files/` at the destination; the physical ISO is not copied in place of a selected track. Original export streams the selected member directly. Conversion stages only that member and follows the existing lossless-source/encoder rules. `--playlists` references the individual outputs. With `--verify-existing`, original bytes are compared directly with the image and converted bytes with a fresh encode. The source image remains unchanged. See [data images](../design/data-images.md) for namespace and admission limits.

## Syntax and arguments

```text
aede copy <destination>
```

Exactly one destination folder. Selection belongs in --query or --collection, not extra positional names.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--threads N` | Number of worker threads. A positive integer fixes the count; 0 selects an automatic count. Plain copying defaults to one worker. |
| `--replace` | Write existing destination files again; this does not change watched roots. |
| `--query EXPRESSION` | Pass a relational query expression. Its projection depends on the command: save it, select tracks or retain matching albums/artists. |
| `--extras none\|cover\|images\|all` | Choose sidecar content to copy: none, cover (default), images or all. Embedded artwork is already inside copied audio. |
| `--dry-run` | Preview the work without making downloads or creating outputs. It can still validate tools and inputs. |
| `--verify-existing` | Compare existing plain outputs with their source; converted outputs with a fresh encode using this recipe. Preserve/report mismatches unless --replace is supplied. |
| `--playlists` | Additionally generate a destination selection M3U8; copied M3U companions are always remapped, with omitted entries counted. |
| `--verify` | Read back destination files after copying. For new plain copies compare bytes with bounded memory; for conversion verify the encoded output and duration. |
| `--safe-names` | Adapt filenames to destination restrictions, even if the automatic destination probe would keep them. |
| `--raw-names` | Keep original characters; collision counters still apply. Refused with --safe-names; unsupported names may fail. |
| `--collection NAME` | Use a previously saved collection as the copy selection. Refused with --query. |
| `--compress FORMAT` | Encode lossless sources as mp3, opus, aac, vorbis, flac or wav on the destination. Uses FFmpeg except for native DSD-to-WAV export. Already-lossy sources are copied unchanged. |
| `--quality SETTING` | With lossy --compress only: MP3 V0–V9, Vorbis q0–q10 or a bitrate such as 192k. Not applicable to flac/wav. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede copy "/Volumes/Player" --query "loved" --dry-run
aede copy "/Volumes/Player" --collection Road --verify
aede copy "/Volumes/Player" --query "genre:jazz" --compress mp3 --quality V0 --verify
aede copy "/Volumes/Player" --collection "SACD tracks" --compress flac --verify --playlists
aede copy "/Volumes/Player" --collection "SACD tracks" --compress wav --verify --playlists
```

## Result and errors

Aède checks the actual codec and container of each new conversion before publishing it. A format mismatch preserves any existing destination file. `--verify` additionally checks the converted duration.

Without --replace, different-size plain outputs and empty converted outputs are preserved and reported. Atomic publication of new files requires filesystem hard links and refuses a competing writer's file; this capability is checked before transfer. FAT/exFAT usually requires explicit --replace, which also permits overwriting existing files. Already-complete resumes need no new-file publication. Space checks exclude skipped outputs and account for temporary encodes. Requested-sidecar enumeration errors prevent transfer.

The plan lists tracks, sidecars, bytes and destination; adaptation of names is listed separately. --dry-run returns after this plan without writing audio. A real run reports files written, already present and failed, plus failed paths and reasons. Per-file failures return an error after completed files remain in place; rerunning can resume. A destination missing/overlapping a root, empty selection, invalid conversion setting, missing encoder or insufficient available space is refused. Skipped files are unchecked unless --verify-existing is supplied; the newly encoded-file check uses readable duration with source-duration tolerance when available. PCM/FLAC shorter than one millisecond receives bounded native decoding to establish real samples despite duration rounding; this is not complete source/output equality. Sources remain unchanged.

Destination files and folders use conservative matching of case, common composed/decomposed accents and punctuation. A real transfer checks additional aliases against the destination filesystem before changing real outputs. Linked destination components are refused. Each write uses a private, exclusively created temporary directory. WAV conversion preserves known integer or floating-point PCM source precision; FLAC conversion refuses floating-point PCM sources because it would quantize their samples. DSD conversion uses the explicit filtered PCM24 profile described above. MP3 accepts V0–V9, Vorbis q0–q10, AAC/Opus bitrates; incompatible settings are errors. Fresh-encode comparison can differ across encoder versions or nondeterministic metadata and requires temporary space and the applicable encoder; native DSD-to-WAV comparisons need no FFmpeg.

## Related reading

[query](query.md), [collection](collection.md), [check](check.md).

Detailed existing guide: [copying.md](../copying.md).

`--dsd-pcm-rate 88200|176400|352800` selects native DSD-to-PCM24 conversion with `--compress flac` or `--compress wav`. All three profiles retain the 30-kHz listening filter. The option is refused without FLAC/WAV conversion; original DFF exports retain their DSD clock. Use `--replace` to change the profile of an existing output, or `--verify-existing` to detect a mismatch.

Planning an individual SACD track conversion to WAV checks the RIFF size limit at the chosen sample rate. An oversized WAV is refused during preview. FLAC remains available for these tracks.
