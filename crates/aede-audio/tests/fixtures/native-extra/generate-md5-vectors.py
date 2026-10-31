from pathlib import Path
import struct,hashlib,subprocess,tempfile,json
out=Path(__file__).resolve().parent
records=[]
with tempfile.TemporaryDirectory() as folder:
 for bits in [16,24,32]:
  maximum=(1<<(bits-1))-1
  values=[0,maximum,-maximum-1,1,-1,maximum-2,33,-101]*16
  width=bits//8;pcm=b''.join((v&((1<<bits)-1)).to_bytes(width,'little') for v in values)
  fmt=struct.pack('<HHIIHH',1,2,48000,48000*2*width,2*width,bits)
  wave=b'RIFF'+struct.pack('<I',36+len(pcm))+b'WAVEfmt '+struct.pack('<I',16)+fmt+b'data'+struct.pack('<I',len(pcm))+pcm
  source=Path(folder)/f'original-{bits}.wav';source.write_bytes(wave)
  target=out/f'md5-pcm{bits}.wv'
  subprocess.run(['wavpack','-q','-m','-y',str(source),'-o',str(target)],check=True)
  records.append({'file':target.name,'bits':bits,'channels':2,'frames':len(values)//2,'pcm_md5':hashlib.md5(pcm).hexdigest(),'file_sha256':hashlib.sha256(target.read_bytes()).hexdigest()})
(out/'md5-vectors.json').write_text(json.dumps({'generator':'generate-md5-vectors.py','reference':'WavPack 5.9.0 -m','vectors':records},indent=2)+'\n')
