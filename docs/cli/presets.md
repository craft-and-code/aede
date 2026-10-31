# presets — Shared local DSP presets

The CLI, Phémios and FlacCompagnon use the same private local-user library. It does not depend on a catalogue or server account. Built-in Neutral and Peak protection templates are read-only; duplicate one before editing it. Updating the library never changes a running player.

```sh
aede presets list
aede presets copy builtin-protected "Listening"
aede presets rename user-1 "Desk"
aede presets export user-1 > desk-preset.json
aede presets import another-preset.json
aede presets profile user-1 > profile.json
aede presets save "Travel" --dsp-profile profile.json
aede presets replace user-1 --dsp-profile profile.json --yes
aede play --dsp-preset user-1 "/Music/Example album"
aede presets delete user-1 --yes
```

Use `--json` for a machine-readable library list. `export` writes a named portable preset to stdout; `profile` writes its bare playback profile, suitable for `--dsp-profile`. Imports retain inline IR coefficients and optional source attribution, allocate a local ID and refuse conflicting names. A profile or library from an unsupported version is an explicit error, never an excuse to erase existing records. Deletion and replacement require `--yes`.

The shared directory is `~/Library/Application Support/aede/dsp-presets` on macOS, `%APPDATA%/aede/dsp-presets` on Windows and `$XDG_CONFIG_HOME/aede/dsp-presets` (otherwise `~/.config/aede/dsp-presets`) on other systems. An absolute `AEDE_PRESETS_DIR` selects an explicit isolated library. `--data` is refused here because it selects a catalogue, not renderer configuration. See the [shared preset contract](../design/shared-audio.md#shared-local-preset-library) for limits, conflict handling and file reservations.

Named presets use the ordinary shared DSP path. `--dsp-preset` cannot be combined with `--dsp-profile`, independent tone/normalization flags, device-only listing or original-bit policies. Source audio, tags and original analyses remain unchanged.

## Import prepared AutoEq settings

`aede presets import-autoeq "Studio headphones" studio-parametric.txt` creates a new protected preset without changing playback. The shared importer reads one explicit `Preamp: n dB` plus 1–32 sequential `Filter n: ON|OFF PK|LSC|HSC Fc n Hz Gain n dB Q n` slots. It preserves OFF slots and `#` comments. Input is UTF-8, bounded to 64 KiB; units, unsupported commands/shapes and out-of-range values are refused. Preamp remains −12 to +12 dB, gains ±24 dB, Q 0.1–20 and retained frequencies 10–96000 Hz; active playback must also satisfy its actual Nyquist limit. Nothing is silently clipped or truncated.

The preset retains the original controls and attribution through export/import. Later DSP edits are marked separately from the imported baseline. It can be inspected/edited in either shared editor, then applied explicitly. This local import uses no catalogue or network service.


## Search prepared AutoEq profiles

`aede presets search-autoeq "HD 650" --json` explicitly loads the reviewed catalogue if absent, then matches locally. An optional numeric `OFFSET` selects the next page; `refresh-autoeq QUERY [OFFSET]` explicitly refetches the pinned index. The reply includes its pinned `revision`, distinct source/measurement variants and numeric result IDs. Pass both values to `aede presets download-autoeq REVISION ID "Studio headphones"` to download that exact selection and save a new protected preset. Existing presets are not overwritten and playback is unchanged. Search terms remain local. Download requests only the selected public profile path; no audio or library metadata is uploaded.

The catalogue/cache and attribution are shared with the two editors. Cached data remains usable offline; unsupported controls, network/cache errors and revision mismatches are explicit refusals. The official source and the source revision remain visible in portable exports. See [catalogue service](../design/shared-audio.md#explicit-autoeq-catalogue-service).

Online access uses the optional shared `network` feature, enabled by the CLI’s ordinary `fetch` feature. Without it, existing cache entries remain usable and cache misses return an explicit error.

## Inspect a renderer preset

`aede presets inspect ID RATE` emits the shared EQ/effects JSON preview at an explicit PCM clock, without playback or network access. It includes advanced crossfeed controls/ranges/recipes, protection latency/reserve and any adapted IR summary/envelope/frequency response. This is a draft inspection, not a device measurement. For example: `aede presets inspect builtin-protected 48000 > response.json`.
