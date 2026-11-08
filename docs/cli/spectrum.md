# spectrum — Create spectrograms beside the selected music

The candidate spectrum implementation draws images beside selected catalogued music using FlacCompagnon's shared Rust FFT and PNG renderer. A spectrogram shows frequency content over time; a visual cutoff can inform an investigation but is not by itself proof that audio was transcoded.

The standard green 1200×627 plot is the default; --size full uses 1800×940. The legacy half spelling selects standard. Native PCM and the admitted DSF/DFF DSD64/128 mono/stereo profile need no FFmpeg executable. Unsupported native configurations retain explicit optional compatibility decoding; FFT and rendering stay in Rust.

Current version-stamped pictures are reused unless --full is supplied, including when only the size changed. Historical unstamped images regenerate once; freshness compares source size and its full modification timestamp. --dry-run lists planned outputs without drawing, and --threads controls concurrent work. Shared candidate APIs still require coordinated publication. An explicit `--spectrum-settings JSON` instead binds cache freshness to the selected geometry and palette as well as the source.

Invalid `--threads` values are refused before work, including empty selections, already-current pictures and `--dry-run` previews.

The command creates sidecar images and needs write access to those folders; original music is read only. When tools/decoding fail, inspect the reported filename and verify format/tool availability before retrying. Use analyze for stored numerical measurements rather than interpreting an image as a checksum.

Rendering uses an isolated temporary output, then replaces the final picture only after success. Existing destination links and special files are refused before rendering and publication. A failed attempt preserves the previous picture; other selected tracks continue. Any picture failure makes the final command and its administrative server task fail, while keeping completed images.

## Syntax and arguments

```text
aede spectrum [folder…]
```

Optional catalogued folders; no argument covers the catalog.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--full` | Redraw existing spectrograms, including when changing the requested size. |
| `--spectrum-settings JSON` | Portable `{width,height,palette,colors}` drawing settings; width/height 64–8192, maximum 16,777,216 plot pixels, palette green/blue/amber/violet/custom, one to three RGB accents. `--size` overrides its dimensions when explicitly supplied. |
| `--size VALUE` | With fetch --covers: 250, 500, 1200 (default) or original. With spectrum: standard (default) or full; half remains an alias. |
| `--threads N` | Number of worker threads. A positive integer fixes the count; 0 selects an automatic count. Plain copying defaults to one worker. |
| `--dry-run` | Preview the work without making downloads or creating outputs. It can still validate tools and inputs. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede spectrum "$HOME/Music/Jazz" --dry-run
aede spectrum "$HOME/Music/Jazz" --size full --full
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[analyze](analyze.md), [copy](copy.md).

Detailed existing guide: [spectrograms.md](../spectrograms.md).
