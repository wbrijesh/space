# Space

A native macOS app for working with coding agents. A Rust/[GPUI](https://gpui.rs) harness runs
everything else as out-of-process plugins: the agent (Claude Code, over the
[Agent Client Protocol](https://agentclientprotocol.com)), saved threads, titles, traces, terminals
and shared threads. Agents keep working when the window closes, and you can follow and direct them
from your phone over Tailscale. How it fits together: [docs/architecture.md](docs/architecture.md).

## Install

Install:

```
brew install --cask wbrijesh/tools/space
```

Update:

```
brew update && brew upgrade --cask wbrijesh/tools/space
```

Apple Silicon, macOS 13 or later. Space runs Claude Code on your Claude subscription: install the
Claude CLI (`brew install --cask claude-code`) and run `claude` once to sign in.

## Developing

Needs Xcode with its Metal toolchain, Rust stable, [Bun](https://bun.sh),
[`just`](https://github.com/casey/just) and the `claude` CLI signed in.

```
just run     # build everything and start Space
just test    # all tests (a scripted stub agent: no model calls)
just lint    # clippy and the TypeScript type checks
just hooks   # once per clone: lint and test before every commit
```

## Documentation

- [CLAUDE.md](CLAUDE.md): how agents work on this repo (commits, local apps, disk use)
- [docs](docs)
  - [architecture.md](docs/architecture.md): how it fits together (plugins, protocols, server, phone)
  - [plugins.md](docs/plugins.md): writing a plugin
  - [rewind.md](docs/rewind.md): going back to an earlier message, its design and why
  - [self-hosting.md](docs/self-hosting.md): Space building Space (the server, keeper and updates)
  - [ui-development.md](docs/ui-development.md): working on the UI (tokens, previews, scenarios, scripts)
- [plugins](plugins)
  - [claude-agent](plugins/claude-agent/README.md): the agent, Claude Code over ACP
  - [alerts](plugins/alerts/README.md): notifications and sounds
  - [session-store](plugins/session-store/README.md): saved threads in `~/.space/threads`
  - [titles](plugins/titles/README.md): thread titles from the agent's model
  - [trajectory](plugins/trajectory/README.md): every model request and tool call of a thread
  - [terminal](plugins/terminal/README.md): shells for the terminal pane, in a private tmux
  - [share](plugins/share/README.md): sharing a thread by link
- [web](web)
  - [app](web/app/README.md): Space on your phone (the app, its builds and the domain)
  - [share](web/share/README.md): the shared-thread viewer (`space.brijesh.dev/t`)
- [vendor/gpui-base/SPACE_PATCH.md](vendor/gpui-base/SPACE_PATCH.md): Space's patches to a vendored GPUI dependency
