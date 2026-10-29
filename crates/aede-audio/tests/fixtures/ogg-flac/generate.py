#!/usr/bin/env python3
"""Owned Ogg FLAC encodings; reference media tools are development-only."""
from pathlib import Path
import hashlib
import json
import struct
import subprocess
import tempfile
import zlib

root = Path(__file__).resolve().parent
parity = root.parent / 'format-parity'

def run(*args):
    subprocess.run(list(map(str, args)), check=True)

def chunk(kind, body):
    return struct.pack('>I', len(body)) + kind + body + struct.pack('>I', zlib.crc32(kind + body))

with tempfile.TemporaryDirectory(prefix='aede-ogg-flac-') as directory:
    temporary = Path(directory)
    picture = temporary / 'cover.png'
    png = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 2, 2, 8, 2, 0, 0, 0))
    png += chunk(b'IDAT', zlib.compress(b'\0' + bytes([0, 80, 160] * 2) + b'\0' + bytes([160, 80, 0] * 2)))
    picture.write_bytes(png + chunk(b'IEND', b''))
    mono = temporary / 'mono.wav'
    run('ffmpeg', '-v', 'error', '-nostdin', '-y', '-i',
        root.parents[3] / 'aede-core/tests/fixtures/track.flac', mono)
    for name, source, extra in [
        ('mono16.oga', mono, ['--picture=' + str(picture)]),
        ('surround24.oga', parity / 'pcm24.wav', []),
        ('stereo32.oga', parity / 'stereo32.s32le',
         ['--force-raw-format', '--endian=little', '--sign=signed',
          '--channels=2', '--bps=32', '--sample-rate=96000']),
    ]:
        target = root / name
        run('flac', '--silent', '--force', '--ogg', '--no-padding', '--no-seektable',
            '--tag=TITLE=Ogg catalogue reference', '--tag=ARTIST=Generated fixture',
            '--tag=ALBUM=Native container references', *extra, '-o', target, source)
        run('ffmpeg', '-v', 'error', '-nostdin', '-y', '-i', target, '-f', 'f32le', str(target) + '.f32')

manifest = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(root.iterdir())
            if p.is_file() and p.suffix not in {'.py', '.md', '.json'}}
(root / 'sha256.json').write_text(json.dumps(manifest, indent=2, sort_keys=True) + '\n')
