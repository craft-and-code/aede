#!/usr/bin/env python3
"""Owned signals; cladst is a development-only encoder, never a product dependency."""
import hashlib
import json
import math
from pathlib import Path
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
ENCODER = sys.argv[1] if len(sys.argv) > 1 else 'cladst'

def chunk(name, data):
    return name + struct.pack('>Q', len(data)) + data + bytes(len(data) % 2)

def raw_dff(rate, channels, frames=3):
    count = rate // 75 // 8 * frames
    planes = []
    for channel in range(channels):
        encoded = bytearray(count)
        error = 0.0
        for sample in range(count * 8):
            amplitude = 0.35 * math.sin(2 * math.pi * (997 + channel * 2004) * sample / rate)
            bit = 1 if amplitude + error >= 0 else -1
            error += amplitude - bit
            if bit > 0:
                encoded[sample // 8] |= 1 << (7 - sample % 8)
        planes.append(encoded)
    data = bytes(planes[c][i] for i in range(count) for c in range(channels))
    names = {2: b'SLFTSRGT', 5: b'MLFTMRGTC   LS  RS  ', 6: b'MLFTMRGTC   LFE LS  RS  '}[channels]
    prop = b'SND ' + chunk(b'FS  ', struct.pack('>I', rate))
    prop += chunk(b'CHNL', struct.pack('>H', channels) + names) + chunk(b'CMPR', b'DSD \x00')
    body = b'DSD ' + chunk(b'FVER', bytes([1, 5, 0, 0])) + chunk(b'PROP', prop) + chunk(b'DSD ', data)
    return b'FRM8' + struct.pack('>Q', len(body)) + body, data

with tempfile.TemporaryDirectory(prefix='aede-dst-fixtures-') as folder:
    folder = Path(folder)
    for multiple, channels in [(64, 2), (128, 2), (256, 2), (64, 5), (64, 6)]:
        name = ('stereo' if channels == 2 else 'surround' + str(channels) + '-') + str(multiple)
        raw, bits = raw_dff(44100 * multiple, channels)
        source = folder / (name + '.dff')
        source.write_bytes(raw)
        output = ROOT / (name + '.dff')
        subprocess.run([ENCODER, str(source), str(output), '-v', '-f'], check=True)
        # cladst 0.1.0 writes the first N roles of a 5.1 template even for
        # five channels. Preserve the source's actual five-channel declaration;
        # the compressed elementary frames themselves are unchanged.
        if channels == 5:
            encoded = bytearray(output.read_bytes())
            at = encoded.index(b'CHNL') + 14
            encoded[at:at+20] = b'MLFTMRGTC   LS  RS  '
            output.write_bytes(encoded)
        (ROOT / (name + '.dsd')).write_bytes(bits)
        # FFmpeg's independent DST decoder must produce exactly the same PCM
        # as its raw-DSD decoder, using its own identical FIR on both paths.
        def ffmpeg(path):
            return subprocess.check_output(['ffmpeg', '-v', 'error', '-i', str(path), '-map', '0:a:0', '-f', 'f32le', '-'])
        assert ffmpeg(output) == ffmpeg(source), name
        data = output.read_bytes()
        frame = data.index(b'DSTF')
        assert data[frame + 12] & 128, 'reference must use actual compression'
files = [p for p in ROOT.iterdir() if p.suffix in ['.dff', '.dsd']]
(ROOT / 'sha256.json').write_text(json.dumps({p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(files)}, indent=2) + '\n')
