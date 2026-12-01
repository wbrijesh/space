# Self-hosting: Space building Space

Space keeps working while it changes. Quitting the app stops no work: a server holds the agents,
the threads and the terminals, and the app is a window onto it. Each commit on the branch Space
was built from is built by Space itself and offered as an update. Switching to it costs a window
relaunch, a server restart that stops nothing, or an agent restart, and you choose when. Built
and verified on 2026-11-28.

## What you see

- **⌘Q quits the app only.** Turns keep running, threads keep being saved, messages you queued
  are still sent when their turn ends, and terminals keep running. Opening Space again shows
  everything as it is now, a running turn included. Quitting doesn't ask, since nothing stops.
- **The menu bar item** is there while the server runs:
  ```
   Space a1b2c3d · Development
   Up 3 h 12 min · 2 threads working · 3 terminals
   Space e4f5a6b is ready · Restart (nothing stops)
   ──────────────────────────
   Stay Awake                ●━
   Even With Lid Closed      ━○
   ──────────────────────────
   Open Space
   Quit Server…
  ```
  - **Stay Awake** keeps the computer from sleeping on its own (a power assertion, as
    `caffeinate -i`), so agents keep working and a phone can reach it.
  - **Even With Lid Closed**, shown while Stay Awake is on, keeps it awake with the lid closed
    too: `pmset -a disablesleep 1`, which needs root. The first time, macOS asks for your
    password to add one rule to `/etc/sudoers.d/space-lid-closed` (checked by `visudo` first)
    that lets you run exactly `pmset -a disablesleep 0` and `1`; after that it switches without
    asking. It goes off with Stay Awake and with Quit Server, and comes back as it was left when
    the server starts. Delete that file to take the permission back.
  - While a build is being made it says "Building Space e4f5a6b…"; if one fails, why, with
    where its log is.
  - **Quit Server…** stops everything: agents, terminals and the app. It asks first when
    something would stop ("1 thread working will stop").
- **The version** is the short commit on a development build (`a1b2c3d`) and the release number
  on a release (`0.1.8`).
- **An update notice** in the window's bottom-right corner says the new build is ready and what
  switching costs:

  | Kind | What changed | Notice | Your work |
  |---|---|---|---|
  | **App** | The window | "Space e4f5a6b is ready. The window relaunches; nothing stops." · Relaunch | Never stops |
  | **Server** | The host, its plugins, the app↔server protocol | "…The server restarts and the window relaunches; nothing stops." · Restart | Never stops (the swap takes milliseconds) |
  | **Agent** | An agent, the keeper, the server↔agent protocol | "…Agents restart, so 2 working threads would stop." · Restart now · Restart when idle | Stops: now, or once no thread is working |

  An update is never applied by itself. × hides the notice until the update changes (a newer
  build, a failure). The menu bar item offers the same choices, and so does a phone.
- **From a phone.** The phone app shows the new build in a line at the top; tapping it opens a
  sheet saying what switching costs, with the notice's choices (Restart when idle first when
  threads are working). While the Mac switches, the line says so instead of "Can't reach", and
  the app says "Now on Space …" when it's back.
  - Away from the Mac, a new server that runs but that no phone can reach would strand you. So a
    Server or Agent switch a phone asked for is written down (`builds/phone-check.json`), and the
    new server goes back to the build before unless a phone signs in within 5 minutes. The build
    gone back from is offered again, with why (`builds/went-back.json`).
  - The phone names the build it showed, so a request sent again after the switch does nothing.
- **A broken build doesn't strand you.**
  - A commit that doesn't build is never offered.
  - A new window that doesn't come up within 25 s brings back the one before, and the notice
    says so.
  - A new server that keeps failing is replaced by the one before.

## Decisions

These were chosen by the user (2026-11-28); the reasons are kept here so they aren't reopened by
accident. The research and what changed during the work are in the working notes, not in the repo.

- **Three processes: app, server, keeper.**
  - Restarting the process that holds an agent's pipes ends the agent. The keeper is the agents'
    parent, so the server can be replaced, by an update or a crash, while they work.
  - The keeper is kept so small it rarely changes.
- **Crash and update take the same path.** A new server takes over from what's saved and what
  the keeper holds, so every update tests crash recovery, and a server crash stops no work.
- **Development mode is decided when Space is built.** Only `just release` makes a release
  build; anything else is a development build and follows the branch its checkout is on.
