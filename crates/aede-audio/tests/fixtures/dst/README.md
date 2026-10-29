# Owned DST conformance references

`generate.py` creates three complete 1/75-second frames of first-order sigma-delta tones at distinct frequencies in each channel. These are original synthetic signals. It compresses them with **cladst 0.1.0**, a development-only GPL-3.0 encoder; neither its source nor executable is linked or distributed as part of Aède. Every retained elementary frame uses genuine DST compression, not just the uncompressed escape syntax.

The generator corrects cladst's five-channel container declaration to retain the source's actual five-channel roles; the compressed elementary stream is unchanged. FFmpeg 9.0 independently decodes each resulting DST DFF and its original raw DFF to byte-identical PCM using FFmpeg's same DSD FIR. Native tests compare **every decompressed original DSD bit** against the owned `.dsd` bytes, then check both shared PCM profiles and independently decoded mono channels.

| Prefix | Channels | DSD clock | Original frames/channel |
| --- | --- | --- | --- |
| stereo64 | 2 | 2,822,400 Hz | 112,896 bits |
| stereo128 | 2 | 5,644,800 Hz | 225,792 bits |
| stereo256 | 2 | 11,289,600 Hz | 451,584 bits |
| surround5-64 | 5 | 2,822,400 Hz | 112,896 bits |
| surround6-64 | 6 | 2,822,400 Hz | 112,896 bits |

`.dsd` contains MSB-first channel-interleaved source bytes. DFF CRCs use the DSDIFF polynomial, not ordinary CRC-32. `sha256.json` protects retained encoded/reference bytes. Tests need no external program. Regenerate with `python3 generate.py /path/to/cladst`; the existing audio library is never modified.
