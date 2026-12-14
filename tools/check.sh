#!/usr/bin/env bash
# Everything that must pass before a commit.
#
#     tools/check.sh
#
# `--offline`: the dependencies are fetched once, then nothing here needs the
# network. A failure on that flag means a dependency was added without being
# discussed.

set -euo pipefail
cd "$(dirname "$0")/.."
if [[ $# -eq 1 && "$1" == "--sources-only" ]]; then
    exec bash tools/check-sources.sh
fi
if [[ $# -ne 0 ]]; then
    echo "Usage: tools/check.sh [--sources-only]" >&2
    exit 2
fi

echo "-> Build helper tests (offline)"
python3 tools/check_sources_tests.py
python3 tools/update_flaccompagnon_tests.py
python3 tools/project_stats_tests.py
python3 tools/gapless_tests.py
python3 tools/bit_perfect_tests.py
python3 tools/check_realtime_tests.py
python3 tools/qualify_audio_tests.py
python3 tools/check-realtime.py
python3 tools/native_codec_tests.py
python3 tools/native_platform_tests.py

echo "-> Website renderer and bilingual documentation"
python3 tools/build_site_tests.py
python3 tools/desktop_release_tests.py
python3 tools/check-release.py

echo "-> Formatting"
# Format every authored workspace member, preserving vendored upstream style.
cargo fmt -- --check

echo "-> Lint (no warning tolerated)"
cargo clippy --locked --offline --all-targets -- -D warnings

echo "-> Tests"
if command -v ffmpeg >/dev/null 2>&1; then
    export AEDE_REQUIRE_FFMPEG=1
    echo "   FFmpeg available: conversion regressions are required"
elif [[ "${AEDE_REQUIRE_FFMPEG:-}" == "1" ]]; then
    echo "FFmpeg is required for this verification run" >&2
    exit 1
else
    echo "   FFmpeg unavailable: optional conversion coverage will be skipped"
fi
cargo test --locked --offline --no-fail-fast
cargo test -p symphonia-codec-vorbis --locked --offline

echo "-> Masked account entry in real pseudo-terminals"
stats_target="${CARGO_TARGET_DIR:-target}"
python3 tools/accounts_terminal_tests.py --binary "$stats_target/debug/aede"
python3 tools/playback_terminal_tests.py --binary "$stats_target/debug/aede"
python3 crates/aede-mcp/tests/stdio_smoke.py "$stats_target/debug/aede-mcp" "$stats_target/debug/aede"

echo "-> Generated project statistics and bilingual documentation"
python3 tools/project-stats.py --tests --all-tests --output "$stats_target/project-stats.json"
python3 tools/build-site.py --check --project-stats "$stats_target/project-stats.json"

# Broken doc links are silent everywhere else: neither the build nor clippy
# reads them. Moving an item between modules is exactly what breaks them, and
# the documentation is where the reasoning behind this code lives.
echo "-> Documentation (no broken link)"
RUSTDOCFLAGS="-D warnings" cargo doc --locked --offline --no-deps --quiet

mkdir -p dist-site/docs/rust
cp -R "$stats_target/doc/." dist-site/docs/rust/
python3 tools/check-site.py dist-site --require-rustdoc

echo "-> Release build"
cargo build --locked --offline --release

echo
echo "All green."
