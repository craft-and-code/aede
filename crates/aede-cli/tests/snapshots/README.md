# CLI output references

The snapshot tests in `../end_to_end.rs` run the real CLI on copies of the checked-in audio fixtures and compare its complete standard output with these files. They disable terminal colors and exclude the scan progress output, which contains elapsed time and a temporary path. Snapshots replace complete fixture file paths and the fixture folder in a local release reference with `<MUSIC>` forms. Both canonical and original spellings use the same reference on Unix and Windows. Literal backslashes in tags are preserved. The fingerprint case uses a single tagged file so it needs no external fingerprinting program.

Run the focused check with:

```sh
cargo test -p aede-cli --test end_to_end snapshot
```

When a presentation change is intentional, run the test, inspect the old and new output, then update the affected reference file in the same change. Do not regenerate all references without reviewing the differences.
