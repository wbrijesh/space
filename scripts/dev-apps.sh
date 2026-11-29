#!/usr/bin/env bash
# The two local apps, kept on the latest build:
#   Space      Space building itself: the build it switched to last (~/.space/builds/current),
#              or before self-hosting this repo's dev bundle (target/debug/Space.app); workspace 2
#   SpaceTest  a copy in ~/.cache/space-test with the `changes` scenario and a fake `gh`, on 9
# Both run detached (nohup; logs and state in ~/.cache/space-dev), so closing a terminal or
# interrupting an agent doesn't stop them. Windows are moved by window id, without focusing them,
# and neither app takes focus: each start checks that it didn't (guard).
#
#   dev-apps.sh open     start whichever isn't running
#   dev-apps.sh update   build the working tree (committed or not), then restart SpaceTest on it (a
#                        failed build changes nothing). It never touches Space: you choose when
#                        Space moves to a new build (its notice or menu bar item once self-hosting,
#                        `stop` and `open` before)
#   dev-apps.sh self-host  stage this build, quit Space's server (running turns stop, once) and
#                        start Space from the staged build: from then on it updates itself
#   dev-apps.sh status   what's running, on which build, and whether it's the latest
#   dev-apps.sh stop     quit both
#   dev-apps.sh log      follow both logs
#
# Agents: Space is the user's window (you may be running inside it). Don't start, stop, restart,
# relaunch or screenshot it. Check your work in SpaceTest (`update`) or with `just look`.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
state="$HOME/.cache/space-dev"
test_dir="$HOME/.cache/space-test"
fixture="$test_dir/changes-test"
mkdir -p "$state"

# Per app: the executable, how to find its process, and its workspace.
current="$HOME/.space/builds/current"
# The staged build Space runs from once self-hosting, else none.
staged() { [ -f "$current" ] && [ -d "$(cat "$current")" ] && cat "$current" || true; }
exe() {
    case "$1" in
        space) if [ -n "$(staged)" ]; then echo "$(staged)/Contents/MacOS/Space"; else echo "$root/target/debug/Space.app/Contents/MacOS/Space"; fi ;;
        test) echo "$test_dir/SpaceTest" ;;
    esac
}
pattern() { case "$1" in space) echo "Space.app/Contents/MacOS/Space\$" ;; test) echo "SpaceTest --scenario changes" ;; esac; }
workspace() { case "$1" in space) echo 2 ;; test) echo 9 ;; esac; }
name() { case "$1" in space) echo Space ;; test) echo SpaceTest ;; esac; }

# `-a` everywhere: pgrep and pkill skip their own ancestors by default, and an agent working
# inside Space runs these under it (Space → keeper → server → agent → shell). Without it, Space
# looks stopped from there, and `update` starts a second one that exits at launch.
pid_of() { pgrep -a -f "$(pattern "$1")" | head -1 || true; }

# This script runs under Space's keeper (an agent in Space ran it): quitting the keeper would
# stop the script itself.
under_keeper() {
    local keeper="space-keeper --socket $HOME/.space/keeper.sock"
    [ -n "$(pgrep -a -f "$keeper" || true)" ] && [ -z "$(pgrep -f "$keeper" || true)" ]
}

start() {
    local app="$1" pid
    if [ -n "$(pid_of "$app")" ]; then echo "$(name "$app"): already running"; return; fi
    [ -x "$(exe "$app")" ] || { echo "$(name "$app"): not built yet (run: just apps-update)" >&2; return 1; }
    # The subshell execs into the app, so $! is the app's pid and nothing else holds this
    # script's output open.
    case "$app" in
        space)
            if [ -n "$(staged)" ]; then
                # A staged build carries its plugins, server and keeper.
                (cd "$root" && exec env -u SPACE_TARGET_DIR -u SPACE_RELOAD_PLUGINS SPACE_PROJECT="$root" \
                    nohup "$(exe space)") < /dev/null > "$state/space.log" 2>&1 &
            else
                (cd "$root" && exec env SPACE_TARGET_DIR="$root/target/debug" SPACE_PROJECT="$root" SPACE_RELOAD_PLUGINS=1 \
                    nohup "$(exe space)") < /dev/null > "$state/space.log" 2>&1 &
            fi ;;
        test)
            (cd "$test_dir" && exec env PATH="$fixture/bin:$PATH" FAKE_GH_STATE="$fixture/pr.json" \
                nohup "$(exe test)" --scenario changes "$fixture/w") < /dev/null > "$state/test.log" 2>&1 & ;;
    esac
    pid=$!
    echo "$pid" > "$state/$app.pid"
    # What it was started on, for status.
    cp "$(dirname "$(exe "$app")")/build.txt" "$state/$app.build" 2>/dev/null || rm -f "$state/$app.build"
    place "$app" "$pid"
}

