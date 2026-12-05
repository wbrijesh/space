#!/usr/bin/env sh
# Run a build step and say how long it took: `timed.sh <label> <command> [args…]`. Each run is
# appended to target/perf/build-times.jsonl (`just build-times` shows them); an incremental Rust
# build (target/debug/Space already there) past 120 s gets a warning, the point at which the
# dev profile's opt-level for our UI crates comes down (docs/performance.md).
set -u
label="$1"; shift
root="$(cd "$(dirname "$0")/.." && pwd)"
kind=clean
[ -x "$root/target/debug/Space" ] && kind=incremental
start=$(date +%s)
"$@"
code=$?
secs=$(( $(date +%s) - start ))
mkdir -p "$root/target/perf"
commit="$(git -C "$root" rev-parse --short HEAD 2>/dev/null || echo unknown)"
printf '{"when":"%s","label":"%s","kind":"%s","secs":%d,"commit":"%s","ok":%s}\n' \
    "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$label" "$kind" "$secs" "$commit" "$([ $code -eq 0 ] && echo true || echo false)" \
    >> "$root/target/perf/build-times.jsonl"
echo "$label: ${secs} s ($kind)" >&2
if [ "$kind" = incremental ] && [ "$label" = build-rust ] && [ "$secs" -gt 120 ]; then
    echo "warning: an incremental build took ${secs} s, over the 120 s budget (docs/performance.md)" >&2
fi
exit $code
