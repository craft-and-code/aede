# integrity — Compare whole-file SHA-256

```sh
aede integrity "/Music/Example.flac" --json
aede integrity "/Music/Example.flac" KNOWN_SHA256 --json
```

Reads one explicit regular file, without changing it or opening the catalogue. The optional third positional is a 64-digit hexadecimal SHA-256 reference obtained earlier from a trusted copy. `--json` prints version, scope, algorithm, status, byte count, actual digest and optional expected digest. An absent reference gives `missing_reference`, never `verified`. A mismatch prints `failed` and exits unsuccessfully. Invalid references, cancellation and a file changed during reading cannot publish a verified comparison. `--data` is refused.

This deliberate full-file read covers tags, artwork and container bytes as well as audio. It is separate from decoder CRC/MD5, album loudness evidence and playback transport. A newly recorded baseline detects subsequent changes; it does not prove the first copy was correct. Store that baseline separately with your backups. Playback does not silently read the whole file a second time.
