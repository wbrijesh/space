#!/usr/bin/env bash
# See the working tree's build: a window of its own, never the user's Space.
#
#   look.sh <scenario> [script]   build, open the scenario in a new window on a private server,
#                                 replay the script (devscript commands, see
#                                 crates/space-app/src/devscript.rs), save its shots, close it
#
# With no script it waits for the window to settle and takes one shot. Shots land in
# $SPACE_LOOK_DIR (default /tmp/space-look/<scenario>), and their paths are printed.
# SPACE_LOOK_LOG=<file> keeps the app's log, with what the script's commands printed.
#
# This is how to screenshot Space while working on it. Don't capture the user's Space window
# (screencapture, the Dock, AeroSpace): it's on another build, and it's theirs. A scripted window
# shares nothing with it: no server, keeper, settings or threads (SPACE_SCRIPT makes it private,
# and SPACE_SERVER_DIR must stay unset, or it'd go to a shared server without the stub agent).
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
scenario="${1:?usage: look.sh <scenario> [script]   (scenarios: just run --scenario list)}"
script="${2:-}"
out="${SPACE_LOOK_DIR:-/tmp/space-look/$scenario}"
work="$(mktemp -d /tmp/space-look-run.XXXXXX)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$out"

if [ -z "$script" ]; then
    script="$work/script.txt"
    printf 'wait 2500\nshot %s\nquit\n' "$scenario" > "$script"
fi
grep -qE '^\s*quit\b' "$script" || echo "note: the script doesn't quit; the window is closed after 120 s" >&2

(cd "$root" && just build > "$work/build.log" 2>&1) || { tail -30 "$work/build.log" >&2; echo "build failed" >&2; exit 1; }
"$root/scripts/dev-bundle.sh" > /dev/null

env -u SPACE_SERVER_DIR SPACE_SCRIPT="$script" SPACE_SHOT_DIR="$out" \
    SPACE_TARGET_DIR="$root/target/debug" SPACE_PROJECT="$root" SPACE_RELOAD_PLUGINS=1 \
    "$root/target/debug/Space.app/Contents/MacOS/Space" --scenario "$scenario" > "$work/app.log" 2>&1 &
pid=$!
for _ in $(seq 1 240); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
if kill -0 "$pid" 2>/dev/null; then kill "$pid"; wait "$pid" 2>/dev/null || true; fi

grep -E '^script: .*(failed|cannot|unknown)' "$work/app.log" >&2 || true
# SPACE_LOOK_LOG=<file> keeps the app's log (what the script's commands printed, `script: …`).
if [ -n "${SPACE_LOOK_LOG:-}" ]; then cp "$work/app.log" "$SPACE_LOOK_LOG"; fi
ls "$out"/*.png 2>/dev/null || echo "no shots in $out" >&2
