# fingerprint — Compute acoustic fingerprints without using the network

fingerprint decodes local audio to compute a Chromaprint acoustic fingerprint. It does not contact AcoustID. That separate lookup is fetch --identify, allowing a network retry without decoding the same audio again.

With no scope, the default focuses on files lacking title/artist identification, avoiding a full-library decode merely to confirm good tags. An explicit nonblank `TITLE` and either `ARTIST` or its multi-value counterpart `ARTISTS` are sufficient. A valid MusicBrainz recording UUID also identifies the file. An invalid recording tag remains stored and the default selection still checks the title and track artist. Catalogued file or folder paths select explicitly. `--full` includes already identified or fingerprinted files. `--dry-run` previews without decoding or requiring the helper.

Inputs must resolve to regular local files before the helper runs; device files, pipes and protocol addresses are refused. Human-readable paths and fingerprints display terminal controls literally; the stored and exported values keep their original text. A preview creates neither output files nor a data writer lock.

Aède requires Chromaprint’s `fpcalc` on the machine running Aède, on PATH or in a standard macOS Homebrew installation. Install `chromaprint` with Homebrew on macOS or `libchromaprint-tools` on Debian/Ubuntu. The helper provides the duration even if the catalogue has none.

Aède runs `fpcalc -length 0` to process the complete input and retains the default Chromaprint algorithm for AcoustID.

The source must still match its scan and stay stable during fingerprinting. A batch checks each measured file again before saving and keeps the successful measurements for files that are still unchanged. If a file has changed, run `aede scan` before retrying it. Results update `conclusions.json` without republishing the catalogue.

A stored fingerprint containing only whitespace is treated as missing when loading the catalogue or conclusions. Reading an older file leaves it unchanged. Run `aede fingerprint --missing` to calculate the missing fingerprints while keeping existing ones.

`--list` shows stored fingerprints without taking a writer lock. It remains available while a collection is running and cannot be combined with `--full`, `--missing` or `--dry-run`. Name filters for listing and calculation match the title, path and each value in `ARTIST` or `ARTISTS`.

## Syntax and arguments

```text
aede fingerprint [--list | [--missing | --full] [--dry-run]] [path…] [name…]
```

Existing paths restrict the selection to catalogued files or folders. Within that selection any one of the supplied names can match. Use an explicit path such as `./Jazz` to require a folder. A missing path with a directory separator or an audio file extension is refused.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--list` | List the individual stored records or decisions instead of the normal summary/operation. |
| `--full` | Fingerprint all selected files, including named/identified files and stored fingerprints. |
| `--missing` | Fingerprint all selected files that lack a stored fingerprint, including named and identified files. |
| `--dry-run` | Preview the work without making downloads or creating outputs. It can still validate tools and inputs. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede fingerprint "$HOME/Music/Jazz" --dry-run
aede fingerprint --list "$HOME/Music/Jazz" "Miles Davis"
aede fingerprint "$HOME/Music/Jazz"
aede fingerprint --list
aede fetch --identify "$HOME/Music/Jazz"
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[fetch](fetch.md), [check](check.md).

Detailed existing guide: [sources.md](../sources.md).
