# Working on Space

## Commits

- **One commit per task.** When a task the user gave you is done (built, `just lint` and
  `just test` pass, checked in the app when it's visible), commit it yourself. Don't ask first.
  Commit only that task's changes: if the tree holds other work, stage just this task's files
  and hunks.
- **Changes to a task's work amend its commit.** When the user asks to change how a committed
  task was done (a fix, a tweak, a different look), `git commit --amend` that task's commit
  instead of adding a new one, and update its message if what it says changed. If other commits
  came after it, fold the change into the right commit (`git commit --fixup <sha>`, then
  `git -c sequence.editor=: rebase -i --autosquash <sha>~1`). A new, separate task gets a new
  commit.
- **Never push** unless the user asks.
- **The pre-commit hook** (`.githooks/pre-commit`, enabled by `just hooks`) runs `just lint`
  and `just test`. Never skip it with `--no-verify`: fix what fails.
- **Message style** (follow `git log`): a short subject, `Area: what changed` or a plain
  sentence (`Right pane: Files and Terminal modes`, `Ride out a bad network: wait, retry,
  resume`), no trailing period; then a body in plain prose saying what changed and why, wrapped
  at ~72 columns; then the `Co-Authored-By:` line. Release commits are just `Space 0.1.x`.

## Local apps

`just apps` starts Space (workspace 2) and SpaceTest (workspace 9), detached. Space is the user's
window (you may be running inside it); SpaceTest and scripted windows are yours to check work in.

- **Check a change before committing it**, in a window of your own:
  - **Screenshots:** `just look <scenario> [script]` builds the working tree, opens the scenario
    (`just run --scenario list`) in a new window, replays the script (commands in
    `crates/space-app/src/devscript.rs`: `key cmd-b`, `click x y`, `shot name`, `shotnow name`
    mid-animation, `quit`), and prints the shots' paths. Read them to check what you changed.
  - **Trying it by hand / leaving it up for the user:** `just apps-update` restarts SpaceTest on
    the working tree (`just apps-status` says which build it's on).

  Both run on a private server inside their own process. Don't set `SPACE_SERVER_DIR` for them:
  that sends them to a shared server, without the stub agent (the real one runs instead).
- **Never touch Space's window**: don't start, stop, restart, relaunch or screenshot it
  (`screencapture`, window ids from AeroSpace), and don't click its update notice. It's on another
  build, and moving it to a new one is the user's decision. `dev-apps.sh` won't stop it or
  self-host from inside it.

Space builds itself: once it runs from a staged build (`just self-host`, done once), its server
builds each new commit on the checkout's branch in `~/.space/builds/worktree` and offers it (a
notice and the menu bar item: Relaunch, Restart, or Restart now / when idle). It never switches by
itself: the user chooses when. Never kill its server or keeper (`~/.space/*.sock`), and test
servers only in scratch folders (`SPACE_SERVER_DIR=<dir>`).

## Performance

Space must be smooth on a weak machine and cost nothing when idle: read
[docs/performance.md](docs/performance.md) before touching UI or the event path. In short:

- **Notify the entity that changed, never `SpaceApp` for a thread's change.** Heavy regions
  (sidebar, thread, composer, pane) are their own entities behind `.cached(...)`.
- **No per-frame frame requests from a big view.** Spinners rotate on the GPU
  (`with_timed_transformation`); other repeating motion is stepped, in a leaf view, and stops at
  rest and when the window isn't visible.
- **Anything that can outgrow a screen is a `list()` / `uniform_list()`.** Derived lists (sidebar
  rows) are computed on change, not in render.
- **No disk, subprocess or network work on the main thread,** and nothing in render that grows
  with the data. Long text is a `SharedString` held by the model, never copied per frame.
- **Measure before and after** any change to UI or the event path, and say the result in the
  commit message (docs/performance.md, Measuring). The pre-commit hook runs `just perf` and stops
  a commit needing 2% more instructions, or re-rendering a part of the window it doesn't touch;
  an intended cost goes through `just perf-baseline --accept-regression "why"`.
- **Energy:** after touching animation, timers or window visibility, run `just perf-idle` (idle,
  working, minimized, hidden, on another AeroSpace workspace). Nothing moves out of sight.
- **Never `window.refresh()`** (clippy refuses it, with `request_animation_frame`,
  `refresh_windows` and `thread::sleep`): notify the view that changed. `just profile <scenario>`
  shows where a scenario's time goes.

## Disk use

Build output grows fast here (GPUI is a large dependency graph), so:

- **One way to build:** `just build`, `just test`, `just lint` (or `just check` while iterating).
  No ad-hoc `cargo build -p … --features …` or `--target`: each new combination compiles another
  full copy of the affected crates next to the old ones.
- **Worktrees only when parallel work needs them.** Each has its own `target/` (several GB).
  Remove it (`git worktree remove`, then `git branch -d` once merged) as soon as its work lands.
  Don't run subagents in isolated worktrees by default.
- **Test copies of the app:** reuse one copy (it's ~190 MB); clean scratch folders when a task
  ends.
- **Release builds only from the main checkout**; `just install` removes the built bundle.
- **When `just build` warns** that `target/` is past 40 GB, run `just clean`.
