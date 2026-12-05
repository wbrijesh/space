#!/usr/bin/env python3
"""`just perf-idle`: what Space costs when nobody's using it (docs/performance.md, Energy).

Opens Space on a scenario (a private server inside the process, the stub agent), lets it settle,
then measures the app process for a while in each case: CPU time, wakeups, the kernel's energy
estimate, from proc_pid_rusage (what Activity Monitor's Energy Impact is made of). Each case is
judged against its budget.

  just perf-idle              every case, 20 s each
  just perf-idle <case>…      those cases (names below)
  just perf-idle --secs 60    measure longer

AeroSpace parks a window on a workspace that isn't showing, so each case puts its own window (only
it, found by its process id) where it needs it: the focused workspace to be seen, workspace 9 to
be parked. Wakeup budgets allow 2/s when idle: the scenario's server runs inside the process (the
real one is a process of its own). A working thread's indicators step 4 times a second in an
inactive window (motion::INACTIVE_STEP), and each step redraws and presents the whole window,
about 4 ms of CPU across the process: hence 1.2 CPU-s/min and 60 wakeups/s there.
"""

import ctypes
import ctypes.util
import os
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / "target" / "debug" / "Space.app" / "Contents" / "MacOS" / "Space"

# (name, scenario, devscript lines after settling, what it is, budget CPU-s/min, wakeups/s)
CASES = [
    ("idle", "long-transcript", ["@workspace focused"], "a finished thread, window shown", 0.06, 2.0),
    ("working", "thread-working", ["@workspace focused"], "a thread working, nothing streaming, window shown", 1.2, 60.0),
    ("background", "thread-working", ["key cmd-n", "@workspace focused"], "a new thread shown, another working in the sidebar", 1.2, 60.0),
    ("working-minimized", "thread-working", ["minimize"], "the same, window minimized", 0.06, 2.0),
    ("working-hidden", "thread-working", ["hide"], "the same, app hidden (⌘H)", 0.06, 2.0),
    ("working-elsewhere", "thread-working", ["@workspace 9"], "the same, window on another AeroSpace workspace", 0.06, 2.0),
]
SETTLE = 12.0


class RusageInfoV4(ctypes.Structure):
    _fields_ = [("ri_uuid", ctypes.c_uint8 * 16)] + [
        (name, ctypes.c_uint64)
        for name in (
            "ri_user_time ri_system_time ri_pkg_idle_wkups ri_interrupt_wkups ri_pageins ri_wired_size "
            "ri_resident_size ri_phys_footprint ri_proc_start_abstime ri_proc_exit_abstime "
            "ri_child_user_time ri_child_system_time ri_child_pkg_idle_wkups ri_child_interrupt_wkups "
            "ri_child_pageins ri_child_elapsed_abstime ri_diskio_bytesread ri_diskio_byteswritten "
            "ri_cpu_time_qos_default ri_cpu_time_qos_maintenance ri_cpu_time_qos_background "
            "ri_cpu_time_qos_utility ri_cpu_time_qos_legacy ri_cpu_time_qos_user_initiated "
            "ri_cpu_time_qos_user_interactive ri_billed_system_time ri_serviced_system_time "
            "ri_logical_writes ri_lifetime_max_phys_footprint ri_instructions ri_cycles ri_billed_energy "
            "ri_serviced_energy ri_interval_max_phys_footprint ri_runnable_time"
        ).split()
    ]


class Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


libproc = ctypes.CDLL(ctypes.util.find_library("proc"))
libc = ctypes.CDLL(ctypes.util.find_library("c"))
_tb = Timebase()
libc.mach_timebase_info(ctypes.byref(_tb))
TICK_NS = _tb.numer / _tb.denom  # rusage times are mach ticks on Apple silicon


def rusage(pid):
    info = RusageInfoV4()
    if libproc.proc_pid_rusage(pid, 4, ctypes.byref(info)) != 0:
        raise OSError(f"proc_pid_rusage({pid}) failed")
    return {
        "cpu_s": (info.ri_user_time + info.ri_system_time) * TICK_NS / 1e9,
        "wakeups": info.ri_pkg_idle_wkups + info.ri_interrupt_wkups,
        "energy_j": info.ri_billed_energy / 1e9,
        "instructions": info.ri_instructions,
    }


