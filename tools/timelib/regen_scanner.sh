#!/usr/bin/env bash
# Regenerates the two re2c scanners of the port with re2rust 4.1 (Docker image built from
# research/timelib-port/docker/Dockerfile):
#   src/timelib/parse_date/scanner.rs           from timelib's parse_date.re          (strtotime() & co.)
#   src/timelib/parse_iso_intervals/scanner.rs  from timelib's parse_iso_intervals.re (DateInterval/DatePeriod strings)
#
#   tools/timelib/regen_scanner.sh <PHPSRC>/ext/date/lib
#
# Steps: tools/timelib/gen_scanner_re.py / tools/timelib/gen_iso_scanner_re.py assemble scanner.re (verbatim upstream
# definitions + Rust actions from tools/timelib/scanner_rules.re.rs / tools/timelib/iso_scanner_rules.re.rs), then re2rust -b
# (bit vectors, as timelib's committed C scanners use) writes the state machine as code and tools/timelib/scanner_tables.py
# turns that into tables, scanner.rs. All files are committed; building the crate does not need re2c.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
LIB="${1:?path to PHPSRC/ext/date/lib}"
# Accept the old form (path to parse_date.re) too.
if [ -f "$LIB" ]; then LIB="$(dirname "$LIB")"; fi
IMAGE="${TWIG_TIMELIB_TOOLS_IMAGE:-twig-timelib-tools}"
# On Windows (Git Bash) hand native paths to python and docker.
if command -v cygpath >/dev/null 2>&1; then ROOT="$(cygpath -m "$ROOT")"; LIB="$(cygpath -m "$LIB")"; fi

python -I "$ROOT/tools/timelib/gen_scanner_re.py" "$LIB/parse_date.re" "$ROOT/src/timelib/parse_date/scanner.re"
python -I "$ROOT/tools/timelib/gen_iso_scanner_re.py" "$LIB/parse_iso_intervals.re" "$ROOT/src/timelib/parse_iso_intervals/scanner.re"
for dir in parse_date parse_iso_intervals; do
    MSYS_NO_PATHCONV=1 docker run --rm -v "$ROOT/src/timelib/$dir:/w" "$IMAGE" \
        sh -c 're2rust -b --no-generation-date -W -o /w/scanner.tmp /w/scanner.re'
    python -I "$ROOT/tools/timelib/scanner_tables.py" "$ROOT/src/timelib/$dir/scanner.tmp" "$ROOT/src/timelib/$dir/scanner.rs"
    rm "$ROOT/src/timelib/$dir/scanner.tmp"
    echo "wrote $ROOT/src/timelib/$dir/scanner.rs"
done
