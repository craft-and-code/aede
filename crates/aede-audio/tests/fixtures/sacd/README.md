# Owned SACD logical-sector images

`generate.py` is an independent container writer over the original DST-corpus signals. It creates 2,048-byte-sector images with master/area TOC copies, English album/track text, timed and sector track lists and real audio packets. Two tracks meet inside an audio sector. The raw images declare the 3-in-14 and 3-in-16 packet formats; the DST image carries the independently encoded compressed frames. The dual-area image combines raw stereo and DST six-channel programmes.

Every selected reference track was also extracted with **sacd-ripper/sacd_extract a3d981c935c3224217e2842cd492f9351106c81e**, built only in a temporary development directory. All extracted original DSD bits, counted lengths and channels match the owned inputs exactly. This independent tool is not a runtime dependency and its source is not copied into the product. Regenerate and recheck with `python3 generate.py /path/to/sacd_extract`.

Native tests cover whole-programme and explicit-track PCM/bit access, both areas, exact duration, seeks on either side of frame boundaries, metadata, cancellation and source truncation. `sha256.json` records retained image bytes. The routine test suite uses no external program and performs no extraction. These are software conformance references, not real-disc/device/platform acceptance or full Scarlet Book certification.
