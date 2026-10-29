"""Regenerate the original WavPack exponent vector via its public encoder API."""
from pathlib import Path
import subprocess
import sys
if len(sys.argv) != 2:
    raise SystemExit('Usage: generate-conformance.py /path/to/wavpack-normalization')
subprocess.run([sys.argv[1], str(Path(__file__).parent/'float32-norm142.wv')], check=True)
