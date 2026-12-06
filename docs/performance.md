# Performance

Space is smooth because of how it's built, not because of the machine it runs on. Every frame
fits its budget on a weak machine, an idle window costs nothing, and a change that breaks either
can't be committed.

This file has the budgets, the rules that keep code inside them, and the review checklist. How
to measure is in [Measuring](#measuring); the numbers live in `perf/`.

## Budgets

Checked two ways: **instructions** (foreground instructions retired per frame or operation; they
don't depend on the machine or its load, so they gate commits) and **wall time** (on the
constrained profile, which stands in for a weak machine).

| Scenario | Budget |
|---|---|
| Idle window, nothing changing | 0 frames drawn, 0 renders |
| Window hidden, minimized or on another workspace | 0 frames drawn |
| Thread working, nothing streaming (spinner) | Only the spinner moves; no view re-renders more than ~10×/s |
| Streaming into a 500-item thread | Frame p99 ≤ 8.33 ms (120 Hz), no frame over 16.7 ms |
| Typing (composer, thread search) | Key → frame p99 ≤ 8.33 ms |
| Sending a message | Your bubble on the next frame |
| Switching to a 2,000-item thread | ≤ 50 ms to the first full frame |
| Scrolling a long thread | p99 ≤ 8.33 ms |
| Sidebar, Done, search with 2,000 threads | Cost doesn't grow with the number of threads |
| Main thread | Never blocked > 50 ms |
| Energy, idle | ≤ 0.1% of a core, ≤ 1 wakeup/s |
| Energy, thread working (spinner) | ≤ 1% of a core |

Budgets only get tighter.

## Rules

### Views and notify

GPUI draws from the root every frame, but a view wrapped in `.cached(style)` reuses its last
frame unless it (or a view inside it) was notified. Everything not behind a cached boundary
re-renders with its parent.

- **Notify the entity that changed, not the app.** State lives in the entity that owns it (a
  thread, the sidebar, the composer); a change notifies that entity. `SpaceApp` is notified only
  for app-wide changes (plugin status, update, settings).
- **Heavy regions are cached views.** Sidebar, thread, composer, right pane, settings,
  trajectory: each its own `Entity`, embedded with `.cached(StyleRefinement::default().size_full())`.
- **Never `window.refresh()`.** It re-renders every view in the window, cached or not. A listener
  redraws the view its element is in: take `window.current_view()` when it renders, call
  `cx.notify(id)` in the listener (or notify the keyed state it changed, which notifies its view).
  `refresh()` while drawing does nothing at all.
- **Enforced:** clippy refuses `Window::refresh`, `App::refresh_windows`,
  `Window::request_animation_frame` and `std::thread::sleep` in space-ui and space-app
  (`crates/space-ui/clippy.toml`). A use that's right anyway carries
  `#[allow(clippy::disallowed_methods, reason = "...")]`, which review reads.
- **Keep ancestors thin.** Notifying a view dirties every view above it, so views that hold
  others only lay them out.
- **Read only what you draw.** A view's render reads the entities it shows, nothing else: GPUI
  re-renders the views that read a notified entity.

### Motion

- **Nothing requests a frame per frame from a big view.** `window.request_animation_frame()`
  notifies the view being rendered: in a big view that's a full re-render 120 times a second.
- **Rotation runs on the GPU.** Spinners and rotating icons use `with_timed_transformation`: painted
  once, moved in the scene each frame, never re-rendered.
- **Everything else is stepped.** Dots, pulses and other repeating animations use
  `Animation::with_steps` / `repeat_synced` in a small leaf view, re-rendering only when what's
  shown changes.
- **Motion stops at rest, when the window isn't visible, and under reduced motion.**
- **Timers notify the smallest view that shows what changed,** and only while it's on screen
  (a "2 min ago" label, a stopwatch).

### Lists

- **Anything that can outgrow a screen is a `list()` or `uniform_list()`:** the transcript, the
  sidebar, Done, search results, diffs, the file tree. Only visible rows render.
- **Changing one row remeasures one row** (`ListState::remeasure_items(ix..ix + 1)`); new rows
  are spliced (`splice`).
- **Derived lists are computed when their inputs change,** not in render (the sidebar's rows from
  threads, pins and collapsed projects).

### Text

- **Long strings are `SharedString`s held by the model.** Render passes them along; it never
  copies a reply (`to_string()`, `format!`) to draw it.
- **Element ids are stable** (a thread's id, an item's id), never built from a shifting index or
  a changing value: GPUI reuses layout and text measurement by id.
- **Markdown is parsed when shown, then kept.** A reply's text view (`find::Replies`) is made when
  the transcript first builds its block (`make_replies`), not for the whole thread when it opens;
  the streaming reply's, and with find open every reply's, are made up front. They stay for the
  last few threads shown, so switching back parses nothing; only a rewind drops them.

### Main thread

- **No disk, subprocess or network work on the main thread, not even the first time.** Use
  `cx.background_spawn` and apply the result on the foreground.
- **No work in render that grows with the data:** no sorting, grouping, filtering or searching
  all threads in render.
- **Per-chunk side work is debounced** (search re-scans, draft saves).
- **Foreground tasks are short.** A long loop yields; the hang monitor reports anything over 50 ms.

## Review checklist

For every change that touches UI or the event path:

1. Who notifies whom? Does a change reach only the views that show it?
2. Is it behind a cached boundary, or does it re-render a big view?
3. Does anything animate? On the GPU or stepped, in a leaf view, stopping at rest and when hidden?
4. Is render's work proportional to what's visible, not to all the data?
5. Is any disk, subprocess or network call on the main thread?
6. Does render allocate in proportion to content (copied strings, rebuilt vectors, `format!` ids)?
7. Was it measured before and after?

## Measuring

| Command | What |
|---|---|
| `just build` | Prints how long the Rust build took (`build-rust: 11 s (incremental)`) and keeps it in `target/perf/build-times.jsonl`; warns when an incremental build passes 120 s |
| `just build-times` | The last builds' times (and the pre-commit hook's stages) |
| `just perf` | The quick set of window benchmarks (~60 s) compared with `perf/baseline.json`: per scenario the time per iteration, the frame's draw p99, foreground instructions and allocations, and the budget verdict (`perf/budgets.toml`). Fails if a scenario needs more than 2% more instructions than the baseline |
| `just perf --constrained` | The benchmarks on the efficiency cores at background priority (`taskpolicy -c background`): a weak machine's wall times against the same budgets. Not a gate (instructions don't change) |
| `just perf full` / `just perf <scenario>…` | Every scenario with more samples / just those |
| `just gpui-outdated` | Whether a newer `gpui-pre` / `gpui-kit` is out. Space stays on the latest: each upgrade is its own commit with its `just perf` comparison |
| `just perf-idle` | What Space costs left alone, per case (idle, a thread working, minimized, hidden, on another AeroSpace workspace): CPU-seconds per minute, wakeups per second and the kernel's energy estimate (`proc_pid_rusage`), against the energy budgets. About 3 minutes |
| `just profile <scenario>` | Where a benchmark scenario spends its time: it runs in Criterion's profiling mode, macOS's `sample` records it, and the main thread's top functions (own time) and Space's functions (time inside) are printed. The full sample: `target/perf/profile-<scenario>.txt` |
| `just perf-baseline` | Records the current numbers as the baseline and adds them to `perf/history.md`; refuses a regression unless `--accept-regression "why"` |

