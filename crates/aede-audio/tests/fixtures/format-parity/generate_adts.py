#!/usr/bin/env python3
"""Rewrap owned LC access units in ADTS; retain independently decoded coded PCM."""
from pathlib import Path
import subprocess

root = Path(__file__).resolve().parent
target = root / 'surround-lc.aac'
subprocess.run(['ffmpeg', '-v', 'error', '-nostdin', '-y', '-i', str(root / 'surround-aac.m4a'),
                '-c:a', 'copy', '-f', 'adts', str(target)], check=True)
subprocess.run(['ffmpeg', '-v', 'error', '-nostdin', '-y', '-i', str(target), '-f', 'f32le',
                str(target) + '.f32'], check=True)
# MPEG-2 LC transports the same access units; qualify its header separately.
mpeg2 = bytearray(target.read_bytes())
at = 0
while at < len(mpeg2):
    mpeg2[at + 1] |= 8
    at += ((mpeg2[at + 3] & 3) << 11) | (mpeg2[at + 4] << 3) | (mpeg2[at + 5] >> 5)
assert at == len(mpeg2)
(root / 'surround-lc-mpeg2.aac').write_bytes(mpeg2)
reference = root / 'surround-lc-mpeg2.temporary.f32'
subprocess.run(['ffmpeg', '-v', 'error', '-nostdin', '-y', '-i', str(root / 'surround-lc-mpeg2.aac'),
                '-f', 'f32le', str(reference)], check=True)
assert reference.read_bytes() == (root / 'surround-lc.aac.f32').read_bytes()
reference.unlink()