- **Lint and tests run in the pre-commit hook**, so an update only has to be compiled.
- **There is no protection against an agent killing Space**, since agents run commands as you.
  Recovery is cheap instead: a killed server is restarted by the keeper with nothing lost, and a
  killed keeper's threads go on from their saved sessions.
- **Agents never run inside tmux** (a terminal changes the bytes going through it, and JSON-RPC
  needs plain pipes). Only shells do.
- **You choose when to switch.** An Agent update asks "Restart now" or "Restart when idle".

## How it works

```
 Space.app ─────── the window. ⌘Q quits only this.
   │  space_core::remote: JSON-RPC over ~/.space/server.sock
 space-server ──── the host: sessions, tool pipeline, saving, queue, service plugins,
   │               updates, menu bar item
   │  space_keeper::proto over ~/.space/keeper.sock
 space-keeper ──── parent of the agents and of the server
   │  pipes
 claude-agent …

 tmux (~/.space/tmux.sock) ── every shell; the terminal plugin attaches to it
```

### App and server

- The real Space (its own settings, with a window) connects to the **shared server** in
  `~/.space`, starting the keeper, which starts the server, if none runs.
  - Scenarios, test copies, scripts and the gallery run a **private server** inside the app
    instead, which ends with it.
  - `SPACE_SERVER_DIR=<dir>` runs a shared server in another folder, for trying this out.
- `space-client` gives the app `Host`, `AgentHandle` and `Session` with `space-core`'s methods:
  - **Requests** for calls that answer.
  - **Notifications** for calls that don't (settings, cancel, permission answers, keys). The
    server handles those in arrival order.
  - **A copy of what the app reads without asking** (plugins, statuses, catalogs, the update),
    kept current by `state`.
- **A thread's session events reach an app only once it opened the thread.**
  - `Host::open_thread` returns everything so far, written or not, and puts a `ThreadOpened`
    marker into the event stream at exactly that point.
  - So a thread that went on without an app is read whole, then followed, with every event once.
- **On connect** the app gets the agents and open sessions (with their queued messages). It
  takes over a thread's session instead of loading it again.
- **When the server goes away** (an update, a crash) the app waits until it answers again and
  starts itself over (`exec`), from the new build if the server said which.

### What the server keeps

- **Thread events**, saved as they happen (250 ms) whether or not an app is open
  (`host/saving.rs`). The app sends only summaries, and a new thread's with its first message.
- **Open sessions** (`server-sessions.json`) and their **queued messages**. The server sends the
  next message when a turn ends normally.
- **The app's plugin choices** (`server-config.json`), so a server that starts without an app runs
  the same plugins.

### The keeper

It does three things:

1. **Parent.** It starts each agent as the server describes it and holds its pipes. It starts
   the server too and restarts it when it exits; after 3 failures in a minute it goes back to
   the server before.
2. **Relay with a waiting room.** It passes lines between each agent and the connected server,
   and keeps each line until the server acknowledges it. Past 64 MB it stops reading the agent,
   which then waits.
3. **Notepad.** It reads only each line's `id` and `method`, and smooths a change of server over:
   - it gives the agent ids unique for its whole life;
   - a reply to a gone server's request becomes a `_keeper/orphanReply` notification (a running
     turn's end reaches the new server);
   - a later `initialize` is answered from the agent's first answer;
   - the agent's unanswered requests (a tool call waiting for the guard chain, an approval card)
     are sent again to the next server.

### Switching servers without losing a turn

1. The keeper is told the next server.
2. The agents are marked handed over, so a connection closing here isn't a turn ending.
3. The server hangs up on the keeper. From then on the keeper holds what the agents say.
4. It waits 200 ms for lines already received.
5. It stops saving new events, finishes its writes, and exits.
6. The keeper starts the new server. It registers the sessions written down before taking over
   the agents, so a turn that ended in between is saved with its thread.

A crash takes steps 6 on: lines the old server received but hadn't saved in its last moment can
be lost.

### Updates

- **Development builds:**
  - **Watching:** the server looks at the checkout's `HEAD` every 3 s.
  - **Building:** each new commit is built in `~/.space/builds/worktree` (its own `target/`, a
    few GB), never in the checkout you work in.
  - **Staging:** `scripts/stage.sh` stages it as `~/.space/builds/<commit>/Space.app`: the app,
    every plugin, the server and the keeper, with `build.txt` (what it was built from, which
    checkout it follows) and `components.json`.
