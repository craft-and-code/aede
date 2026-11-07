#!/usr/bin/env bash
# Build the selected shared analysis source, then use the full verification gate.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ $# -gt 0 ]]; then
    echo "Usage: bash tools/build.sh"
    echo "Verify and build Aede with the selected shared analysis source."
    if [[ $# -eq 1 && ( "$1" == "--help" || "$1" == "-h" ) ]]; then
        exit 0
    fi
    exit 2
fi

cargo fetch --locked
bash tools/check.sh
