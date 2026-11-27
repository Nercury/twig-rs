# usage: python measure.py <path of the probe executable> [filter]: the bytes per level of every workload
# (research/stack.md); the probe is built with `cargo build --release` (or a debug build) in this directory.
import subprocess, sys

probe = sys.argv[1]
flt = sys.argv[2] if len(sys.argv) > 2 else ''

W = []
for kind in ['chain', 'concat', 'filters', 'attrs', 'unary', 'ternary', 'parens', 'arrays', 'ifs', 'fors']:
    small = kind in ('parens', 'arrays', 'ifs', 'fors', 'unary', 'ternary')
    sizes = (40, 80) if small else (100, 200)
    for phase in ['parse', 'visit', 'codegen', 'drop', 'env']:
        W.append((f'compile:{kind}:{phase}', sizes))
for kind in ['macro', 'macro_map', 'include', 'block', 'arrow']:
    W.append((f'runtime:{kind}', (50, 100)))
for kind in ['drop', 'compare', 'identical', 'eq', 'var_dump', 'var_export', 'print_r', 'json', 'query', 'debug', 'serde',
             'tpl_compare', 'tpl_dump', 'tpl_print', 'tpl_sort']:
    W.append((f'value:{kind}', (500, 1000)))

for name, (a, b) in W:
    if flt and flt not in name:
        continue
    try:
        out = subprocess.run([probe, name, str(a), str(b)], capture_output=True, text=True, timeout=600)
        lines = [l.split() for l in out.stdout.strip().splitlines()]
        pa = int(lines[0][2]); pb = int(lines[1][2])
        slope = (pb - pa) / (b - a)
        print(f'{name:28} {a:6} {pa:10} {b:6} {pb:10}  {slope:9.0f} B/level', flush=True)
    except Exception as e:
        print(f'{name:28} FAILED {e} {out.stderr[-300:] if out else ""}', flush=True)