# Move the app's window to its workspace once it shows (by its pid: the installed Space has the
# same name), without focusing it.
place() {
    local app="$1" pid="$2" id=""
    # Without AeroSpace there are no workspaces to move it to: the window stays where it opens.
    if ! aerospace list-workspaces --focused > /dev/null 2>&1; then
        sleep 2
        kill -0 "$pid" 2>/dev/null || { echo "$(name "$app"): exited at launch; see $state/$app.log" >&2; return 1; }
        echo "$(name "$app"): running (pid $pid); AeroSpace isn't, so it stays where it opened"
        return 0
    fi
    for _ in $(seq 1 120); do
        id="$(aerospace list-windows --all --format '%{window-id}|%{app-pid}' 2>/dev/null | awk -F'|' -v p="$pid" '$2 == p { print $1; exit }' || true)"
        [ -n "$id" ] && break
        kill -0 "$pid" 2>/dev/null || { echo "$(name "$app"): exited at launch; see $state/$app.log" >&2; return 1; }
        sleep 0.5
    done
    if [ -z "$id" ]; then echo "$(name "$app"): started (pid $pid), but no window after 60 s" >&2; return 1; fi
    aerospace move-node-to-workspace --window-id "$id" "$(workspace "$app")" > /dev/null 2>&1 || true
    echo "$(name "$app"): running on workspace $(workspace "$app") (pid $pid)"
    guard "$app" "$pid"
}

# Space must never take focus when it starts: an app that makes itself active pulls you to its
# workspace (AeroSpace follows macOS focus), away from whatever you were doing. Check, a moment
# after its window shows, that the focused window isn't the app's; only reads AeroSpace's state.
guard() {
    local app="$1" pid="$2" focused
    sleep 1.5
    focused="$(aerospace list-windows --focused --format '%{app-pid}' 2>/dev/null || true)"
    if [ "$focused" = "$pid" ]; then
        echo "" >&2
        echo "!!! $(name "$app") took focus when it started, and pulled you to workspace $(workspace "$app")." >&2
        echo "!!! Space must never make itself active (see the launch in crates/space-app/src/app.rs)." >&2
        echo "" >&2
        return 1
    fi
}

stop() {
    local app="$1" pid
    pid="$(pid_of "$app")"
    [ -n "$pid" ] || return 0
    pkill -a -f "$(pattern "$app")" || true
    for _ in $(seq 1 25); do [ -z "$(pid_of "$app")" ] && return 0; sleep 0.2; done
    pkill -a -9 -f "$(pattern "$app")" || true
}

update() {
    (cd "$root" && just build) || { echo "build failed: the running apps are unchanged" >&2; exit 1; }
    "$root/scripts/dev-bundle.sh" > /dev/null
    # Only SpaceTest: Space is the user's window, and moves to a new build when they choose.
    stop test
    # rm before cp: copying over the old file keeps its inode, and macOS kills the new binary at
    # launch for a stale code signature.
    rm -f "$test_dir/SpaceTest" && cp "$root/target/debug/Space" "$test_dir/SpaceTest"
    cp "$root/target/debug/Space.app/Contents/MacOS/build.txt" "$test_dir/build.txt"
    start test
}

