#!/usr/bin/env python3
"""Owned wide-channel and floating-container references; external tools are test-only."""
import math
from pathlib import Path
import struct
import subprocess
import tempfile
from generate_matroska import elements, element

root = Path(__file__).resolve().parent

def ff(*args):
    subprocess.run(['ffmpeg', '-v', 'error', '-nostdin', '-y', *map(str, args)], check=True)

with tempfile.TemporaryDirectory(prefix='aede-channel-edges-') as directory:
    for name, layout, channels in [('wide-aac.mka', '7.1(wide)', 8),
                                   ('back61-aac.m4a', '6.1(back)', 7),
                                   ('surround71-aac.m4a', '7.1', 8),
                                   ('height-aac.m4a', '5.1.2(back)', 8)]:
        source = Path(directory) / 'input.f32'
        samples = [0.2 * math.sin(2 * math.pi * (83 if ch == 3 else 521 + ch * 307) * frame / 48000)
                   for frame in range(10001) for ch in range(channels)]
        source.write_bytes(struct.pack('<' + 'f' * len(samples), *samples))
        raw = ['-f', 'f32le', '-ar', '48000', '-ac', str(channels), '-channel_layout', layout, '-i', source]
        target = root / name
        encoded = Path(directory) / 'input.m4a'
        ff(*raw, '-c:a', 'aac', '-b:a', '384k', encoded)
        if name == 'wide-aac.mka':
            container = Path(directory) / 'wide.mka'
            ff('-i', encoded, '-c:a', 'copy', container)
            # The encoder writes a PCE for this standard layout. Its front
            # SCE/CPE/CPE, rear CPE and LFE match indexed configuration 7.
            # Replace initialization only; retain every original access unit.
            changed = [0]
            def rewrite(data):
                result = b''
                for kind, payload in elements(data):
                    if kind in [0x114d9b74, 0x1c53bb6b, 0xbf]:
                        continue
                    if kind in [0x18538067, 0x1654ae6b, 0xae, 0x1f43b675, 0xa0]:
                        payload = rewrite(payload)
                    elif kind == 0x63a2:
                        payload = bytes([0x11, 0xb8])
                        changed[0] += 1
                    result += element(kind, payload)
                return result
            target.write_bytes(rewrite(container.read_bytes()))
            assert changed[0] == 1
        else:
            target.write_bytes(encoded.read_bytes())
        # The strict decoder honors configuration 7's normative front-wide pair.
        ff('-strict', 'strict', '-i', target, '-f', 'f32le', str(target) + '.f32')

for codec, name in [('pcm_f32le', 'stereo-float32.mka'), ('pcm_f64le', 'stereo-float64.mka')]:
    target = root / name
    ff('-i', root / 'stereo-flac.mka', '-c:a', codec, target)
    ff('-i', target, '-f', 'f32le', str(target) + '.f32')
