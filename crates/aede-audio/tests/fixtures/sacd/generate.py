#!/usr/bin/env python3
"""Original SACD container writer; references are owned synthetic DSD signals."""
from pathlib import Path
import hashlib
import json
import struct
import subprocess
import sys
import tempfile
ROOT = Path(__file__).resolve().parent
DST = ROOT.parent / 'dst'
SECTOR = 2048

def p16(data, at, n): data[at:at+2] = struct.pack('>H', n)
def p32(data, at, n): data[at:at+4] = struct.pack('>I', n)
def tc(n): return bytes([n // 4500, n // 75 % 60, n % 75])

def frames(name, compressed):
    if not compressed:
        raw = (DST / (name + '.dsd')).read_bytes()
        size = len(raw) // 3
        return [raw[i:i+size] for i in range(0, len(raw), size)] * 2
    data = (DST / (name + '.dff')).read_bytes()
    outer = data.index(b'FRTE') - 12
    size = int.from_bytes(data[outer+4:outer+12], 'big')
    at, end = outer + 12, outer + 12 + size
    result = []
    while at < end:
        n = int.from_bytes(data[at+4:at+12], 'big')
        if data[at:at+4] == b'DSTF': result.append(data[at+12:at+12+n])
        at += 12 + n + n % 2
    assert len(result) == 3
    return result * 2

def packetize(audio, compressed, channels, lsn, packing=14):
    sectors, first, last = [], {}, {}
    frame_index, cursor = 0, 0
    while frame_index < len(audio):
        packets, starts = [], []
        payload = 0
        while len(packets) < 7 and frame_index < len(audio):
            starting = cursor == 0
            header = 1 + (len(packets) + 1) * 2 + (len(starts) + int(starting)) * (4 if compressed else 3)
            available = SECTOR - header - payload
            if available <= 0: break
            n = min(available, len(audio[frame_index]) - cursor)
            if starting:
                first[frame_index] = lsn + len(sectors)
                # DST sector-count bits are assigned after all packets exist.
                starts.append((frame_index, len(packets)))
            last[frame_index] = lsn + len(sectors)
            packets.append((starting, audio[frame_index][cursor:cursor+n], frame_index))
            payload += n; cursor += n
            if cursor == len(audio[frame_index]): frame_index += 1; cursor = 0
        sectors.append((packets, starts))
        if not compressed and frame_index and frame_index % 3 == 0 and cursor == 0:
            while len(sectors) % packing: sectors.append(([], []))
    packet_counts = {i: sum(1 for packets, _ in sectors for _, _, f in packets if f == i) for i in range(len(audio))}
    result = []
    for packets, starts in sectors:
        d = bytearray([len(packets) << 5 | len(starts) << 2 | int(compressed)])
        for start, payload, _ in packets:
            d += struct.pack('>H', int(start) << 15 | 2 << 11 | len(payload))
        for f, _ in starts:
            d += tc(150 + f)
            if compressed:
                assert packet_counts[f] < 32
                d += bytes([packet_counts[f] << 2 | (2 if channels == 6 else 1 if channels == 5 else 0)])
        d += b''.join(payload for _, payload, _ in packets)
        assert len(d) <= SECTOR
        result.append(d + bytes(SECTOR - len(d)))
    return result, first, last

def make(areas):
    image = {}
    master = bytearray(SECTOR); master[:8] = b'SACDMTOC'; master[8:10] = bytes([1,20])
    p16(master, 16, 1); p16(master, 18, 1); master[128] = 1; master[136:140] = b'en\x01\x00'
    album = bytearray(SECTOR); album[:8] = b'SACDText'
    p16(album, 16, 48); p16(album, 18, 80)
    title=b'Generated SACD fixture\x00'; artist=b'Generated artist\x00'
    album[48:48+len(title)] = title; album[80:80+len(artist)] = artist
    for index, (name, compressed, channels, packing) in enumerate(areas):
        toc = 550 + index * 50
        audio_lsn = 700 + index * 150
        audio = frames(name, compressed)
        sectors, starts, ends = packetize(audio, compressed, channels, audio_lsn, packing)
        for i, data in enumerate(sectors): image[audio_lsn+i] = data
        p32(master, 64+index*8, toc); p32(master, 68+index*8, toc+10); p16(master,84+index*2,6)
        head = bytearray(SECTOR); head[:8] = b'TWOCHTOC' if channels == 2 else b'MULCHTOC'
        head[8:10] = bytes([1,20]); p16(head,10,6); p32(head,16,1_500_000)
        head[20] = 4; head[21] = 0 if compressed else 2 if packing == 14 else 3
        head[32] = channels; head[33] = (0 if channels == 2 else 3 if channels == 5 else 4)
        head[34] = channels; head[64:67] = tc(6); head[68] = 1; head[69] = 2
        p32(head,72,audio_lsn); p32(head,76,audio_lsn+len(sectors)-1)
        head[80] = 1; head[88:92] = b'en\x01\x00'; p16(head,128,1); p16(head,130,2)
        text = bytearray(SECTOR); text[:8] = b'SACDTTxt'
        for t in range(2):
            pos=32+t*64; p16(text,8+t*2,pos)
            value=bytes([1,0,0,0,1,0])+f'Generated track {t+1}'.encode()+b'\x00'
            text[pos:pos+len(value)] = value
        offsets=bytearray(SECTOR);offsets[:8]=b'SACDTRL1'
        times=bytearray(SECTOR);times[:8]=b'SACDTRL2'
        for t, (a,b) in enumerate([(0,2),(2,6)]):
            p32(offsets,8+t*4,starts[a]);p32(offsets,1028+t*4,ends[b-1]-starts[a]+1)
            times[8+t*4:12+t*4]=tc(150+a)+b'\x00';times[1028+t*4:1032+t*4]=tc(b-a)+b'\x00'
        isrc = bytearray(SECTOR); isrc[:8] = b'SACD_IGL'
        for base in [toc,toc+10]:
            for i,data in enumerate([head,text,offsets,times,isrc,bytes(SECTOR)]):image[base+i]=data
    for lsn in [510,520,530]:
        image[lsn]=master; image[lsn+1]=album
        for i in range(2,9):
            text=bytearray(SECTOR);text[:8]=b'SACDText';image[lsn+i]=text
        man=bytearray(SECTOR);man[:8]=b'SACD_Man';image[lsn+9]=man
    result=bytearray((max(image)+1)*SECTOR)
    for lsn,data in image.items():
        assert len(data)==SECTOR, (lsn,len(data))
        result[lsn*SECTOR:(lsn+1)*SECTOR]=data
    return result

for name, areas in [
    ('raw-stereo', [('stereo64',False,2,14)]),
    ('raw-stereo-16', [('stereo64',False,2,16)]),
    ('dst-stereo', [('stereo64',True,2,14)]),
    ('dual-area', [('stereo64',False,2,14),('surround6-64',True,6,14)]),
]:
    (ROOT / (name+'.iso')).write_bytes(make(areas))
(ROOT/'sha256.json').write_text(json.dumps({p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(ROOT.glob('*.iso'))},indent=2)+'\n')

if len(sys.argv) > 1:
    validator = sys.argv[1]
    with tempfile.TemporaryDirectory(prefix='aede-sacd-reference-') as temp:
        for image_name in ['raw-stereo', 'raw-stereo-16', 'dst-stereo', 'dual-area']:
            for area in ([0,1] if image_name == 'dual-area' else [0]):
                out = Path(temp) / (image_name + str(area)); out.mkdir()
                subprocess.run([validator, '-s', '-c', '-m' if area else '-2', '-i', str(ROOT / (image_name + '.iso')), '-o', str(out), '-y', str(out)], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                paths = sorted(out.rglob('*.dsf'))
                assert len(paths) == 2, (image_name,area,paths)
                channels = 6 if area else 2
                original = (DST / ('surround6-64.dsd' if area else 'stereo64.dsd')).read_bytes() * 2
                for track, (start, end) in enumerate([(0,2),(2,6)]):
                    d = paths[track].read_bytes()
                    count = int.from_bytes(d[64:72], 'little') // 8
                    assert int.from_bytes(d[52:56], 'little') == channels
                    actual = bytes(d[92 + (i // 4096) * 4096 * channels + c * 4096 + i % 4096] for i in range(count) for c in range(channels))
                    expected = bytes(int(f'{b:08b}'[::-1],2) for b in original[start * 4704 * channels:end * 4704 * channels])
                    assert actual == expected, (image_name, area, track)
    print('All native ISO reference tracks match the independent SACD extractor bit for bit.')
