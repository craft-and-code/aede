#!/usr/bin/env python3
"""Conservative source tripwire for known callback bodies, complementing allocation audits.

This detects direct forbidden operations; it is not a Rust call-graph/lock-freedom proof.
Run the real callback allocation tests as well. No audio or user files are opened.
"""
import argparse
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[1]
TOKENS = re.compile(r'//[^\n]*|/\*.*?\*/|"(?:\\.|[^"\\])*"', re.S)
FORBIDDEN = re.compile(r'\b(?:vec!|format!|print(?:ln)?!|eprint(?:ln)?!|dbg!|Box\s*::\s*new|Vec\s*::\s*(?:new|with_capacity)|(?:std\s*::\s*)?(?:fs|thread)\s*::|(?:malloc|calloc|realloc|free|sleep|park|yield_now)\s*\()|\.\s*(?:lock|try_lock|wait|recv|recv_timeout|join|to_vec|to_owned|to_string|reserve|reserve_exact|push|push_str)\s*\(')

def bodies(source, names):
    code = TOKENS.sub(lambda m: ' ' * len(m[0]), source)
    for name in names:
        match = re.search(r'\bfn\s+' + re.escape(name) + r'\b[^\{\}]*\{', code)
        if match is None:
            raise ValueError(f'missing audited function {name}')
        start = match.end()
        depth, end = 1, start
        while depth and end < len(code):
            depth += (code[end] == '{') - (code[end] == '}')
            end += 1
        if depth:
            raise ValueError(f'unclosed audited function {name}')
        yield name, code[start:end - 1]

def inspect(source, names):
    found = []
    for name, body in bodies(source, names):
        for match in FORBIDDEN.finditer(body):
            # These are reviewed fixed-size meter/ring writers, not Vec::push.
            if match[0].strip().startswith('.push') and re.search(r'(?:transport\.ppm|spectrum)$', body[:match.start()].rstrip()):
                continue
            found.append((name, match[0]))
    return found

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--phemios', type=pathlib.Path)
    args = parser.parse_args()
    targets = {
        ROOT/'crates/aede-audio/src/output/render.rs': ['render', 'render_callback'],
        ROOT/'crates/aede-audio/src/dop/render.rs': ['render', 'next_frame', 'settings'],
        ROOT/'crates/aede-audio/src/device_samples.rs': ['from_pcm'],
        ROOT/'crates/aede-audio/src/queue.rs': ['render_mapped'],
    }
    if args.phemios:
        targets[args.phemios/'core/src/playback/output.rs'] = ['render']
    failed = False
    for path, names in targets.items():
        try:
            found = inspect(path.read_text(), names)
        except (OSError, ValueError) as error:
            print(f'{path.name}: {error}')
            failed = True
            continue
        for name, token in found:
            print(f'{path.name}:{name}: forbidden callback operation {token}')
        failed |= bool(found)
    if failed:
        return 1
    print('Callback source tripwires passed; transitive allocations require the runtime audit tests.')
    return 0

if __name__ == '__main__':
    raise SystemExit(main())
