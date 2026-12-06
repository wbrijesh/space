#!/usr/bin/env python3
"""`just perf`: run Space's window benchmarks (crates/space-app/benches/space.rs), compare them
with the committed baseline (perf/baseline.json) and the budgets (perf/budgets.toml).

  just perf                     the quick set, compared with the baseline
  just perf full                every scenario, with more samples
  just perf <scenario>…         those scenarios
  just perf --constrained …     on the efficiency cores at background priority (a weak machine)
  just perf-baseline [--accept-regression "why"]   record the current numbers as the baseline

The baseline is recorded with the quick set's settings, as the gate runs (GPUI's reports count
warm-up iterations, so runs with other settings aren't comparable). The gate is foreground
instructions per iteration: they don't depend on the machine's load or
heat (Zed measures their noise at about ±0.01%), so a change past TOLERANCE is real. Wall times
are shown and judged against the budgets on this machine. Results: target/perf/latest.json.
"""

import json
import os
import re
import subprocess
import sys
import time
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BASELINE = ROOT / "perf" / "baseline.json"
BUDGETS = ROOT / "perf" / "budgets.toml"
LATEST = ROOT / "target" / "perf" / "latest.json"
HISTORY = ROOT / "perf" / "history.md"

# More foreground instructions than the baseline by more than this fails.
TOLERANCE = 0.02

QUICK = ["idle", "spinner", "dots_step", "stream_long", "type_in_composer", "switch_thread", "open_thread", "scroll", "sidebar_2000"]
# The other scenarios (search_type) run in `just perf full` and by name, not in the pre-commit gate,
# which stays under 90 s.
# Criterion settings: instructions are stable, so a few samples are enough for the gate.
SETTINGS = {
    "quick": ["--warm-up-time", "0.3", "--measurement-time", "1", "--sample-size", "10"],
    "full": ["--warm-up-time", "1", "--measurement-time", "3", "--sample-size", "30"],
}

UNITS = {"": 1, "K": 1e3, "M": 1e6, "G": 1e9}
TIMES = {"ns": 1e-6, "µs": 1e-3, "us": 1e-3, "ms": 1.0, "s": 1e3}


def bold(s):
    return f"\033[1m{s}\033[0m" if sys.stdout.isatty() else s


def color(s, code):
    return f"\033[{code}m{s}\033[0m" if sys.stdout.isatty() else s


def run_benches(names, mode, constrained=False):
    filt = "^(" + "|".join(re.escape(n) for n in names) + ")$" if names else "."
    cmd = ["cargo", "bench", "-p", "space-app", "--bench", "space", "--profile", "dev", "--", filt, "--noplot"] + SETTINGS[mode]
    if constrained:
        # Build at full speed, then run confined: efficiency cores, background QoS.
        subprocess.run(cmd[:8] + ["--no-run"], cwd=ROOT, capture_output=True)
        cmd = ["taskpolicy", "-c", "background"] + cmd
    print(bold("perf: ") + " ".join(cmd[:8]) + f"  ({mode})", file=sys.stderr)
    started = time.time()
    out = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)
    if out.returncode != 0:
        sys.stderr.write(out.stdout[-4000:] + out.stderr[-4000:])
        sys.exit("perf: the benchmarks failed to run")
    # Criterion prints its times on stdout, GPUI its reports on stderr.
    return out.stdout + "\n" + out.stderr, time.time() - started


def number(text):
    m = re.match(r"([\d.]+)\s*([KMG]?)", text)
    return float(m.group(1)) * UNITS[m.group(2)] if m else None


def ms(text):
    m = re.match(r"([\d.]+)\s*(ns|µs|us|ms|s)\b", text)
    return float(m.group(1)) * TIMES[m.group(2)] if m else None


def parse(stdout):
    """GPUI's bench reports → {scenario: metrics}."""
    results = {}
    for block in re.split(r"\nGPUI bench report \(all observed iterations\): ", "\n" + stdout)[1:]:
        name, _, body = block.partition("\n")
        name = name.strip()
        r = {}
        for key, label in [
            ("instructions", "foreground instructions per iteration"),
            ("allocations", "foreground allocations per iteration"),
            ("bytes", "allocated bytes per iteration"),
        ]:
            m = re.search(rf"^\s*{label}: median ([^(]+)", body, re.M)
            if m:
                r[key] = number(m.group(1))
        draw = re.search(r"^\s*window draw:\n((?:\s{4}.*\n?)+)", body, re.M)
        if draw:
            for stat in ("p50", "p99", "max"):
                m = re.search(rf"{stat}: (\S+)", draw.group(1))
                if m:
                    r[f"draw_{stat}_ms"] = ms(m.group(1))
            m = re.search(r"samples: (\d+)", draw.group(1))
            r["frames"] = int(m.group(1)) if m else 0
        m = re.search(r"invalidations per frame: mean ([\d.]+)", body)
        if m:
            r["invalidations"] = float(m.group(1))
        results[name] = r
    # Criterion's time per iteration (the change plus every frame it asked for).
    for m in re.finditer(r"^(\w+)\s+time:\s+\[\S+ \S+ (\S+ \S+) ", stdout, re.M):
        results.setdefault(m.group(1), {})["iteration_ms"] = ms(m.group(2))
    return results