### The benchmarks

`crates/space-app/benches/space.rs` opens **Space's real window** offscreen on GPUI's benchmark
platform (`#[gpui::bench]`, Criterion), drawn through the real Metal renderer with the real text
system. Fixtures (`crates/space-app/src/bench.rs`) build threads by applying session events
directly, as the event pump does, so every run draws the same thing; there's no agent or server.
Each iteration makes one change (a streamed word, a key, a scroll step, a thread switch) and
measures the frames it asks for.

- **Instructions are the gate:** foreground instructions per iteration don't depend on load or
  heat, so a change past 2% is real. Wall times are for the budgets, on this machine.
- **In the pre-commit hook:** after lint and test, `just perf` runs for every commit that
  changes Rust code, dependencies or the gate itself (about a minute). A regression stops the
  commit; an intended one is recorded with `just perf-baseline --accept-regression "why"` and
  committed with the change.
- **Deterministic:** a scenario measures the same work every run (within about 1.5%). Anything
  timed follows the animation clock, and a scenario where that matters steps it (the stream steps
  one 120 Hz frame per iteration), never the wall clock. Nothing grows with the iteration count
  either: Criterion picks the count from timings, so it differs by machine and load. The streamed
  reply is taken away every 16 words and starts again in its place (each sample covers several
  whole replies, and the transcript never grows); scrolling passes once over its range before
  measuring, so no reply is first seen while measured; `switch_thread` shows both threads once
  first, and `open_thread` drops the kept text views each time. The gate and the baseline use the
  same settings, so they compare alike.
