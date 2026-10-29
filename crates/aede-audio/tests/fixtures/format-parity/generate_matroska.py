#!/usr/bin/env python3
"""Regenerate owned Matroska timing/channel regressions; test-only tools."""
import argparse
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parent

def run(*args):
    subprocess.run(list(map(str,args)), check=True)

def element(kind, payload):
    width = max(1, (len(payload).bit_length()+7)//7)
    return kind.to_bytes((kind.bit_length()+7)//8,'big') + ((1<<(7*width))|len(payload)).to_bytes(width,'big') + payload

def elements(data):
    at = 0
    def vint(at, identifier=False):
        width = 9-data[at].bit_length()
        raw = int.from_bytes(data[at:at+width],'big')
        return raw if identifier else raw & ((1<<(7*width))-1), width
    while at < len(data):
        kind, w = vint(at, True)
        length, v = vint(at+w)
        body = at+w+v
        assert body+length <= len(data)
        yield kind, data[body:body+length]
        at = body+length

def beginning_crop(data):
    changed = False
    def rewrite(data):
        nonlocal changed
        result = b''
        for kind, payload in elements(data):
            if kind in [0x114d9b74,0x1c53bb6b,0xbf]:
                continue # Rewritten extents invalidate old seek positions/CRC.
            if kind in [0x18538067,0x1f43b675]:
                payload = rewrite(payload)
            elif kind == 0xa3 and not changed:
                # Valid original Opus packet, with two ms of additional leading padding.
                payload = element(0xa1,payload) + element(0x75a2,(-2000000).to_bytes(8,'big',signed=True))
                kind,changed = 0xa0,True
            result += element(kind,payload)
        return result
    result = rewrite(data)
    assert changed
    return result

def whole_final_packet_crop(data):
    changed = 0
    def rewrite(data):
        nonlocal changed
        result = b''
        for kind, payload in elements(data):
            if kind in [0x114d9b74,0x1c53bb6b,0xbf]:
                continue
            if kind in [0x18538067,0x1f43b675,0xa0]:
                payload = rewrite(payload)
            elif kind == 0x75a2:
                # The owned encoder uses 20-ms Opus packets. A complete final
                # access unit may be padding; the codec must still consume it.
                payload = (20000000).to_bytes(8,'big',signed=True)
                changed += 1
            result += element(kind,payload)
        return result
    result = rewrite(data)
    assert changed == 1
    return result

def untrimmed_mpeg(data):
    # Keep this reference within the existing untrimmed MPEG/MKA profile.
    # Its oracle includes coded synthesis delay; it is not original-length PCM.
    def rewrite(data):
        result = b''
        for kind,payload in elements(data):
            if kind in [0x114d9b74,0x1c53bb6b,0xbf,0x56aa]:
                continue
            if kind in [0x18538067,0x1654ae6b,0xae]:
                payload = rewrite(payload)
            result += element(kind,payload)
        return result
    return rewrite(data)

if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--vorbis-encoder', required=True, help='compiled repository vorbis_encode.c')
    args = parser.parse_args()
    for channels in [3,4,8]:
        ogg = ROOT/f'vorbis-{channels}.temporary.ogg'
        run(args.vorbis_encoder,ogg,channels,10001,0,1234)
        target = ROOT/f'vorbis-{channels}.mka'
        run('ffmpeg','-v','error','-nostdin','-y','-i',ogg,'-c:a','copy',target)
        run('ffmpeg','-v','error','-nostdin','-y','-i',target,'-f','f32le',str(target)+'.f32')
        ogg.unlink()
    target = ROOT/'stereo-opus-start-crop.webm'
    target.write_bytes(beginning_crop((ROOT/'stereo-opus.webm').read_bytes()))
    # Independent FFmpeg PCM, cropped after its codec pre-skip; the signed block
    # padding is additional to CodecDelay/OpusHead, per RFC 9559.
    (ROOT/(target.name+'.f32')).write_bytes((ROOT/'stereo-opus.webm.f32').read_bytes()[96*2*4:])

    target = ROOT/'stereo-opus-full-tail.webm'
    target.write_bytes(whole_final_packet_crop((ROOT/'stereo-opus.webm').read_bytes()))
    run('ffmpeg','-v','error','-nostdin','-y','-i',target,'-f','f32le',str(target)+'.f32')
    for codec, name in [('mp2','stereo-mp2.mka'),('pcm_u8','stereo-pcm8.mka')]:
        target = ROOT/name
        run('ffmpeg','-v','error','-nostdin','-y','-i',ROOT/'stereo-flac.mka',
            '-c:a',codec,*(['-b:a','192k'] if codec=='mp2' else []),
            '-metadata','title=Format reference','-metadata','artist=Aede fixture',target)
        if codec == 'mp2':
            target.write_bytes(untrimmed_mpeg(target.read_bytes()))
        run('ffmpeg','-v','error','-nostdin','-y',*(['-c:a','mp2float'] if codec=='mp2' else []),
            '-i',target,'-f','f32le',str(target)+'.f32')

    # Endianness has no effect on the explicitly unsigned eight-bit mapping.
    target = ROOT/'stereo-pcm8-be.mka'
    target.write_bytes(untrimmed_mpeg((ROOT/'stereo-pcm8.mka').read_bytes()).replace(b'A_PCM/INT/LIT',b'A_PCM/INT/BIG'))
    (ROOT/(target.name+'.f32')).write_bytes((ROOT/'stereo-pcm8.mka.f32').read_bytes())