def load_json(path):
    return json.loads(path.read_text()) if path.exists() else {}


def fmt_count(n):
    if n is None:
        return "—"
    for unit, scale in (("G", 1e9), ("M", 1e6), ("K", 1e3)):
        if n >= scale:
            return f"{n / scale:.1f} {unit}"
    return f"{n:.0f}"


def fmt_ms(x):
    return "—" if x is None else f"{x:.2f} ms"


def report(results, baseline, budgets):
    """Print the table; return the regressions (scenario, change)."""
    regressions = []
    print()
    print(bold(f"{'scenario':<18} {'per iteration':>14} {'draw p99':>10} {'instructions':>13} {'vs baseline':>12} {'allocs':>9}  budget"))
    for name in sorted(results, key=lambda n: QUICK.index(n) if n in QUICK else 99):
        r = results[name]
        base = baseline.get("scenarios", {}).get(name, {})
        change = ""
        if base.get("instructions") and r.get("instructions"):
            delta = r["instructions"] / base["instructions"] - 1
            change = f"{delta:+.1%}"
            if delta > TOLERANCE:
                regressions.append((name, delta))
                change = color(change, "31")
            elif delta < -TOLERANCE:
                change = color(change, "32")
        budget = budgets.get(name, {})
        verdict = ""
        if "draw_p99_ms" in budget and r.get("draw_p99_ms") is not None:
            over = r["draw_p99_ms"] > budget["draw_p99_ms"]
            verdict = color(f"over (≤ {budget['draw_p99_ms']} ms)", "33") if over else color("ok", "32")
        print(f"{name:<18} {fmt_ms(r.get('iteration_ms')):>14} {fmt_ms(r.get('draw_p99_ms')):>10} {fmt_count(r.get('instructions')):>13} {change:>12} {fmt_count(r.get('allocations')):>9}  {verdict}")
    print()
    return regressions


def machine():
    chip = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip()
    return chip or "unknown"


def commit():
    return subprocess.run(["git", "rev-parse", "--short", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def main(argv):
    save = argv and argv[0] == "--save"
    if save:
        argv = argv[1:]
    accept = None
    if "--accept-regression" in argv:
        i = argv.index("--accept-regression")
        accept = argv[i + 1] if i + 1 < len(argv) else sys.exit("perf: --accept-regression needs a reason")
        argv = argv[:i] + argv[i + 2:]
    constrained = "--constrained" in argv
    argv = [a for a in argv if a != "--constrained"]
    if save and constrained:
        sys.exit("perf: the baseline is recorded unconstrained")
    mode = "full" if argv[:1] == ["full"] else "quick"
    names = [] if mode == "full" else (argv or QUICK)
    # The baseline is recorded as the gate measures (quick): GPUI's reports count warm-up
    # iterations, so runs with other settings aren't comparable.
    if save:
        names, mode = QUICK, "quick"

    stdout, took = run_benches(names, mode, constrained)
    results = parse(stdout)
    if not results:
        sys.exit("perf: no benchmark reports in the output")
    LATEST.parent.mkdir(parents=True, exist_ok=True)
    LATEST.write_text(json.dumps({"commit": commit(), "machine": machine(), "mode": mode, "constrained": constrained, "scenarios": results}, indent=2))
    if constrained:
        print(bold("perf: constrained") + " (efficiency cores, background priority): wall times are this weak machine's; instructions as ever", file=sys.stderr)
    baseline = load_json(BASELINE)
    budgets = tomllib.loads(BUDGETS.read_text()) if BUDGETS.exists() else {}
    regressions = report(results, baseline, budgets)
    print(f"perf: {took:.0f} s · results in {LATEST.relative_to(ROOT)}", file=sys.stderr)

    if save:
        if regressions and not accept:
            for name, delta in regressions:
                print(f"perf: {name} is {delta:+.1%} instructions over the baseline", file=sys.stderr)
            sys.exit('perf: not saved; if the regression is intended: just perf-baseline --accept-regression "why"')
        old = baseline.get("scenarios", {})
        BASELINE.write_text(json.dumps({"commit": commit(), "machine": machine(), "scenarios": results}, indent=2) + "\n")
        with HISTORY.open("a") as h:
            for name, r in results.items():
                before = old.get(name, {}).get("instructions")
                after = r.get("instructions")
                change = f"{after / before - 1:+.1%}" if before and after else "new"
                why = f" · accepted: {accept}" if accept and any(n == name for n, _ in regressions) else ""
                h.write(f"| {time.strftime('%Y-%m-%d')} | {commit()} | {name} | {fmt_count(before)} → {fmt_count(after)} ({change}) | {fmt_ms(r.get('draw_p99_ms'))}{why} |\n")
        print(f"perf: baseline saved ({BASELINE.relative_to(ROOT)}), history in {HISTORY.relative_to(ROOT)}", file=sys.stderr)
        return 0
    if regressions:
        for name, delta in regressions:
            print(f"perf: {name} needs {delta:+.1%} more instructions than the baseline (> {TOLERANCE:.0%}); profile it: just profile {name}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
