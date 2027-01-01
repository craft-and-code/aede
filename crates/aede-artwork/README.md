# aede-artwork

Aède and Zénodote share image validation, thumbnail rendering and naming. The crate works in memory and has no knowledge of tags, ZIP archives, PDF objects, databases, network clients or filesystem publication.

- `image_kind` recognizes signatures. `validated_format` checks the entire container and decodes the pixels. `validate` accepts an expected extension and `inspect` returns the validated extension, width and height in encoded order.
- JPEG and static PNG inputs are limited to 32 MiB, 8,192 pixels per axis and 16 million pixels. There are additional limits on decoded buffers, scans and chunks. The five-second deadline is cooperative. A codec call cannot be preempted in the middle. JPEG validation cannot detect every decodable alteration.
- `render` preserves an original that fits or returns a proportional PNG thumbnail in memory. `dimensions` checks a proposed raster size before allocation. `encode_png` encodes packed 8-bit grayscale or RGB samples. The caller must bound source reads and decompression.
- `positions` and `image_name` keep numbering stable across retries. Pass a trusted stem and validated extension. `extras_in` selects the `artwork` subdirectory.

Aède chooses an album cover and classifies audio pictures. Zénodote selects publication resources and gives each book its own namespace. Both hosts check destinations and publish new files without replacing existing artwork.

Run `cargo test --locked --offline -p aede-artwork` from the workspace. The [synthetic fixtures](tests/fixtures/images/README.md) travel with the crate.
