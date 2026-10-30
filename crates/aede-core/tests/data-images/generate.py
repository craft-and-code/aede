"""Generate owned optical fixtures with the independent macOS hdiutil writer."""
from pathlib import Path
import hashlib
import json
import shutil
import subprocess
import tempfile
import wave

OUTPUT = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory(prefix='aede-image-fixtures-') as folder:
    source = Path(folder) / 'source'
    album = source / 'Album'
    album.mkdir(parents=True)
    shutil.copyfile(OUTPUT.parent / 'fixtures' / 'track.flac', album / '01 First.flac')
    with wave.open(str(album / '02 Été.wav'), 'wb') as writer:
        writer.setnchannels(2)
        writer.setsampwidth(2)
        writer.setframerate(44100)
        writer.writeframes(b'\0\0\x01\0' * 441)
    (source / 'Readme.txt').write_text('Owned audio fixtures for read-only image tests.\n')
    formats = {
        'iso9660.iso': ['-iso'],
        'joliet.iso': ['-iso', '-joliet'],
        'udf102.iso': ['-udf', '-udf-version', '1.02'],
        'bridge.iso': ['-iso', '-joliet', '-udf', '-udf-version', '1.02'],
        'udf150.iso': ['-udf', '-udf-version', '1.50'],
    }
    for name, options in formats.items():
        subprocess.run(['hdiutil', 'makehybrid', '-quiet', '-ov', '-default-volume-name',
                        'AEDE_TEST', '-o', str(OUTPUT / name), str(source), *options], check=True)
    # Retain hdiutil's source payloads while exercising independent namespace
    # and extent layouts. ISO directory records have no block checksum.
    image = bytearray((OUTPUT / 'iso9660.iso').read_bytes())
    def records(block):
        raw = image[block*2048:(block+1)*2048]
        out, offset = [], 0
        while raw[offset]:
            length = raw[offset]
            out.append(bytearray(raw[offset:offset+length]))
            offset += length
        return out
    def name(record):
        return bytes(record[33:33+record[32]]).split(b';')[0]
    def nm(record, value):
        at = 33 + record[32] + (record[32] % 2 == 0)
        value = value.encode('utf8')
        field = b'NM' + bytes([5+len(value), 1, 0]) + value
        updated = record[:at] + field + record[at:]
        if len(updated) % 2:
            updated += b"\0"
        assert len(updated) <= 255
        updated[0] = len(updated)
        return updated
    def save_records(block, entries):
        payload = b''.join(entries)
        assert len(payload) < 2048
        image[block*2048:(block+1)*2048] = payload.ljust(2048, b'\0')
    root = int.from_bytes(image[16*2048+158:16*2048+162], 'little')
    root_records = records(root)
    directory = next(r for r in root_records if name(r) == b'ALBUM')
    album_block = int.from_bytes(directory[2:6], 'little')
    save_records(root, [nm(r, 'Album') if name(r) == b'ALBUM' else r for r in root_records])
    entries = records(album_block)
    enriched = [nm(r, '01 First.flac') if name(r).endswith(b'.FLAC') else
                nm(r, '02 Été.wav') if name(r).endswith(b'.WAV') else r for r in entries]
    save_records(album_block, enriched)
    (OUTPUT / 'rock-ridge.iso').write_bytes(image)
    # Split the retained FLAC on a logical-block boundary into two extents.
    chained = []
    for r in enriched:
        if not name(r).endswith(b'.FLAC'):
            chained.append(r)
            continue
        size = int.from_bytes(r[10:14], 'little')
        assert size > 2048
        first, last = bytearray(r), bytearray(r)
        first[25] |= 0x80
        first[10:18] = (2048).to_bytes(4, 'little') + (2048).to_bytes(4, 'big')
        sector = int.from_bytes(r[2:6], 'little') + 1
        last[2:10] = sector.to_bytes(4, 'little') + sector.to_bytes(4, 'big')
        last[10:18] = (size-2048).to_bytes(4, 'little') + (size-2048).to_bytes(4, 'big')
        chained.extend([first, last])
    save_records(album_block, chained)
    (OUTPUT / 'multi-extent.iso').write_bytes(image)
    manifest = {p.name: {'bytes': p.stat().st_size, 'sha256': hashlib.sha256(p.read_bytes()).hexdigest()}
                for p in sorted(OUTPUT.glob('*.iso'))}
    (OUTPUT / 'sha256.json').write_text(json.dumps(manifest, indent=2) + '\n')