# Move Space onto a staged build of this checkout, after which it follows the checkout's branch
# by itself. Quitting the old server stops any running turn, so it asks first if one runs.
self_host() {
    if under_keeper; then
        echo "self-host quits Space's server, and this runs under it (from an agent in Space): run it from a terminal outside Space" >&2
        exit 1
    fi
    (cd "$root" && just build) || { echo "build failed" >&2; exit 1; }
    local version dest
    version="$(git -C "$root" rev-parse --short=7 HEAD)"
    dest="$HOME/.space/builds/$version"
    [ -z "$(git -C "$root" status --porcelain)" ] || echo "note: the checkout has uncommitted edits; they're in this build" >&2
    "$root/scripts/stage.sh" "$dest" "$root" > /dev/null
    stop space
    # SIGTERM to the keeper is Quit Server: it stops the server, its agents and terminals.
    pkill -TERM -f "space-keeper --socket $HOME/.space/keeper.sock" 2>/dev/null || true
    for _ in $(seq 1 50); do pgrep -f "space-keeper --socket $HOME/.space/keeper.sock" > /dev/null || break; sleep 0.2; done
    printf '%s' "$dest/Space.app" > "$current"
    start space
    echo "Space now runs from $dest/Space.app and updates itself from $root"
}

field() { [ -f "$1" ] && sed -n "s/^$2=//p" "$1" || true; }

status() {
    local now_source built_binary
    now_source="$("$root/scripts/build-info.sh" --source)"
    built_binary="$(stat -f %m "$root/target/debug/Space" 2>/dev/null || echo none)"
    for app in space test; do
        local pid info since
        pid="$(pid_of "$app")"
        info="$state/$app.build"
        printf '%-11s' "$(name "$app")"
        if [ -z "$pid" ]; then echo "not running   → just apps"; continue; fi
        since="$(ps -o etime= -p "$pid" | tr -d ' ')"
        echo "running   workspace $(workspace "$app")   pid $pid   up $since"
        # Self-hosting, Space relaunches itself onto new builds (not through here), so its build
        # is where it runs from, not what dev-apps last started.
        if [ "$app" = space ] && [ -n "$(staged)" ]; then
            local running head
            running="$(ps -o command= -p "$pid" | sed -n "s|^$HOME/.space/builds/\([^/]*\)/.*|\1|p")"
            head="$(git -C "$root" rev-parse --short=7 HEAD)"
            printf '%11s%s\n' "" "self-hosting on ${running:-an unknown build}: switches to a new build when you choose"
            if [ "$running" = "$head" ]; then
                printf '%11s%s\n' "" "✓ latest"
            elif [ -d "$HOME/.space/builds/$head" ]; then
                printf '%11s%s\n' "" "$head is built: Relaunch or Restart from Space's notice or menu bar item"
            else
                printf '%11s%s\n' "" "$head isn't built yet: Space's server builds it and offers it"
            fi
            continue
        fi
        if [ "$pid" != "$(cat "$state/$app.pid" 2>/dev/null)" ] || [ ! -f "$info" ]; then
            printf '%11s%s\n' "" "started outside dev-apps: build unknown   → just apps-update"
            continue
        fi
        local edited=""
        [ "$(field "$info" edited)" = true ] && edited=" · edited"
        printf '%11s%s%s · built %s\n' "" "$(field "$info" commit | cut -c1-7)" "$edited" "$(field "$info" built)"
        if [ "$(field "$info" binary)" != "$built_binary" ]; then
            printf '%11s%s\n' "" "✗ stale: a newer build exists   → just apps-update"
        elif [ "$(field "$info" source)" != "$now_source" ]; then
            printf '%11s%s\n' "" "✗ the code changed since this build   → just apps-update"
        else
            printf '%11s%s\n' "" "✓ latest"
        fi
    done
}

case "${1:-status}" in
    open) start space; start test ;;
    update) update ;;
    self-host) self_host ;;
    status) status ;;
    # From an agent inside Space, quitting Space would be quitting the user's window.
    stop) if under_keeper; then echo "Space left running: it's the user's window, and this runs inside it" >&2; else stop space; fi
          stop test; echo "stopped" ;;
    log) tail -n 40 -F "$state/space.log" "$state/test.log" ;;
    *) echo "usage: dev-apps.sh open|update|self-host|status|stop|log" >&2; exit 2 ;;
esac
