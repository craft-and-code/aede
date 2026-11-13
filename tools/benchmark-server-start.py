#!/usr/bin/env python3
"""Time one complete Aède CLI server startup against a disposable catalogue."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import select
import signal
import subprocess
import sys
import time
from urllib.request import urlopen


def measure(binary: Path, data: Path, tracks: int) -> dict:
    environment = {key: value for key, value in os.environ.items() if not key.startswith("AEDE_")}
    environment["NO_COLOR"] = "1"
    start = time.monotonic()
    with subprocess.Popen(
        [binary.resolve(), "serve", "--bind", "127.0.0.1", "--port", "0", "--data", data.resolve()],
        stdout=subprocess.PIPE,
        env=environment,
    ) as server:
        try:
            ready, _, _ = select.select([server.stdout], [], [], 300)
            if not ready:
                raise TimeoutError("Aède did not announce the listener within five minutes")
            line = server.stdout.readline().decode().strip()
            listener = time.monotonic()
            match = re.fullmatch(r"Aède API: (http://127\.0\.0\.1:\d+)/api/v1/status", line)
            if not match:
                raise RuntimeError(f"Aède did not announce a loopback HTTP listener: {line!r}")

            def read(path: str) -> dict:
                with urlopen(match[1] + path, timeout=30) as response:
                    return json.load(response)

            status = read("/api/v1/status")
            first_status = time.monotonic()
            if status.get("catalog_loaded") is not True:
                raise ValueError("server opened without a catalogue")
            page = read("/api/v1/presentation/tracks?offset=0&limit=50")
            first_page = time.monotonic()
            if page["total"] != tracks or len(page["items"]) != min(tracks, 50):
                raise ValueError("unexpected number of tracks in the running server")
        finally:
            if server.poll() is None:
                server.send_signal(signal.SIGINT)
            try:
                if server.wait(timeout=10) != 0 and sys.exc_info()[0] is None:
                    raise RuntimeError("Aède did not shut down cleanly")
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
                raise
    peak = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    return {
        "tracks": tracks,
        "reader": "SQLite" if page.get("tracks_on_demand") is True else "JSON",
        "listener_seconds": round(listener - start, 3),
        "status_seconds": round(first_status - start, 3),
        "first_page_seconds": round(first_page - start, 3),
        "peak_rss_bytes": peak if sys.platform == "darwin" else peak * 1024,
        "page_sha256": hashlib.sha256(json.dumps(page["items"], sort_keys=True).encode()).hexdigest(),
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("data", type=Path)
    parser.add_argument("--tracks", type=int, required=True)
    args = parser.parse_args()
    print(json.dumps(measure(args.binary, args.data, args.tracks)))