- **Not in the gate:** `search_type` (a key in thread search, 2,000 threads) runs in
  `just perf full`, which keeps the pre-commit gate under 90 s.
- **Not measured:** icon rasterization (GPUI's benchmark app has no asset source).
- **Invariants:** a scenario also fails if a part of the window renders that its change doesn't
  touch (`never(...)` in `space.rs`): an idle window renders nothing; a spinner frame never the
  transcript; a dot step never the transcript; a streamed word never the sidebar; a key never the transcript or the sidebar; a
  scroll never the sidebar; a key in thread search never the transcript. They count renders (`bench::renders`), so they hold on any machine.
- **Settled first:** after opening, a fixture runs its tasks, background work and frames until
  none are left, then until a 100 ms round passes with the transcript quiet (markdown parses
  land later on a slower machine), so nothing from opening is measured. Criterion runs a
  scenario's setup again for every sample, so setup is paid ~12 times: keep it to one settle.
- **Adding a scenario:** a `step_*` function in `bench.rs`, a `#[gpui::bench]` in `space.rs`, a
  budget in `perf/budgets.toml`, then `just perf-baseline`.

### Energy

Space is often on screen but not in use: in another app's shadow while an agent works, or parked
on another AeroSpace workspace. `just perf-idle` measures those cases; what keeps them cheap:

- **Out of sight, nothing moves.** A window under 5% on screen (AeroSpace parks windows of hidden
  workspaces in a screen corner, and macOS still calls them visible) pauses motion: the animation
  clock stops running (`AnimationClock::set_out_of_sight`), animations draw a still frame, the
  stream reveal shows its text at once. Minimized and hidden windows draw nothing (GPUI).
- **Inactive, 10 fps.** While another app is in front, frames wait at least 100 ms
  (`inactive_frame_interval`); input still draws at once.
- **Activity indicators step on one timer.** The dots step on `loaders::Ticker`, which redraws
  the views showing them and asks for nothing in between (an animation keeps GPUI's display link
  ticking at the display's rate). The spinner turns on the GPU while the window is active and
  steps on the same timer when it isn't. In an inactive window they step every 250 ms
  (`motion::INACTIVE_STEP`): each step redraws and presents the whole window, about 4 ms of CPU
  across the process with Metal and Core Animation, so the step rate is the cost.
- **The caret stops.** It stops blinking when the window isn't active (hidden, as in AppKit) and
  10 s after the last key or click (as GTK's does): each blink redraws the window.

Measured (M5 Pro, `just perf-idle`): idle 0.02 CPU-s/min, 1.2 wakeups/s; a working thread, shown
but inactive, 0.97 (54 wakeups/s; it was 4.5 and 311); another thread working in the sidebar 0.96;
parked, minimized or hidden 0.02 to 0.03. An active window animates at full rate (GPU spinner at
60 fps, dots 12 steps a second): the cost of being looked at.

### Known costs

- **The UI font is static.** SF Pro (`.SystemUIFont`) is a variable font: CoreText applies its
  variation deltas whenever it shapes new text (`ItemVariationStore::ValueForDeltaSet`, about 20%
  of the main thread while a reply streamed). Space embeds IBM Plex Sans instead, static faces
  in the four weights it uses, upright and italic (`theme::text::FONTS`): 13.5% fewer
  instructions streaming, 18% typing, 20% switching threads. Keep the UI font static; a new
  weight is another embedded face, not a variable font.

### In the app

What the benchmarks can't see (a real machine, real threads, real disks) the app watches itself,
in builds with GPUI's profiler (the `dev` feature: `just build` and self-hosted builds):

- **Hangs:** a thread of GPUI's watches the main thread. One piece of work over 150 ms, or a
  frame over 50 ms, is appended to `~/.space/logs/hangs.log` with what took the time (a task's
  source line, an action, a view's phase). Only the real Space logs; `SPACE_HANG_LOG=<file>`
  turns it on for a check, and the devscript `block 300` makes a hang to see it.
- **Frame overlay:** ⌥⌘F (Dev ▸ Frame Overlay) cycles GPUI's overlay: hidden, frame times,
  detailed (current, 1% and 10% lows, max, frames). Dev ▸ Reset Frame Statistics clears it.

### The build that's measured

The daily build is the dev profile, optimized (`Cargo.toml`): dependencies at `opt-level = 3`
without debug assertions, our crates at `opt-level = 2` with them. It's what `just build` makes,
what Space self-hosts, and what's measured: never measure another build. An incremental build
past 120 s is the signal to drop our UI crates to `opt-level = 1`.
