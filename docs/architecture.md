# Space architecture

A Rust/GPUI **harness** hosts out-of-process **plugins**: an agent (claude-agent, on Claude Code) and
service plugins for alerts, saved threads, titles, traces and terminals. No guard plugin is bundled:
the agent's tool calls run unchecked unless one is installed.

```
┌──────────────────────────── space (Rust) ─────────────────────────────┐
│  space-app       GPUI UI: threads · transcript · composer · terminal  │
│  space-client    the host's methods, as calls to the server           │
└──────────────────────────────────┬────────────────────────────────────┘
                                   │ space_core::remote (JSON-RPC over a Unix socket)
┌──────────────────────────────────▼────────────────────────────────────┐
│  space-server    serves apps; outlives them                           │
│  space-core      registry · supervisor · sessions · tool pipeline     │
│  space-protocol  manifest · ACP re-exports · _space/* · service proto │
│  space-keeper    parent of the agents, so the server can restart      │
└──────┬──────────────────────────────────────────┬────────────────────┘
       │ ACP (JSON-RPC over stdio, via the keeper)│ service protocol (JSON-RPC over stdio)
┌──────▼───────────────────────┐   ┌──────────────▼──────────────────────────┐
│ plugins/claude-agent (TS,Bun)│   │ alerts · session-store · titles         │
│ Claude Agent SDK → `claude`  │   │ trajectory · terminal · share           │
└──────────────────────────────┘   └─────────────────────────────────────────┘
```

Everything a plugin adds goes through the host: agents ask the host before every tool call
(`_space/tools/preExecute`) and before spawning a command (`_space/sandbox/confine`); the host runs the
hook chain and routes seams to whichever plugin provides them. Agents and guards never talk directly.

## Decisions

