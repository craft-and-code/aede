#!/usr/bin/env python3
"""Opt-in macOS RSS regression for resuming a copy with a stale playlist."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("this optional RSS measurement requires macOS /usr/bin/time -l")
    binary = args.binary.resolve()
    root = Path(__file__).resolve().parents[1]
    environment = dict(os.environ, NO_COLOR="1")
    for key in [
        "AEDE_DESKTOP_LEASE",
        "AEDE_DELEGATED_CHILD",
        "AEDE_DELEGATED_DATA_DIR",
        "AEDE_UNAVAILABLE_ROOTS",
        "AEDE_ADMIN_TOKEN",
    ]:
        environment.pop(key, None)

    with tempfile.TemporaryDirectory(prefix="aede-copy-memory-probe-") as temporary:
        directory = Path(temporary).resolve()
        music, output, data = (directory / name for name in ["music", "output", "data"])
        music.mkdir()
        output.mkdir()
        source = music / "01.flac"
        shutil.copy2(root / "crates/aede-core/tests/fixtures/track.flac", source)
        original = source.read_bytes()

        def run(words, timed=False):
            command = [str(binary), "--data", str(data), *map(str, words)]
            if timed:
                command = ["/usr/bin/time", "-l", *command]
            result = subprocess.run(command, env=environment, capture_output=True, text=True)
            peak = None
            if timed:
                match = re.search(r"(\d+)\s+maximum resident set size", result.stderr)
                if match is None:
                    raise RuntimeError(f"time did not return RSS statistics: {result.stderr}")
                peak = int(match.group(1))
            return result, peak

        result, _ = run(["scan", music, "--threads=1"])
        assert result.returncode == 0, result.stderr
        copy = ["copy", output, "--extras=none", "--playlists", "--threads=1"]
        result, _ = run(copy)
        assert result.returncode == 0, result.stderr
        playlist = output / "aede-selection.m3u8"
        planned_size = playlist.stat().st_size

        def stores():
            return {
                path.name: path.read_bytes()
                for path in data.iterdir()
                if path.suffix in [".json", ".sqlite3"]
            }

        before = stores()
        result, control = run(copy, timed=True)
        assert result.returncode == 0, result.stderr
        size = 64 * 1024 * 1024
        with playlist.open("wb") as stream:
            stream.truncate(size)
        result, stale = run(copy, timed=True)
        assert result.returncode != 0, result.stdout
        assert "existing playlist differs" in result.stdout + result.stderr, result
        assert playlist.stat().st_size == size
        assert source.read_bytes() == original
        assert stores() == before
        extra = stale - control
        report = {
            "stale_destination_bytes": size,
            "planned_bytes": planned_size,
            "control_peak_rss_bytes": control,
            "stale_peak_rss_bytes": stale,
            "extra_peak_rss_bytes": extra,
            "budget_extra_bytes": 24 * 1024 * 1024,
            "sources_and_stores_preserved": True,
        }
        print(json.dumps(report), flush=True)
        assert extra < report["budget_extra_bytes"], (
            "a stale destination playlist must not be loaded wholly into memory"
        )


if __name__ == "__main__":
    main()
