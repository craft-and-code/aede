"""Independent source vectors and reference libFLAC 1.5 encoder/decoder checks."""
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import tempfile
import wave

folder = Path(__file__).resolve().parent
manifest = {}
for channels in (1, 2):
    pattern = [-(1 << 31), (1 << 31)-1, 16777217, -16777217, 1, -1, 0, 16777215]
    samples = [pattern[(frame + channel * 3) % len(pattern)] for frame in range(4233) for channel in range(channels)]
    raw = b''.join(struct.pack('<i', sample) for sample in samples)
    stem = f'pcm32-{channels}ch'
    path = folder / f'{stem}.wav'
    with wave.open(str(path), 'wb') as output:
        output.setnchannels(channels)
        output.setsampwidth(4)
        output.setframerate(96000)
        output.writeframes(raw)
    encoded = folder / f'{stem}.flac'
    subprocess.run(['flac', '--silent', '--force', '--no-padding', '--no-seektable', '-o', str(encoded), str(path)], check=True)
    with tempfile.TemporaryDirectory() as temporary:
        decoded = Path(temporary) / 'decoded.raw'
        subprocess.run(['flac','--silent','--decode','--force-raw-format','--endian=little','--sign=signed','-o',str(decoded),str(encoded)],check=True)
        assert decoded.read_bytes() == raw
    manifest[stem] = {'frames':4233,'rate':96000,'channels':channels,'valid_bits':32,'pcm_md5':hashlib.md5(raw).hexdigest(),'pcm_sha256':hashlib.sha256(raw).hexdigest()}
(folder/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
