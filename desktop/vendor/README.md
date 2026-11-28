# Reviewed GTK3 GLib source

GTK3 requires the GLib 0.18 API. The local `glib 0.18.5` source backports the two-line upstream [VariantStrIter correction](https://github.com/gtk-rs/gtk-rs-core/commit/05dff0ee696f9bcd8617cd48c4b812d046d440cb) for [RUSTSEC-2024-0429](https://rustsec.org/advisories/RUSTSEC-2024-0429.html). Its version and license are unchanged. The patch changes the C out-argument to a mutable pointer; it does not introduce a new iterator implementation or replace the GTK stack.

`manifest.json` retains the actual upstream archive checksum, original and reviewed file hashes, patch hash and upstream commit. `npm run check:vendor` verifies exact bytes and locked Cargo resolution offline. `npm run audit:dependencies` also checks a separately labeled registry inventory of the real upstream identity against the same fresh RustSec database, keeping the advisory and local disposition visible. There is no ignored advisory or fake patched version.

The standalone `glib-regression` package reproduces the original optimized crash and exercises empty, forward, reverse and mixed iteration, borrowed Unicode, nth/nth_back/last, oversized skips and wrong input types. Linux runs it by default; a host with GLib headers can opt in with `--features host-glib`. Full Linux console acceptance remains distinct from this iterator regression.
