# Convolution filter fixtures

Original signed PCM16 signals at 48 kHz, encoded with the system reference `flac` encoder using `--no-padding --no-seektable`. Tests decode checked-in bytes without an external executable. Mono coefficients are 0, 0.5, -0.25, 0.125; stereo frames are (0, 0), (0.5, -0.25), (0, 0.125). The over-budget fixture contains 65,537 zero mono frames. No third-party recording is included.
