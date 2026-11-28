# Terminal plugin

A Rust service plugin (`space-terminal-plugin`) that runs the shells of the terminal pane. It provides
`terminal`; the app draws the screens (`crates/space-terminal`).

- Each terminal is your login shell (`$SHELL`), started in the thread's folder, with
  `TERM=xterm-256color`, `COLORTERM=truecolor` and `TERM_PROGRAM=Space`.
- When Space keeps a folder and tmux is installed (on `$PATH`, `/opt/homebrew/bin` or
  `/usr/local/bin`), the shells live in a private tmux server (`<spaceDir>/tmux.sock`, settings in
  `<spaceDir>/tmux.conf`; your own tmux is never touched), one session per terminal, named by its id
  and tagged with its thread (`@space_thread`). The plugin's PTYs run tmux clients attached to them.
  tmux is invisible: no status line, no prefix or key bindings, no mouse handling, no alternate
  screen (the app keeps scrollback), and the shell sees no `$TMUX`. So shells outlive the plugin, and
  with it the server, the app and the keeper: a new plugin finds the sessions, attaches again and
  replays the history above each screen. Closing a terminal or deleting its thread kills its session;
  Quit Server kills the tmux server. A shell that ends leaves a dead pane until its exit status is read.
- Otherwise (tests, scenarios, no tmux) each shell runs on its own PTY and in its own session, and
  stops with the plugin.
- Output goes to the host in numbered batches; the newest 2 MB are kept, so the app can draw a
  terminal from scratch (`terminal/attach`) and pick up the live stream where the replay ends.
- A tab's title is the program in front of the shell.
- Closing a direct terminal hangs up its session and kills what's left two seconds later. The same
  happens to a thread's terminals on `thread/deleted`, and to every direct terminal when Space quits.
- `SPACE_TERMINAL_SHELL="prog args"` runs that instead of the login shell (tests, scenarios).

Tests: `cargo test -p space-terminal-plugin` (`tests/end_to_end.rs`: real shells through the host;
the tmux test is skipped when tmux isn't installed).