- **Release builds** ask GitHub for the latest release at start, every three hours and after a
  sleep. A newer one is downloaded, unpacked and its signature checked (`codesign --verify`;
  ad hoc for now).
- **Deciding the cost:** comparing `components.json` (from `scripts/components.sh`: git tree
  hashes of each part's folders, and the protocol version) with the running build's gives the
  kind.
- **Warming up:** before a build is offered, each of its executables is run once, so macOS's first
  look at a new executable (about a second each) doesn't slow the switch.
- **Switching:**
  - **App:** the app `exec`s the new build's executable.
  - **Server:** as in the steps above, then the app relaunches from the new build.
  - **Agent:** the server stops the agents (once idle, or now), then as Server; with a new
    keeper, everything stops and the new app starts it all again.
- **What's kept:** the builds the server and app run from (`builds/current`), the staged one and
  the one before (`builds/previous`).

### Terminals

- **Each terminal is a session on a private tmux server**, `~/.space/tmux.sock`, with Space's own
  `tmux.conf`. tmux is kept out of sight:
  - no status line, prefix key or bindings;
  - no alternate screen, so the app keeps its scrollback;
  - truecolor.
- **The terminal plugin runs a tmux client for it on its PTY.** When the plugin restarts (with
  every server restart), it attaches again: the history above the screen first (`capture-pane`),
  then tmux redraws the screen. Shells outlive the app, the server, the plugin and the keeper.
- **Titles and exit codes** come from one `list-panes` every 400 ms.
- **What ends a shell:** closing its terminal, deleting its thread, or Quit Server (which ends the
  tmux server).
- **The shell can't see Space's tmux:** `$TMUX` is unset, so a `tmux` you type inside a terminal
  is your own.
- **Fallback:** without tmux on the system, or in a private server, terminals are shells on PTYs
  as before.

### Local apps

- `just self-host` (once) stages this checkout's build, quits the old server and starts Space from
  the staged build. From then on its server builds each commit and offers it; Space switches only
  when you choose.
- `just apps-update` builds the working tree and restarts SpaceTest on it: a separate window, on a
  private server, for checking a change (before committing it, too). It never touches Space.
- Logs are in `~/.space/logs`: `keeper.log`, `server.log`, `build-<commit>.log`.

## Where it lives

| Part | Where |
|---|---|
| Keeper | `crates/space-keeper` (`daemon.rs`: relay, ids, `initialize` cache, server supervision; `client.rs`: the server's side) |
| Taking over agents | `Host::adopt_agent`, `AgentHandle::adopt_session`, `Host::expect_session`, `Host::hand_over_agents` in `crates/space-core/src/host/agents.rs` |
| Saving | `crates/space-core/src/host/saving.rs` (`save_thread_meta`, `record_event`, `open_thread`, `flush_saves`) |
| App↔server protocol | `crates/space-core/src/remote.rs` |
| Server | `crates/space-server` (`lib.rs`: serving apps, sessions, queue; `keeper_host.rs`; `menubar.rs`; `updates.rs`; `main.rs`) |
| App's side | `crates/space-client`; `crates/space-app/src/update.rs` (notice, relaunch), `persist.rs` (taking over live sessions), `queue.rs` |
| Build mode and version | `crates/space-core/src/build_info.rs`, `scripts/build-info.sh` |
| Staging | `scripts/stage.sh`, `scripts/components.sh`, `scripts/bundle.sh` (releases) |
| Terminals | `plugins/terminal` |
| Local apps | `scripts/dev-apps.sh` (`self-host`), `.githooks/pre-commit` |
| Tests | `crates/space-core/tests/keeper.rs` (takeover, handover), `crates/space-client/tests/remote.rs` (a turn outliving its app), `plugins/session-store/tests/store.rs` (saving, opening mid-turn) |

## Not done yet

- **Checking a new window with the lid closed:** an App update a phone asks for relaunches the
  window as from the notice; whether it comes up on a Mac with its lid closed (no display) is
  untried. If it doesn't, the window before comes back after 25 s.

- **Notifications while no app is open:** the server isn't an app bundle, so it can't post
  notifications; they're posted by the app.
- **Bundling tmux.** Space uses the tmux it finds on the system.
- **Terminals of threads never saved** (a new thread left without a message) stay in tmux until
  Quit Server.
- **Mouse reporting** inside terminals (vim's `mouse=a`) is off.
- **Release signatures** are ad hoc: they show a download is intact, not who made it.
