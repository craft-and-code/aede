#!/usr/bin/env python3
"""Independently inspect synthetic before/after files emitted by the tag-edit tests.

Optional development check; FFprobe is not a product/runtime dependency.
"""
import argparse
import json
import shutil
import subprocess
from pathlib import Path


def probe(executable, path):
    result = subprocess.run(
        [executable, "-v", "error", "-show_streams", "-show_packets", "-show_data_hash",
         "sha256", "-show_format", "-of", "json", str(path)],
        capture_output=True, text=True, check=True,
    )
    if result.stderr:
        raise RuntimeError(result.stderr)
    return json.loads(result.stdout)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--ffprobe", default=shutil.which("ffprobe"))
    args = parser.parse_args()
    if not args.ffprobe:
        parser.error("FFprobe is required for this optional independent check")
    for extension in ("mkv", "webm", "avi", "multichannel.mkv"):
        before = probe(args.ffprobe, args.directory / f"original.{extension}")
        after = probe(args.ffprobe, args.directory / f"edited.{extension}")
        if before["packets"] != after["packets"]:
            raise RuntimeError(f"{extension}: encoded bytes, packet timing or positions changed")
        if before["streams"] != after["streams"]:
            raise RuntimeError(f"{extension}: stream descriptors, codec data, speaker/clock facts or scoped metadata changed")
        if before["format"]["duration"] != after["format"]["duration"]:
            raise RuntimeError(f"{extension}: duration changed")
        tags = {key.lower(): value for key, value in after["format"].get("tags", {}).items()}
        if tags.get("title") != "Un titre révisé beaucoup plus long que le titre d’origine":
            raise RuntimeError(f"{extension}: independently read title did not change")
        if extension == "multichannel.mkv":
            audio = next(stream for stream in after["streams"] if stream["codec_type"] == "audio")
            if (audio["channels"], audio["sample_rate"], audio["bits_per_raw_sample"]) != (6, "96000", "24"):
                raise RuntimeError("multichannel fixture lost its 96 kHz / 24-bit / six-channel facts")
        print(f"{extension}: {len(after['streams'])} streams / {len(after['packets'])} packets preserved; edited title readable")


if __name__ == "__main__":
    main()
