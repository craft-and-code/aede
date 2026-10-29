#!/usr/bin/env python3
"""Regenerate owned codec references; executables are test-only dependencies."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import struct
import subprocess
import tempfile

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--ape-sdk', required=True, help='Monkey Audio 13.43 mac console executable')
parser.add_argument('--vorbis-encoder', required=True, help='compiled repository vorbis_encode.c')
parser.add_argument('--mppenc', required=True, help='Musepack SV7 mppenc 1.16 executable')
args = parser.parse_args()
out = Path(__file__).resolve().parent

def run(*args):
    subprocess.run(list(map(str, args)), check=True)

def ff(*args):
    run('ffmpeg', '-v', 'error', '-nostdin', '-y', *args)

def reference(name):
    ff('-i', out/name, '-f', 'f32le', out/(name+'.f32'))

def alac_layout(encoded):
    # The owned six-channel input uses Apple's MPEG_5_1_D roles. FFmpeg omits
    # chan; declare those source-established roles rather than guess at decode.
    data = bytearray(encoded)
    entry = data.index(b'alac', data.index(b'stsd') + 8) - 4
    config = data.index(b'alac', entry + 8) - 4
    assert int.from_bytes(data[config:config+4], 'big') == 36
    insert = config + 36
    def visit(start, end):
        at = start
        while at < end:
            size = int.from_bytes(data[at:at+4], 'big')
            kind = bytes(data[at+4:at+8])
            assert size >= 8 and at + size <= end
            if at < insert <= at + size:
                data[at:at+4] = (size + 24).to_bytes(4, 'big')
                if kind == b'stsd':
                    for position in [entry, config]:
                        old = int.from_bytes(data[position:position+4], 'big')
                        data[position:position+4] = (old+24).to_bytes(4, 'big')
            if kind in [b'moov', b'trak', b'mdia', b'minf', b'stbl']:
                visit(at+8, at+size)
            elif kind == b'stco':
                count = int.from_bytes(data[at+12:at+16], 'big')
                for position in range(at+16, at+16+4*count, 4):
                    old = int.from_bytes(data[position:position+4], 'big')
                    if old >= insert:
                        data[position:position+4] = (old+24).to_bytes(4, 'big')
            at += size
    visit(0, len(data))
    data[insert:insert] = struct.pack('>I4sIIII',24,b'chan',0,(124<<16)|6,0,0)
    return data

with tempfile.TemporaryDirectory(prefix='aede-format-references-') as directory:
    temp = Path(directory)
    inputs = {}
    for channels in [2, 6]:
        source = temp/f'input-{channels}.s32le'
        source.write_bytes(b''.join(struct.pack('<i', int(0.25*2147483647*math.sin(math.tau*(997+431*c)*i/48000)))
                                    for i in range(10001) for c in range(channels)))
        inputs[channels] = source
    def raw(channels):
        return ['-f', 's32le', '-ar', '48000', '-ac', str(channels), '-i', inputs[channels]]
    for container, codecs in [('wav', ['pcm_s16le', 'pcm_s24le', 'pcm_s32le', 'pcm_f32le', 'pcm_f64le']),
                               ('aiff', ['pcm_s16be', 'pcm_s24be', 'pcm_s32be']),
                               ('aifc', ['pcm_s16le', 'pcm_f32be', 'pcm_f64be'])]:
        for codec in codecs:
            bits = codec[5:7]
            name = ('float'+bits if '_f' in codec else 'little16' if container=='aifc' else 'pcm'+bits)+'.'+container
            ff(*raw(6), '-c:a', codec, '-f', 'aiff' if container=='aifc' else container, out/name)
            reference(name)
    for name, codec, extra, channels in [
        ('surround24.m4a','alac',[],6), ('surround-aac.m4a','aac',['-b:a','256k'],6),
        ('stereo-he-aac.m4a','aac_at',['-profile:a','4','-b:a','64000'],2),
        ('stereo-he-v2.m4a','aac_at',['-profile:a','28','-b:a','32000'],2)]:
        ff(*raw(channels), '-c:a', codec, *extra, out/name)
        if codec == 'alac':
            (out/name).write_bytes(alac_layout((out/name).read_bytes()))
        reference(name)
    for name, extra in [('surround24.wv',[]), ('corrected.wv',['-b4','-c'])]:
        run('wavpack','-q','-y',*extra,out/'pcm24.wav','-o',out/name)
        # Independent original PCM; verify the correction with the production test.
        (out/(name+'.f32')).write_bytes((out/'pcm24.wav.f32').read_bytes())
    ff('-f','s32le','-ar','384000','-ac','6','-i',inputs[6],'-c:a','pcm_s24le',temp/'high.wav')
    run('wavpack','-q','-y','-b4','-c',temp/'high.wav','-o',out/'corrected384.wv')
    (out/'corrected384.wv.f32').write_bytes((out/'pcm24.wav.f32').read_bytes())
    for name, source in [('surround24.ape','pcm24.wav'), ('surround32.ape','pcm32.wav'), ('surround-float.ape','float32.wav')]:
        run(args.ape_sdk,out/source,out/name,'-c2000')
        (out/(name+'.f32')).write_bytes((out/(source+'.f32')).read_bytes())
    ff(*raw(2),'-c:a','pcm_s16be',temp/'stereo.aiff')
    run(args.ape_sdk,temp/'stereo.aiff',out/'stereo-big-endian.ape','-c2000')
    reference('stereo-big-endian.ape')
    for name, codec, source, channels in [('stereo-flac.mka','flac',None,2), ('stereo-opus.webm','libopus',None,2),
        ('surround-alac.mka','copy','surround24.m4a',6), ('surround-aac.mka','copy','surround-aac.m4a',6),
        ('surround-pcm.mka','pcm_s16le','pcm16.wav',6)]:
        ff(*(['-i',out/source] if source else raw(channels)), '-c:a',codec,
           '-metadata','title=Format reference','-metadata','artist=Aede fixture',out/name)
        reference(name)
    # Reuse the repository's owned public-libvorbis encoder input, without re-encoding.
    vorbis = out.parents[3]/'aede-core/tests/playback_fixtures/vorbis-stereo-10001.ogg'
    ff('-i',vorbis,'-c:a','copy',out/'stereo-vorbis.mka')
    reference('stereo-vorbis.mka')
    ff(*raw(2),'-af','atrim=end_sample=9601','-c:a','pcm_s16le',temp/'sv7.wav')
    run(args.mppenc,'--silent','--overwrite',temp/'sv7.wav',out/'stereo-sv7.mpc')
    ff('-i',out/'stereo-sv7.mpc','-af','atrim=start_sample=481:end_sample=10082','-f','f32le',out/'stereo-sv7.mpc.f32')
    integers = []
    for i in range(1031):
        left = ((i*104729*251) % 2**32)-2**31
        integers.extend([left,-left-1])
    (out/'stereo32.s32le').write_bytes(struct.pack('<'+'i'*len(integers),*integers))
    run('flac','--silent','--force','--force-raw-format','--endian=little','--sign=signed',
        '--channels=2','--bps=32','--sample-rate=96000','--mid-side',out/'stereo32.s32le','-o',out/'stereo32.flac')
    ff('-i',out/'stereo32.flac','-f','s32le',temp/'flac32-reference.s32le')
    assert (temp/'flac32-reference.s32le').read_bytes()==(out/'stereo32.s32le').read_bytes()
run('python3', out/'generate_matroska.py', '--vorbis-encoder', args.vorbis_encoder)
run('python3', out/'generate_adts.py')
run('python3', out/'generate_channel_edges.py')
manifest = {p.name:hashlib.sha256(p.read_bytes()).hexdigest() for p in sorted(out.iterdir())
            if p.suffix not in ['.py','.md','.json'] and p.is_file()}
(out/'sha256.json').write_text(json.dumps(manifest,indent=2,sort_keys=True)+'\n')
