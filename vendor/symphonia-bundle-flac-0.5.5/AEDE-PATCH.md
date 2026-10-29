# Native FLAC frame admission and complete CRC framing

Source: symphonia-bundle-flac 0.5.5 from crates.io (MPL-2.0).
`UPSTREAM-SHA256.json` records the unmodified files before the local patch.

The frame reader recognizes sample-size code 7 as 32 bits, as specified by
RFC 9639, section 9.1.4. The old reserved-value rejection lost valid frames
before a codec could inspect them. Encoded sample-size code 3 remains refused.
The shared codec factory uses the separately approved BSD libFLAC reference
for actual decoding, including correlated 32-bit channels. This header patch
does not qualify the old Symphonia integer decoder for 33-bit side samples.

The original generated `format-parity/stereo32.flac` fixture and independent
original PCM reproduce the reader failure and verify exact samples plus MD5.
The dependency remains at 0.5.5; there is no broad Symphonia API migration.

The native frame parser now returns a decoding error when a final CRC fragment
is incomplete or cannot be validated. It also refuses recovery that discards
corrupt preceding fragments or exceeds the fragment budget. Read failures
other than EOF propagate. Ordinary clean EOF and merging fragments from valid
encoded frames are preserved; explicit seek resynchronization is unchanged.
Owned real-file regressions remove STREAMINFO's optional sample count and MD5
before checking truncation and a bad first-frame CRC followed by valid frames.
Neither failure may become a successful shortened track merely because no
stream-wide count or digest is available.
