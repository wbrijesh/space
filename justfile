# Space task runner (https://github.com/casey/just)

project := justfile_directory()
version := `sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1`

# Builds everything, then runs Space as target/debug/Space.app (a bundle, for notifications). When a
# plugin's sources change, the app rebuilds and restarts it (the agent once it's idle); a change to
# the app itself needs a restart (⌃C, then `just run` again). Arguments go to the app:
#   just run                      this repo as the project
#   just run ~/code/other         another project
#   just run --gallery            the component gallery
#   just run --scenario list      scripted states (stub agent); `--scenario <name>` opens one
# Run Space: the one way to run it while developing (plain `just` does this too)
run *args: build
    scripts/dev-bundle.sh > /dev/null
    SPACE_TARGET_DIR={{project}}/target/debug SPACE_PROJECT={{project}} SPACE_RELOAD_PLUGINS=1 \
        target/debug/Space.app/Contents/MacOS/Space {{args}}

# ── Local apps ─────────────────────────────────────────────────────────────────────────────
# Space (workspace 2) is the user's window: agents may be running inside it. Never start, stop,
# restart, relaunch or screenshot it; it moves to a new build only when the user picks Relaunch.
# To see your work: `just look <scenario> [script]` (screenshots from a window of its own), or
# `just apps-update` (SpaceTest, workspace 9, on the working tree). See CLAUDE.md, Local apps.

# Start whichever of Space and SpaceTest isn't running
apps:
    @scripts/dev-apps.sh open

# Never touches Space (the user chooses when it moves to a new build). A failed build changes nothing.
# Build the working tree, then restart SpaceTest on it, to check a change before committing it
apps-update:
    @scripts/dev-apps.sh update

# Move Space onto a staged build of this checkout; from then on it builds each new commit and
# offers it (Relaunch / Restart). Stops Space's server once (running turns stop)
self-host:
    @scripts/dev-apps.sh self-host

# `just look changes`, or `just look terminal my-script.txt` (devscript commands, see
# crates/space-app/src/devscript.rs). Prints the shots' paths; see scripts/look.sh.
# Screenshot the working tree's build in a window of its own (never the user's Space)
look scenario script="":
    @scripts/look.sh {{scenario}} {{script}}

# Serve the shared-thread viewer (web/share) here, with its headers, as Cloudflare would
share-site-dev:
    cd web/share && wrangler dev

# Deploy the shared-thread viewer (space.brijesh.dev/t, through the phone app's Worker; needs `wrangler login` once)
share-site:
    cd web/share && wrangler deploy

# The phone app against a local Space: `vite` on http://127.0.0.1:5173, talking to a Space run
# with SPACE_MOBILE_LOCAL=1 (phones served on 127.0.0.1, no Tailscale) and
# SPACE_MOBILE_ORIGINS=http://127.0.0.1:5173
mobile-dev:
    cd web/app && bun run dev

# Build the phone app for the current mobile protocol and assemble web/app/site (see scripts/mobile-site.sh)
mobile-site:
    scripts/mobile-site.sh

# Deploy space.brijesh.dev: the phone app, and /t passed to the share viewer (deploy that first)
mobile-deploy: mobile-site
    cd web/app && wrangler deploy

# Show whether Space and SpaceTest run, on which build, and whether it's the latest
apps-status:
    @scripts/dev-apps.sh status

# Quit Space and SpaceTest (only SpaceTest when run by an agent inside Space)
apps-stop:
    @scripts/dev-apps.sh stop

# Follow Space's and SpaceTest's logs
apps-log:
    @scripts/dev-apps.sh log

# Build the Rust workspace (app and Rust plugins) and the TypeScript plugins
build: size-check build-rust build-ts

build-rust:
    @scripts/timed.sh build-rust cargo build --workspace

# Every bundled TypeScript plugin runs from one Bun executable, next to the Rust plugins. Bun writes
# a temporary executable to the current folder (and leaves it there if the build fails), so it runs
# from target/, which `just clean` empties. Bun's own ad-hoc signature doesn't pass macOS 27.2.1's
# check (the kernel kills the executable on launch), so it's signed again here.
build-ts:
    bun install
    mkdir -p target/debug
    cd target && bun build --compile ../plugins/space-ts.ts --outfile debug/space-ts
    rm -f .*.bun-build
    codesign --force --sign - target/debug/space-ts

# Space's window benchmarks (offscreen, the real window): the quick set, or `full`, or named
# scenarios, compared with perf/baseline.json; fails past 2% more instructions (docs/performance.md)
perf *args: build
    @python3 scripts/perf.py {{args}}

# Record the current benchmark numbers as the baseline (refuses a regression unless
# `--accept-regression "why"`), and add them to perf/history.md
# What Space costs left alone: CPU time, wakeups and energy per case (idle, working, minimized,
# hidden, on another AeroSpace workspace) against the energy budgets (docs/performance.md)
perf-idle *args: build
    python3 scripts/perf_idle.py {{args}}

# Where a benchmark scenario spends its time: sampled while it runs, top functions printed
profile scenario *args:
    python3 scripts/profile.py {{scenario}} {{args}}

perf-baseline *args: build
    @python3 scripts/perf.py --save {{args}}

