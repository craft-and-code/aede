"""Regenerate owned Musepack SV8 and original independent PCM references."""
from pathlib import Path
import math, struct, subprocess, tempfile, wave, sys
out=Path(__file__).parent
if len(sys.argv)!=2:raise SystemExit('Usage: generate.py <reference mpcenc>')
with tempfile.TemporaryDirectory() as d:
    temp=Path(d)
    source=temp/'tone.wav'
    with wave.open(str(source),'wb') as wav:
        wav.setparams((2,2,44100,0,'NONE','not compressed'))
        wav.writeframes(b''.join(int(10000*math.sin(math.tau*(997 if c==0 else 2711)*i/44100)).to_bytes(2,'little',signed=True) for i in range(44113) for c in range(2)))
    target=out/'tone-sv8.mpc'
    subprocess.run([sys.argv[1],'--silent','--overwrite',str(source),str(target)],check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    # FFmpeg's Musepack reader retains the public 481-frame synthesis pre-roll.
    subprocess.run(['ffmpeg','-v','error','-nostdin','-y','-i',str(target),'-af','atrim=start_sample=481:end_sample=44594','-f','f32le',str(out/'tone-sv8.f32')],check=True)
    for name in ['track.wv','float32.wv','hybrid-lossy.wv','ramp.ape']:
        subprocess.run(['ffmpeg','-v','error','-nostdin','-y','-i',str(out/name),'-f','f32le',str(out/(name+'.f32'))],check=True)
