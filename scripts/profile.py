#!/usr/bin/env python3
"""`just profile <scenario>`: where a benchmark scenario spends its time (docs/performance.md).

Runs the scenario (crates/space-app/benches/space.rs) in Criterion's profiling mode for a while,
samples it with macOS's `sample`, and prints the functions with the most time of their own and
Space's own functions by time spent inside them. The full sample is kept in
target/perf/profile-<scenario>.txt.

  just profile stream_long            10 s
  just profile stream_long --secs 30
"""

import re
import subprocess
import sys
import time
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "target" / "perf"


def idents(symbol):
    """The identifiers in a v0-mangled Rust symbol: each is its length, an optional `_`, then
    itself (`4gpui`, `6Window`, `11paint_glyph`)."""
    out, i = [], 0
    while i < len(symbol):
        m = re.match(r"(\d+)(_?)", symbol[i:])
        if m and (i == 0 or not symbol[i - 1].isdigit()):
            n = int(m.group(1))
            start = i + len(m.group(0))
            word = symbol[start : start + n]
            if n and len(word) == n and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", word):
                out.append(word)
                i = start + n
                continue
        i += 1
    return out


def demangle(symbol):
    """A readable name: a Rust symbol's last path segments (`gpui::Window::paint_glyph`)."""
    symbol = re.sub(r"\s+\(in .*", "", symbol).strip().split(" + ")[0]
    if not symbol.startswith("_R"):
        return symbol[:100]
    # Crate hashes can read as identifiers; real names are snake_case or CamelCase.
    names = [n for n in idents(symbol) if re.fullmatch(r"(?:[A-Z][a-z0-9]+)+|[a-z][a-z0-9_]+", n)]
    return "::".join(names[-3:]) if names else symbol[:60]


def main(argv):
    if not argv or argv[0].startswith("-"):
        sys.exit("usage: just profile <scenario> [--secs N]")
    scenario, secs = argv[0], 10.0
    if "--secs" in argv:
        secs = float(argv[argv.index("--secs") + 1])
    OUT.mkdir(parents=True, exist_ok=True)
    built = subprocess.run(["cargo", "bench", "-p", "space-app", "--bench", "space", "--profile", "dev", "--no-run", "--message-format=json"], cwd=ROOT, capture_output=True, text=True)
    exe = None
    for line in built.stdout.splitlines():
        m = re.search(r'"executable":"([^"]+)"', line)
        if m and "/space-" in m.group(1):
            exe = m.group(1)
    if not exe:
        sys.stderr.write(built.stderr[-3000:])
        sys.exit("profile: couldn't build the benchmarks")
    proc = subprocess.Popen([exe, "--bench", f"^{scenario}$", "--profile-time", str(secs + 8)], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    time.sleep(4)  # the fixture opens and settles
    out = OUT / f"profile-{scenario}.txt"
    subprocess.run(["sample", str(proc.pid), str(int(secs)), "-file", str(out)], capture_output=True)
    proc.kill()
    proc.wait()
    text = out.read_text() if out.exists() else ""
    if "Call graph" not in text:
        sys.exit(f"profile: no samples (is {scenario} a scenario? just perf full lists them)")

    # Main thread only: where GPUI renders.
    graph = text.split("Call graph:")[1].split("Total number in stack")[0]
    main = re.split(r"\n(?=    \d+ Thread_)", graph)[1].split("\n")
    total = int(main[0].split()[0])

    def depth(line):
        return len(line) - len(line.lstrip(" +!:|"))

    own, inside = Counter(), Counter()
    for i, line in enumerate(main[1:], 1):
        m = re.match(r"^[\s+!:|]*(\d+) (.*)", line)
        if not m:
            continue
        count, sym = int(m.group(1)), m.group(2)
        name = demangle(sym)
        nxt = main[i + 1] if i + 1 < len(main) else ""
        if not (re.match(r"^[\s+!:|]*\d+ ", nxt) and depth(nxt) > depth(line)):
            own[name] += count
        if "space_app" in sym or "space_ui" in sym or "space_core" in sym:
            inside[name] = max(inside[name], count)

    def table(title, counter, n):
        print(f"\n{title}")
        for name, count in counter.most_common(n):
            print(f"  {count / total:6.1%}  {name}")

    print(f"profile: {scenario}, {total} samples of the main thread in {secs:g} s · {out.relative_to(ROOT)}")
    table("Most time of their own:", own, 20)
    table("Space's functions, time inside each:", inside, 20)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