| Topic | Decision | Why |
|---|---|---|
| Plugin boundary | Out-of-process, one child process per plugin | Any language, crash isolation |
| Agent protocol | [Agent Client Protocol](https://agentclientprotocol.com) (ACP) over stdio | Open standard with Rust + TS SDKs |
| Service protocol | Plain JSON-RPC 2.0 over stdio, same framing ([`space_protocol::service`]) | Guards, catalogs and settings aren't agents |
| Space-specific calls | ACP extension methods prefixed `_space/` | Extends ACP without forking it |
| Composition | Plugins declare **capabilities** (`provides`) and **hooks**; the host routes by capability | Swap a provider without touching consumers (learned from DeepSeek Harness's seams) |
| Tool pipeline | Owned by the host, run for every agent | Every agent gets the same guards for free |
| Failing guards | Fail closed: the call is **held** until the guard can decide | A broken guard never lets a call through or turns into a prompt |
| Core placement | `space-core` runs in the Space server, a process apart from the app (`space-server`); the real Space's server outlives it, everything else (scenarios, test copies, scripts) runs a private one inside the app | Quitting or relaunching the app stops no work |
| Model access | The Claude Agent SDK driving the user's `claude` CLI | Claude Code's agent loop, commands and compaction on the user's Claude subscription; no API key, nothing of the user's Claude Code setup loaded |

## Plugin manifest

Every plugin is a directory containing `space-plugin.toml`:

```toml
id = "guard"                    # unique, kebab-case
name = "Guard"
version = "0.1.0"
description = "…"
provides = ["sandbox", "context", "settings", "catalog:permission-modes"]   # or ["agent"]
hooks = [{ event = "tools/pre-execute", order = 10 }]                      # lower order runs first
required = true                 # a guard Space can't run tools without (can't be turned off)
requires = []                   # capabilities another plugin must provide (e.g. ["sandbox"])
observes = []                   # events a service plugin is told about (e.g. "turn/ended")
uses = ["read:transcript"]      # host services it may call, and read:transcript
env = []                        # variables of Space's environment it gets (claude-agent: ["SSH_AUTH_SOCK", …])

[run]
command = "${target}/space-guard"   # ${target}: the cargo profile dir Space runs from
args = []                       # relative paths resolve against the plugin directory
cwd = "plugin"                  # "plugin" or "project"

[run.env]                       # optional variables to set
```

Capabilities: `agent` (an ACP agent; provides nothing else), `sandbox` (`sandbox/confine`), `context`
(hidden prompt sections), `settings` (fields on the Settings page), `session-store` (saved threads; must
also use `read:transcript`), `session-title` (thread titles; must also use `read:transcript`),
`trajectory` (the Trajectory tab; must observe `trace`), `terminal` (shells for the terminal pane),
`share` (the title bar's share button; must also use `read:transcript`),
`catalog:<name>` (a list the UI renders, e.g.
`catalog:permission-modes` for the composer's mode menu). Hook events: `tools/pre-execute`.

`requires` names capabilities (`sandbox`, `context`, `catalog:<name>`), not plugin ids, so any provider
satisfies it. A plugin starts once a provider of each runs. With no provider, or with requirements that
lead back to itself, it isn't started and its status says why ("Needs a sandbox provider."). When a
provider is turned off, the plugins that need it stop first ("Waiting for …") and start again once it runs
(the app restarts its agent). A provider that crashes or is restarted is only gone for a moment: what needs
it keeps running (a turn isn't lost), tool calls its hooks would decide are held, and commands it would
confine fail closed; a crashed provider is started again after the restart backoff. The exit of a process
that was already replaced changes nothing. When Space quits, agents stop first, then services, each after
its dependents.

Discovery order: the bundled plugins (`<repo>/plugins/*` when developing; inside an installed
`Space.app`, `Contents/Resources/plugins/*`), then `~/.space/plugins/*`, `<project>/.space/plugins/*`.
A bundled plugin's manifest runs `${target}/<binary>`: `target/<profile>` when developing,
`Contents/Helpers` in an installed app, so one manifest works in both. Rust plugins are their own
binaries; every bundled TypeScript plugin runs from one Bun executable, `space-ts <plugin id>`
(`plugins/space-ts.ts`, compiled by `just build`). An app is "installed" when it runs from a
`….app/Contents/MacOS/` outside any `target/` folder. A project
plugin replaces a user plugin with the same `id`; neither may use the `id` of a bundled plugin (it's
refused, so it can't inherit that plugin's settings, secrets or trust). Writing one: [plugins.md](plugins.md).

**Permissions.** A plugin gets only what its manifest declares:
- the hooks it lists and the events it `observes`;
- the host services it `uses` (`host/notify`, `host/open-url`, `agent/complete`, `sessions/read`). Any other
  call is answered "not permitted" (`-32003`).
- with `read:transcript`, what the user and the agent wrote. Without it, payloads keep ids and metadata only:
  a hook listener's history keeps each user message as an item, with its text emptied.
- with `read:trace` (required to observe `trace`), everything sent to and from the model, file contents
  included.
- its own settings and secrets;
- a clean environment: `PATH`, `HOME`, `USER`, `TMPDIR`, `LANG` and `SHELL`, the variables it names in `env`,
  `[run.env]`, and `SPACE_PLUGIN_DIR`/`SPACE_PROJECT_DIR`.

Bundled plugins (`<repo>/plugins`, the app's own, or `SPACE_PLUGIN_DIRS`) are trusted. Plugins from `~/.space/plugins`
and `<project>/.space/plugins` don't start until you approve them in Settings → Plugins, which lists their
permissions in plain words. Until then they count as not installed, and the composer shows "… needs your
approval" and won't send.

Answers are saved in `plugin-grants.json` in Space's folder (the settings file's, `~/.space`), by plugin directory, with its
`id` and the permissions you answered for (a changed `id` asks again). A plugin that later asks for more asks again; one that asks for less keeps
your answer.

This governs only what a plugin can do through Space's channels. Plugins are unsandboxed programs running
as you, with your access to files and the network: one could read `~/.space` (saved threads, approvals)
directly. Approve only plugins you trust.

## Agent protocol (ACP subset)

The harness is the ACP **client**; agent plugins are ACP **agents**.

| Direction | Method | Notes |
|---|---|---|
| client → agent | `initialize` | Protocol version and capabilities; `_meta["space/steer"]: true` from agents that take steering, `_meta["space/rewind"]: true` from agents that can go back to an earlier message, `_meta["space/deleteSessions"]: true` from agents that delete what they keep of sessions when asked |
| client → agent | `session/new` | `cwd` = the thread's folder; `_meta["space/sideOf"]` = a session this one is a side chat of (below); `_meta["space/forkOf"]: { sessionId, messageId }` = a copy of that session's conversation up to just before that message (going back, below) |
| client → agent | `session/load` | Continue a saved thread's session (agents with `loadSession`), same `_meta`; what the agent replays meanwhile isn't shown (the thread already is) |
| client → agent | `session/prompt` | Image blocks (base64 bytes plus the saved file's `file://` uri; only to agents with `promptCapabilities.image`), long pastes as text `resource` blocks (`text/plain`, the saved file's `file://` uri; a `resource_link` to that file for agents without `promptCapabilities.embeddedContext`), then text (a quoted selection first, as a markdown blockquote) and `resource_link` blocks; `_meta["space/context"]` carries hidden context sections, `_meta["space/messageId"]` the message's id (a UUID) |
| client → agent | `session/cancel` (notification) | Abort the running turn |
| agent → client | `session/update` (notification) | message/thought chunks, `tool_call` (an edit's `locations` name its file; `_meta["space/subagent"]: true` when a subagent made it), `tool_call_update`, `plan` |
| agent → client | `session/request_permission` | The agent's own approval card |

Space extensions:

| Direction | Method | Payload |
|---|---|---|
| agent → client | `_space/status` (notification) | `SpaceStatus`: model, thinking level, what's available, context usage |
| client → agent | `_space/session/configure` | `{ sessionId, provider?, model?, thinkingLevel? }` → the full `SpaceStatus` |
| agent → client | `_space/tools/preExecute` | `{ sessionId, toolCallId, tool, kind, args, cwd? }` → `{ decision: allow \| deny, reason? }`, after the host's pipeline (may take as long as the call is held) |
| agent → client | `_space/sandbox/confine` | `{ sessionId, argv, cwd }` → `{ argv }` to spawn instead (unchanged without a `sandbox` provider) |
| client → agent | `_space/complete` | `{ sessionId, prompt, provider?, model? }` → `{ text }`: one short, tool-free completion by the session's model (or the one named), outside the conversation. The host forwards plugins' `agent/complete` here |
| client → agent | `_space/session/steer` | `{ sessionId, id, text, images?, texts?, attachments? }`: a message for the running turn, delivered after the current step |
| client → agent | `_space/session/unsteer` | `{ sessionId }` → `{ ids }`: take back the undelivered ones (the turn was stopped) |
| agent → client | `_space/steered` (notification) | `{ sessionId, id }`: that message reached the model; the transcript shows it there |
| client → agent | `_space/session/rewind` | `{ sessionId, messageId, restoreFiles? }` → `{ found, files, reason?, changed, skipped? }`: can the conversation go back to just before that message, and which files the agent's edits changed since; with `restoreFiles` it puts them back as they were then |
| client → agent | `_space/sessions/delete` | `{ sessions: [{ sessionId, cwd }] }` → `{ deleted }`: the threads these sessions were in were deleted; the agent deletes what it keeps of them (claude-agent: the transcript and the folder beside it, file checkpoints, session env, todos). Sent to every running agent that set `space/deleteSessions`; with none running, to the next that starts |
| agent → client | `_space/retry` (notification) | `{ sessionId, state?: { kind: offline \| retrying \| busy, attempt, reason }, discard? }`: the model request waits out a bad network (the working row says so; no `state`: it doesn't any more), or one that broke off after part of its reply streamed is sent again (`discard`: that part leaves the transcript, also when the thread loads again) |
| agent → client | `_space/trace` (notification) | `{ sessionId, events: TraceEvent[] }`: what happened around each model request (headers on change, requests with their new messages, first token, chunk times, responses with usage, retries, tool start/end); see Traces below |

`SpaceStatus` (every field but `sessionId` optional; the client merges partial updates):

```jsonc
{ "sessionId": "…", "provider": "claude-cli", "model": "claude-opus-5-5", "thinkingLevel": "medium",
  "availableModels": [{ "provider": "claude-cli", "id": "claude-opus-5-5", "name": "Claude Opus 5.5" }],
  "thinkingLevels": ["low", "medium", "high", "xhigh", "max"], "contextTokens": 18234, "contextWindow": 1000000,
  "continueIn": { "app": "Claude Code", "command": "cd … && claude --resume 4eee6f75-… --fork-session" },
  "commands": [{ "name": "btw", "description": "Talk about this thread in a side chat…", "hint": "<question>", "side": true },
               { "name": "compact", "description": "Free up context by summarizing the conversation so far" }] }
```

`continueIn` (optional) is how to carry the session on outside Space; the Trajectory page offers
it as "Continue in <app>" and copies the command. `commands` (optional) are the agent's slash
commands for the composer's `/` menu: a prompt that is exactly `/<name>` or `/<name> <arguments>`
runs the command; one marked `side` isn't sent: it opens the side chat.

**Going back** to one of your messages (✎ Edit it in place, or ↺ Rewind to it; see
[rewind.md](rewind.md)): the agent puts back the files its edits changed since
(`_space/session/rewind`; claude-agent uses Claude Code's own file checkpoints), the thread's log
gets a `Rewound` event that cuts the transcript there, and the next message goes to a new session
made with `space/forkOf`, a copy of the conversation up to the message. The old session stays as it
was, so a `RewindUndone` (⌘Z) goes back to it. A side chat whose thread went back follows the new
session (`session/load` again with the new `space/sideOf`).

A **side chat** is a session made with `_meta["space/sideOf"]` naming another session (on
`session/new`, and again on `session/load`). The agent starts it as a copy of that conversation,
lets it only read, and before each of its prompts tells it what the other session added since it
last looked. Space keeps it as a thread of its own, off the sidebar, its saved summary naming the
thread it's beside (`sideOf`).

## Service protocol

Service plugins speak [`space_protocol::service`]; the Rust SDK is `crates/space-plugin`.

The Rust types in `space-protocol` are the only definition of Space's protocol. TypeScript
plugins import bindings generated from them (`plugins/claude-agent/src/generated/protocol.ts`):
`just protocol` rewrites the file, and `cargo test` fails while it is stale. Both kinds of
plugin report `PROTOCOL_VERSION` when they start (agents in `initialize`'s
`_meta["space/protocolVersion"]`; a plain ACP agent leaves it out), and a plugin built for
another version is not started.

| Method | Direction | When |
|---|---|---|
| `plugin/initialize` | host → plugin | first, with every setting's value (and any unreadable secrets); the plugin answers with the `protocolVersion` it was built for (the SDK fills it in) and is refused on a mismatch |
| `settings/schema` | host → plugin | `provides settings`: the fields, and the Settings page each goes on |
| `settings/validate` | host → plugin | before a typed value is stored: `ok`, `invalid` (not stored) or `unverifiable` (stored only if the user saves anyway) |
| `settings/changed` | host → plugin | the user changed a setting |
| `catalog/get`, `catalog/changed` | both | a catalog's entries; the plugin says when they changed |
| `context/get` | host → plugin | hidden sections for the next prompt |
| `sandbox/confine` | host → plugin | the argv to spawn |
| `hooks/tools.preExecute` | host → plugin | before every tool call: `allow`, `deny`, `ask`, `next` or `unavailable` |
| `hooks/ready` | plugin → host | the plugin's answers may have changed: held calls run the chain again |
| `plugin/retry` | host → plugin | the user pressed a blocker's "Retry now" |
| `events/observe` | host → plugin | an event the plugin `observes`, one at a time per plugin; see below |
| `host/notify`, `host/open-url` | plugin → host | host services the plugin `uses`; the app carries them out |
| `agent/complete` | plugin → host | a host service: `_space/complete` on the agent of the given session |
| `title/generate` | host → plugin | `provides session-title`: `{ sessionId, firstMessage, projectRoot }` → `{ title }`; see below |
| `store/list`, `store/load`, `store/write`, `store/delete`, `store/data-dir` | host → plugin | `provides session-store`: saved threads; see below |
| `trace/record` | host → plugin | `observes trace` (with `read:trace`): every trace batch, `{ threadId, sessionId, events }`, in order; none is dropped |
| `share/publish`, `share/list`, `share/unpublish` | host → plugin | `provides share`: put a thread (as the app shows it) online behind a link, or say what the user must fix first (with a command that fixes it); every shared thread's link; take one down. See below |
| `trajectory/read`, `trajectory/detail`, `trajectory/stats` | host → plugin | `provides trajectory`: a page of a thread's rows (from the end, or matching a query), one row's full content, the thread's totals |
| `trajectory/changed` | plugin → host | `provides trajectory`: a thread's trajectory changed (`{ threadId, version }`); the app reads it again |
| `terminal/open`, `attach`, `list`, `close`; `input`, `resize` | host → plugin | `provides terminal`: start a shell, replay one, list them, stop one; keys and size (notifications) |
| `terminal/output`, `title`, `exited` | plugin → host | `provides terminal` (notifications): numbered output, the program in front, the end |

**Observed events** (`session/created`, `turn/started`, `turn/ended`, `tool/held`,
`permission/requested` (an approval card), `tool/result`,
`thread/titled` (generated or renamed), `thread/deleted`) come from the host's own session events. Each observing plugin has a bounded queue
(256) drained by its own task, which sends one event and waits for the answer (10 s at most) before the
next, so events arrive in order and nothing else waits: a slow plugin only drops its own newest events,
with a warning. `turn/ended`, `tool/held` and `permission/requested` say whether the user is `watching` the thread (the app tells
the host which session is on screen while Space is frontmost).

**Saved threads** go to the `session-store` provider (bundled: `plugins/session-store`, which keeps
`~/.space/threads/<thread>/` with `meta.json`, an append-only `events.jsonl`, `agent/`, the session's
own files, and `attachments/`, the images and long pastes sent in the thread (`<sha256>.txt`); `store/data-dir` names both folders).
Images are normalized before they're sent (oriented, 8-bit sRGB, at most 1568 px on the long side,
metadata stripped; JPEG, or PNG when they have transparency), written there as `<sha256>.<ext>` before
the message that refers to them, and the message event keeps only their path, type and size. `plugin/initialize` tells every plugin Space's folder (`spaceDir`; absent in tests and
scenarios, when nothing is kept). A thread is its summary (`ThreadMeta`: title, project, mode, model,
session, times) and its session events, which the store keeps without reading them. The host
saves the events of every session made for a thread (`host/saving.rs`) a moment after they happen
(250 ms), whether or not an app is running: the user's messages, finished agent messages and thoughts
(chunks merged), tool calls and results, permission and guardrail decisions, status changes and turn
starts and ends, not held calls. The app hands it the summary (when a turn ends, on a rename, pin,
mode change or Done, and on quit, which waits up to 2 s for the last writes) and the events it makes
itself (a new session, going back); a new thread's events wait for its first summary. One write at a
time per thread. Each write says where its events start (`first`), so the store skips events it already
has, and an older summary never replaces a newer one. A failed write keeps the events, is tried again
every 2 s and says so in the banner; the conversation goes on. A
thread that fails to open is read again when next opened, and nothing is sent into it meanwhile. At launch the sidebar lists
saved threads; opening one reads its events and replays them through `SessionState::apply` (a turn cut
short ends as cancelled, so no card waits). Writing in it loads its session again (`session/load`); if
that fails, it goes on in a new session (a divider says so). Marking a thread done (⇧⌘W, or
the row's archive button) stops its turn and terminals at once and saves it with `doneMs` (read from
the older `closedMs` too); the notice offers Undo (⌘Z) while the thread shown after it is. The thread
shown after it is the row below it in the sidebar, else the one above (`next_after`), as Mail does.
Several threads can be selected (`select.rs`: ⌘-click, ⇧-click for a range in the order shown, Esc
clears; kept by thread id, the thread shown unchanged): a selected row's menu and ⇧⌘W, ⇧⌘P and ⌘⌫
then act on all of them and say how many, with one notice and one Undo for Mark as Done
(`DoneUndo` holds their ids) and one confirmation for Delete. It's listed
in the Done view (⇧⌘D, the title bar's Done button or View ▸ Done Threads: it takes the sidebar's place
over the inbox as search does, and Esc, the button or ⇧⌘D goes back; whether it's shown is in
`drafts.json`), grouped by project as the inbox is, the last done first in each (a pin, `pinnedMs`, stays through marking done and
reopening). Clicking it there opens it to read: a `Thread` built from its summary with `done_ms` set,
not listed, saved (if at all) still done, and dropped when you leave it. The row's restore button, a
message sent in it, or ⌘Z reopens it (`reopen_done`) in its place in the list: on the desktop, the inbox's threads are
under their project (the nearest git repository above the thread's folder, a worktree's being its
repository's; else the folder; worked out at launch, not saved), pinned projects first in the order
pinned, then alphabetical with `~` last, and within one by when each first message went (`createdMs`).
The layout is `space_core::sidebar`. Pinned and collapsed projects are kept in settings
(`pinnedProjects`, `collapsedProjects`, and Done's own `collapsedDoneProjects`). The phone gets the same layout from
the server (`ThreadList`: the pinned threads, then the inbox and Done as project groups), keeping its
own pinned and collapsed projects, and whether it shows its Done view (the header's Done button), in localStorage; its rows show the Mac's icons, what's new being since
that phone last had the thread open (`mobile::activity`, followed from session events while the server
runs). It's deleted
(`store/delete`, observers get `thread/deleted`, the agent `_space/sessions/delete` for its sessions: its own and those it went back from) once older than Settings ▸ Threads allows, or sooner by
hand (`delete_done`: its row's menu, or ⌘⌫ while reading it, after a native confirm; no undo), its side
chat with it. Deleted while read, it's dropped as when you leave it, and the thread you came from is shown (off Back). A new thread
isn't saved or listed until its first message. Without a store, threads live in memory.
Composer drafts aren't in the store: `drafts.json` in Space's folder keeps each thread's (by id; its
pictures in `drafts/`), written within half a second of a change and on switching, sending and quitting.
Of new threads only the shown one's is kept, with its folder, and Space opens on it at the next launch. The file also names the saved thread shown (`shown`), and a launch with just a new thread shows it again once the saved threads are listed, unless the launch thread was used or left by then; until then, the launch thread being shown doesn't replace it. A reloaded session's guards start with what
the thread shows (`Session::seed_history`: its messages, and its tool calls by title), so their first
judgements have the same context as later ones.

**Searching threads.** ⇧⌘F (or 🔍 left of the new-thread button) swaps the sidebar's threads for
thread search; Settings stay at its foot. What's searched and how is `space_core::search`: the title,
the project's name, your messages (with quotes and long pastes), replies, thinking and tool call titles
and paths, side chats as their thread's; not tool output or pictures. Every word must appear somewhere
in the thread, case aside. The server searches (`host.search_threads`, and phones' `search`): each
thread's text is read from the store the first time a search needs it (writes waiting go first), kept
current from its session events, and read again when its summary was saved since
(`space-server/src/search.rs`); nothing is kept on disk. The app groups the results as the sidebar (`space_core::sidebar`), the inbox's before done ones
(done ones only with Include Done, in settings as `searchDone`), each with the line it matched in; a
result opens with its find bar showing the query. Whether search was shown, and its query, are in
`drafts.json` (`search`), so Space opens on it again. The phone has the same search behind 🔍 in its
header (results grouped by the server, its pinned projects first; shown, query and Include Done kept in
localStorage, so coming back from a result finds it still there).

**Sharing.** With a `share` provider (bundled: `plugins/share`), a thread that has started has a share
button in the title bar. A click sends the thread as the app shows it (its transcript items, title, folder
name and model) in `share/publish`; the plugin uploads it as a secret GitHub gist through the GitHub CLI,
writing the home folder as `~` and images and pastes by name, and answers a link to the viewer
(`web/share`, served at space.brijesh.dev: a static page that reads the gist in the browser). The app
copies the link and says so in its notice. Once shared, the button opens a menu: Copy Link (published
again first, so the link shows what you see; the gist and link stay the same), Open in Browser, and Stop
Sharing… (asked in the notice first). Without the GitHub CLI, signed out, or without the `gist` scope,
the plugin answers a problem with a fix (`gh auth login`), and the notice's button runs it in a terminal
tab. Deleting a thread takes its link down (`thread/deleted`).

**Thread titles.** A thread shows the first line of its first message at once. When that message is sent,
the host asks the `session-title` provider (bundled: `plugins/titles`) for a title; it answers through
`agent/complete`, with the thread's own model unless its "Model for titles" setting (Settings ▸ Threads)
picks one, and the reply
is tidied to a few words. A title replaces the first line, is saved (`ThreadMeta.titled`) and told to
observers (`thread/titled`); a failure, or no title within 15 s, keeps the first line. A name the user
gives (⌘R) is saved with `ThreadMeta.renamed`, told to observers the same way, and never replaced by a
generated title.

**Queued and steered messages.** A message sent while a turn runs waits in the app. Queued ones go out
one per turn, oldest first, as each turn ends. Steered ones (⌘⏎) go to the agent at once
(`_space/session/steer`), which hands them to the model after the current step and says so
(`_space/steered`); stopping the turn takes back what wasn't delivered (`_space/session/unsteer`) and
returns it to the composer. Agents without `space/steer` get steered messages as queued ones.

**Terminals.** The `terminal` provider (bundled: `plugins/terminal`) owns the shells; the app owns the
screens. Each terminal is a login shell in the thread's folder, kept in a private, invisible tmux
(`<spaceDir>/tmux.sock`, one session per terminal) whose client runs on the plugin's PTY, so shells
outlive plugin, server and app restarts and only Quit Server ends them (without tmux, or without a
Space folder: a shell on its own PTY that stops with the plugin). Output arrives as
numbered `terminal/output` notifications, handed to the app's `TerminalSink` on the plugin's
connection (off the UI thread) and parsed by `space-terminal`; the app only redraws terminals on
screen. The plugin keeps recent output, so `terminal/attach` can draw a terminal from scratch and the
numbering joins the replay to the live stream without gaps or repeats. When the plugin restarts, the
app attaches again to the terminals it still runs (a new plugin attaches to tmux's sessions first). A
shell that exits closes its tab; closing a thread or deleting it stops its shells.

**Traces.** Agents send `_space/trace` batches as they work. The host adds what only it knows: the
user's message (`prompt`) and the hidden context it sent (`context`, with each section's plugin) before
the prompt goes out, and the tool pipeline's verdict on each call (`guard`: mode, deciding plugin,
reason, how long it held the call). Sessions are created with their thread id, so each batch reaches
plugins as `trace/record { threadId, sessionId, events }`. Every plugin that observes `trace` has its own
unbounded queue, drained one call at a time (30 s at most each), so batches arrive in order and none is
dropped. The `trajectory` provider (bundled: `plugins/trajectory`, keeping
`~/.space/trajectory/<thread>/<session>.jsonl`) turns them into rows (SYSTEM, USER, CONTEXT, ASSISTANT,
TOOL), numbered requests and totals, answers the app's Trajectory tab (`trajectory/read` pages from the
end, `trajectory/detail`, `trajectory/stats`), says when a thread changed (`trajectory/changed`, at most
every 200 ms; the app gets `HostEvent::TrajectoryChanged`), and drops a thread's trace on
`thread/deleted`.

Catalog entries can carry a **blocker** (`ready: false`): text, links (`open-settings:<plugin>`,
`open-url:<url>`, `retry:<plugin>`, `use-mode:<entry>`, `new-session:<thread>`) and the last/next attempt times. The composer
shows it as a pill above the input (times tick live) and won't send while the thread's mode has one.

## Space on your phone

A phone reaches the Mac's server directly over Tailscale; no server of ours is in between. The
phone app (`web/app`) is a web app on the Home Screen, served from `space.brijesh.dev`; it opens
a WebSocket to `wss://<mac>.<tailnet>.ts.net`, which `tailscale serve` (set up by Settings ▸
Mobile, only Space's own entry) passes to the server on `127.0.0.1`. The server's side is
`crates/space-server/src/mobile`; the protocol is `crates/space-mobile`, apart from the app's:

- a hello that never changes, saying which mobile protocol the Mac speaks, so the app's loader
  loads the build made for it (each protocol's build is kept, under `/p/<N>/`);
- then JSON-RPC with named params: pair (a five-minute, single-use code from Settings) or sign in
  (the token pairing gave; the Mac keeps its hash), the thread list, a thread's view, and send,
  stop, unqueue, answer, pin, rename, done, model and effort, new threads, and switching the Mac
  to its new build (protocol 3; see [self-hosting.md](self-hosting.md)).

The server works a thread's view out with the app's own rules (`space_core::sections` and
`format`), and sends each change as the blocks from the first that changed (or the text a reply
grew by). TypeScript types are generated from the Rust ones, and `protocol.lock` fails the tests
when the wire changes without `MOBILE_PROTOCOL` changing.

Attachments go both ways (protocol 2). A phone uploads a picture, a long paste or a file in
chunks; the server keeps it in the thread's attachments folder exactly as the app keeps what you
attach (`crates/space-media`: pictures normalized with ImageIO, pastes as text, files under their
name), and a message carries it from there. Threads list what each message carried (sizes, a
paste's first lines); a phone fetches a picture's thumbnail (made once, about 320 px) when it's
shown and the whole of anything when it's opened, only for messages of a thread it has open.

Connections are refused unless they come from the app's page (`Origin`) and, when Tailscale says
who's connecting, from the Mac's owner. What a phone does reaches the app as it happens (thread
summaries, sessions it opened, queues), the host counts threads open on phones as watched, and
the app's idle stop leaves an agent a phone uses alone.

## The tool pipeline

`_space/tools/preExecute` runs the `tools/pre-execute` chain (lowest `order` first) with the call, the
thread's permission mode, project root and history (the user's messages and earlier calls, from the
host's own records; never tool output).

- `deny` wins: the call fails with the reason (shown as **Blocked** on the tool row).
- `ask` is remembered; after the last listener the user gets an approval card with the reasons.
- `allow` / `next` pass the call on; with no listeners the call is allowed.
- `unavailable`, an error, a timeout, or a listener that isn't running **holds** the call (fail closed).
  The agent's request stays open; the tool row shows **Paused** with the reason, the sidebar row a pause
  icon, and the alerts plugin (`tool/held`) posts a notification if you aren't watching. The whole chain runs again (with fresh
  facts, so a mode change applies) when a listener sends `hooks/ready`, a service (re)starts, the
  thread's mode changes, the user presses Retry now, or every 10 s (`HostOptions::held_recheck`).
  Stopping the turn ends the wait. A listener that crashed 3 times in 5 minutes is reported as "keeps
  crashing".
- `required` plugins can't be turned off.

## Implementation notes

- **GPUI.** `space-app` and `space-ui` use `gpui-kit` (renamed `gpui` in Cargo.toml), which re-exports
  `gpui-pre` (a crates.io snapshot of Zed's GPUI) and `gpui-component`'s widgets, with `syntect` for
  code highlighting. `vendor/gpui-base` is a patched copy of one of its crates (`[patch.crates-io]`):
  code blocks get a header row and wrap like code; see `vendor/gpui-base/SPACE_PATCH.md`.
- **Runtime bridge.** `space-core` runs on its own tokio runtime; every async method spawns onto it,
  so GPUI tasks can await them. Host events go out on a channel that a GPUI task drains in batches,
  folding each `SessionEvent` into the thread's `SessionState`.
- **Server.** The real Space connects to the shared server in `~/.space` (`server.sock`), starting
  it with its keeper (`keeper.sock`) when none runs; ⌘Q quits only the app. The keeper is the
  agents' parent and restarts the server when it exits; a new server takes over the agents and the
  sessions the last one wrote down (`server-sessions.json`), and an app whose server went away
  starts again on the new one. A thread's session events reach an app once it opened the thread
  (`Host::open_thread`), so a thread that went on without an app is read whole, then followed.
  Logs: `~/.space/logs`. `SPACE_SERVER_DIR=<dir>` runs a shared server in another folder.
- **ACP client.** `agent-client-protocol` with typed handlers for `session/update`, the `_space/*`
  notifications and `session/request_permission`; permission answers come from a spawned task, so
  the dispatch loop keeps running while the user decides.
- **Supervisor.** Plugins get piped stdio and `kill_on_drop`; stderr goes to a ring buffer and
  `HostEvent::PluginLog`. Exit 0 or a kill is `stopped`, anything else `crashed` with the last stderr
  line.
- **App shell.** One window with its own 48px title bar. Only one Space runs per bundle id (a second
  one brings the first forward and exits). Opened without a folder (Spotlight, the Dock), new threads
  start in the folder used last. Components in `space-ui` take props and callbacks;
  `space-app/src/view.rs` wires them to app state ([ui-development.md](ui-development.md)).
- **macOS text.** The Edit menu's Cut, Copy, Paste and Select All carry AppKit's own actions, which is
  what makes those keys work in native fields (the rename sheet, open panels); ⌘Z reaches them through
  a key monitor (`native_edit.rs`). Text prompts are native sheets (`text_prompt.rs`).
- **Focus.** The root tracks a focus handle, so clicking anything unfocusable clears the composer's
  focus; clickable chrome is plain divs, so clicks never leave focus rings.
- **Follow scrolling.** The transcript's `FollowScrollArea` measures after layout and before the
  scroll container's prepaint, so it decides with this frame's sizes: scrolling up stops following,
  coming back near the bottom resumes it, and growing content never stops it.
- **Settings.** `~/.space/settings.json` (`SPACE_SETTINGS` overrides), serde defaults so older files
  load, saved atomically on every change (a retention typed before there were choices goes up to the
  next one). Secrets are in the Keychain (service `dev.brijesh.space`; tests use their own). A typed
  plugin value goes through `settings/validate` before it's stored. Pages are by subject (General,
  Threads, Notifications, Plugins, Developer, About; one with nothing on it isn't listed): a plugin
  field names its page (`page`), else it's under the plugin's row on Plugins.
- **Testing.** `space-core` ships `space-stub-agent` (a scripted ACP agent) and `space-stub-guard` (a
  scripted service plugin); `crates/space-core/tests/` run the host against them. Plugins have
  end-to-end tests with the real plugin: session-store, titles, trajectory, and terminal with real
  shells.

## Repository layout

```
space/
├─ crates/
│  ├─ space-protocol/   # manifest, ACP re-exports, _space extensions, service protocol
│  ├─ space-plugin/     # SDK for Rust service plugins
│  ├─ space-core/       # discovery, supervisor, ACP + service connections, pipeline, sessions
│  ├─ space-server/     # the server: serves apps, outlives them
│  ├─ space-keeper/     # the keeper: parent of the agents
│  ├─ space-client/     # the app's side of the server
│  ├─ space-mobile/     # what phones and the server say to each other; a thread's view for phones
│  ├─ space-media/      # pictures, long pastes and files a message carries (app and server alike)
│  ├─ space-terminal/   # a terminal's screen: alacritty's parser, keys, mouse, selection
│  ├─ space-ui/         # components, tokens, gallery
│  └─ space-app/        # GPUI binary `Space`
├─ plugins/
│  ├─ claude-agent/     # TypeScript ACP agent on the Claude Agent SDK
│  ├─ alerts/           # Rust service plugin: a notification or sound when a turn ends or pauses
│  ├─ session-store/    # Rust service plugin: saved threads in ~/.space/threads
│  ├─ titles/           # Rust service plugin: thread titles from the thread's agent model
│  ├─ trajectory/       # Rust service plugin: every thread's trace, for the Trajectory tab
│  └─ terminal/         # Rust service plugin: shells (in a private tmux) for the terminal pane
├─ web/app/            # the phone app, and the Worker for space.brijesh.dev
├─ web/share/          # the shared-thread viewer (space.brijesh.dev/t)
├─ vendor/gpui-base/    # patched GPUI dependency (SPACE_PATCH.md)
├─ packaging/           # cask template, release notes
├─ scripts/             # bundle, release check, publish, notices, app icon
└─ docs/
```
