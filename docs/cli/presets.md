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