def move_to_workspace(pid, workspace):
    if workspace == "focused":
        workspace = subprocess.run(["aerospace", "list-workspaces", "--focused"], capture_output=True, text=True).stdout.strip()
    for _ in range(20):
        out = subprocess.run(["aerospace", "list-windows", "--monitor", "all", "--pid", str(pid), "--format", "%{window-id}"], capture_output=True, text=True)
        ids = out.stdout.split()
        if ids:
            break
        time.sleep(0.5)
    else:
        sys.exit(f"perf-idle: no AeroSpace window for pid {pid}")
    for wid in ids:
        subprocess.run(["aerospace", "move-node-to-workspace", "--window-id", wid, workspace], check=True)
        # Floating, so it keeps its size: tiled beside other windows it can be narrow enough
        # that Space closes its sidebar (and the dots go with it).
        subprocess.run(["aerospace", "layout", "--window-id", wid, "floating"], check=True)


def measure(case, secs):
    name, scenario, setup, _, _, _ = case
    # The window is sized after AeroSpace has placed it (a tiled window can be too narrow for
    # the sidebar).
    script = ["wait 4000", "resize 1280 820"] + [c for c in setup if not c.startswith("@")] + [f"wait {int((SETTLE + secs + 30) * 1000)}", "quit"]
    with tempfile.NamedTemporaryFile("w", suffix=".script", delete=False) as f:
        f.write("\n".join(script) + "\n")
    env = {k: v for k, v in os.environ.items() if k != "SPACE_SERVER_DIR"}
    # As scripts/look.sh launches it: the bundle, the stub agent and plugins from this checkout.
    env.update(SPACE_SCRIPT=f.name, SPACE_TARGET_DIR=str(ROOT / "target" / "debug"), SPACE_PROJECT=str(ROOT), SPACE_RELOAD_PLUGINS="1")
    proc = subprocess.Popen([str(APP), "--scenario", scenario], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    try:
        time.sleep(2.5)
        for c in setup:
            if c.startswith("@workspace "):
                move_to_workspace(proc.pid, c.split()[1])
        time.sleep(SETTLE - 2.5)
        a = rusage(proc.pid)
        time.sleep(secs)
        b = rusage(proc.pid)
    finally:
        os.killpg(proc.pid, signal.SIGTERM)
        proc.wait(timeout=10)
        os.unlink(f.name)
    return {
        "cpu_per_min": (b["cpu_s"] - a["cpu_s"]) * 60 / secs,
        "wakeups_per_s": (b["wakeups"] - a["wakeups"]) / secs,
        "energy_mw": (b["energy_j"] - a["energy_j"]) / secs * 1000,
    }


def main(argv):
    secs = 20.0
    if "--secs" in argv:
        i = argv.index("--secs")
        secs = float(argv[i + 1])
        argv = argv[:i] + argv[i + 2:]
    names = set(argv)
    cases = [c for c in CASES if not names or c[0] in names]
    if names - {c[0] for c in CASES}:
        sys.exit(f"perf-idle: cases are {', '.join(c[0] for c in CASES)}")
    subprocess.run([str(ROOT / "scripts" / "dev-bundle.sh")], check=True, stdout=subprocess.DEVNULL)
    if not APP.exists():
        sys.exit("perf-idle: build first (just build)")
    print(f"{'case':<20} {'CPU-s/min':>10} {'wakeups/s':>10} {'energy':>10}  budget")
    failed = False
    for case in cases:
        r = measure(case, secs)
        over = r["cpu_per_min"] > case[4] or r["wakeups_per_s"] > case[5]
        failed |= over
        verdict = f"over (≤ {case[4]} CPU-s/min, ≤ {case[5]:g}/s)" if over else "ok"
        print(f"{case[0]:<20} {r['cpu_per_min']:>10.3f} {r['wakeups_per_s']:>10.1f} {r['energy_mw']:>8.1f}mW  {verdict}   {case[3]}", flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