# Is there a newer gpui-pre / gpui-kit on crates.io than the one Space builds with? (check weekly;
# each upgrade is its own commit with its `just perf` comparison: docs/performance.md)
gpui-outdated:
    #!/usr/bin/env sh
    for c in gpui-pre gpui-kit; do
        have=$(sed -n "/^name = \"$c\"$/{n;s/version = \"\(.*\)\"/\1/p;}" Cargo.lock | head -1)
        latest=$(curl -s -A "space-dev" "https://crates.io/api/v1/crates/$c" | sed -n 's/.*"max_version":"\([^"]*\)".*/\1/p')
        if [ "$have" = "$latest" ]; then echo "$c $have (latest)"; else echo "$c $have → $latest available"; fi
    done

# How long builds have taken lately (target/perf/build-times.jsonl; `just build` prints each one)
build-times n="20":
    @tail -n {{n}} target/perf/build-times.jsonl 2>/dev/null | sed -E 's/.*"when":"([^"]*)".*"label":"([^"]*)".*"kind":"([^"]*)".*"secs":([0-9]+).*"commit":"([^"]*)".*/\1  \5  \2 \3: \4 s/' || echo "no builds recorded yet"

# Free disk space: build output, Bun's leftover temporary files, and records of removed worktrees
clean:
    cargo clean
    rm -f .*.bun-build
    git worktree prune

# Warn when the build output has grown past 40 GB (old copies pile up as settings change)
[private]
size-check:
    #!/usr/bin/env sh
    kb=$(du -sk target 2>/dev/null | cut -f1)
    if [ "${kb:-0}" -gt 41943040 ]; then echo "warning: target/ is $((kb / 1048576)) GB; run \`just clean\`" >&2; fi

# Without dev tooling (no gallery, scenarios, clock controls or scripts); plugins inside the
# app, ad-hoc signed, zipped for the cask. For shipping and judging real performance, not daily use.
# The only release build: SPACE_RELEASE=1 makes it one (space_core::build_info), versioned by
# Cargo.toml; every other build is a development build, versioned by its commit
# Release build: target/release/Space.app and Space-<version>-arm64.zip
release:
    SPACE_RELEASE=1 cargo build --release --workspace --no-default-features
    bun install
    mkdir -p target/release
    cd target && bun build --compile --minify ../plugins/space-ts.ts --outfile release/space-ts
    rm -f .*.bun-build
    codesign --force --sign - target/release/space-ts
    scripts/bundle.sh release

# Put `space` on your PATH (~/.local/bin): a launcher that runs the build Space last switched to,
# as Space ▸ Install Command Line Tool… does. `space help` says what it does
install-cli: build
    target/debug/space-cli --install

# Copy the release app to ~/Applications, where Spotlight and Launchpad find it. It has the same
# bundle id as `just run`'s app: only one of them runs at a time.
# Install the current code as ~/Applications/Space.app
install: release
    mkdir -p ~/Applications
    rm -rf ~/Applications/Space.app
    ditto target/release/Space.app ~/Applications/Space.app
    rm -rf target/release/Space.app

# Run the release app from a copy outside the repo and check every bundled plugin starts from it
release-check: release
    scripts/release-check.sh

# Publish a release: build and check it, tag it, upload the zip to a GitHub release, and update the
# cask in wbrijesh/homebrew-tools. Only when a release is meant to go out
# Publish v<version> (the workspace version) to GitHub and the Homebrew tap
publish: release-check
    scripts/publish.sh {{version}}

# Run all tests: Rust (with the space-stub-agent) and the TypeScript plugins; no model calls
test: build-ts
    cargo test --workspace
    cd plugins/claude-agent && bun test src
    cd web/app && bun test src

# While iterating: clippy and tests for the given crates only (e.g. `just check space-ui space-app`);
# run `just lint` and `just test` before committing
check +crates="space-app":
    cargo clippy {{prepend("-p ", crates)}} --all-targets -- -D warnings
    cargo test {{prepend("-p ", crates)}}

# Lint and test before every commit: point git at the tracked hooks in .githooks (once per clone)
hooks:
    git config core.hooksPath .githooks

lint:
    cargo clippy --workspace --all-targets -- -D warnings
    cargo clippy -p space-app --no-default-features --all-targets -- -D warnings
    cd plugins/claude-agent && bun run typecheck
    cd web/app && bun run typecheck

# Headless end-to-end prompt against the real agent plugin (bills your Claude subscription)
smoke prompt="Reply with exactly: pong": build
    cargo run -p space-app -- --smoke "{{prompt}}" {{project}}

# Headless end-to-end run against the scripted stub agent (free)
smoke-stub prompt="hello, permission please":
    #!/usr/bin/env sh
    set -e
    cargo build -p space-core --bin space-stub-agent -p space-app
    dir=$(mktemp -d)/stub && mkdir -p "$dir"
    printf 'id="stub"\nname="Stub Agent"\nversion="0.1.0"\nprovides=["agent"]\n[run]\ncommand="%s"\n' \
        "{{project}}/target/debug/space-stub-agent" > "$dir/space-plugin.toml"
    SPACE_PLUGIN_DIRS="$(dirname "$dir")" ./target/debug/Space --smoke "{{prompt}}" --allow {{project}}

# Regenerate the TypeScript protocol bindings (plugins/claude-agent/src/generated) from the Rust types
protocol:
    SPACE_WRITE_PROTOCOL=1 cargo test -p space-protocol typescript_bindings_are_current

# Rewrite the phone app's TypeScript types (web/app/src/generated.ts) and protocol.lock from
# crates/space-mobile; a change to what goes over the wire needs MOBILE_PROTOCOL bumped first
mobile-protocol:
    SPACE_WRITE_PROTOCOL=1 cargo test -p space-mobile
