//! `space-terminal-plugin`: runs shells on PTYs for the app's terminal pane.
//!
//! Each terminal is a login shell (`$SHELL`) started in the thread's project folder. When Space
//! keeps a folder (`space_dir`) and tmux is installed, the shells live in a private, invisible
//! tmux server (`<spaceDir>/tmux.sock`, one session per terminal) and the plugin's PTYs run tmux
//! clients attached to them, so shells outlive the plugin (and the server, app and keeper): a new
//! plugin finds the sessions and attaches again. Only closing a terminal, deleting its thread or
//! Quit Server (`space-server` kills that tmux server) ends them. Otherwise (tests, scenarios,
//! no tmux) each shell runs on its own PTY, in its own session, and stops with the plugin.
//!
//! Output is read on a thread and sent to the host in batches (every 4 ms or 64 KB), numbered in
//! order; the newest few MB are kept so the app can draw a terminal from scratch
//! (`terminal/attach`). The program in front is the tab's title (`tcgetpgrp`, or tmux's
//! `pane_current_command`). Closing a direct terminal hangs up its session and, two seconds later,
//! kills whatever is left.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsStr;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use space_plugin::protocol::service::*;
use space_plugin::protocol::terminal::*;
use space_plugin::{Host, Plugin, RpcError};

/// Output is sent at least this often while it flows...
const FLUSH_EVERY: Duration = Duration::from_millis(4);
/// ...or as soon as this much is waiting.
const MAX_BATCH: usize = 64 * 1024;
/// The newest output kept per terminal for `terminal/attach`.
const REPLAY_MAX: usize = 2 * 1024 * 1024;
/// How often the program in front is checked (for titles).
const TITLE_EVERY: Duration = Duration::from_millis(400);
/// After hanging up a terminal, what's left is killed this much later.
const KILL_AFTER: Duration = Duration::from_secs(2);
/// Runs this instead of the login shell (tests and scenarios): a program and its arguments,
/// separated by spaces.
const SHELL_ENV: &str = "SPACE_TERMINAL_SHELL";
/// Where tmux is looked for besides `$PATH` (apps started from the Dock get a bare one).
const TMUX_PATHS: [&str; 2] = ["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux"];
/// tmux as an invisible multiplexer: no status line, no prefix or bindings (every key goes to the
/// shell), no mouse handling (the app selects and scrolls), the screen drawn on the main screen
/// so the app keeps scrollback, and a dead shell kept until its exit status is read.
const TMUX_CONF: &str = "\
set -s escape-time 0
set -s exit-empty on
set -s focus-events on
set -s set-clipboard on
set -s default-terminal xterm-256color
set -as terminal-features ',xterm-256color:RGB'
set -as terminal-overrides ',xterm-256color:smcup@:rmcup@'
set -g status off
set -g prefix None
set -g prefix2 None
set -g mouse off
set -g history-limit 50000
set -g allow-passthrough on
set -g window-size latest
set -g aggressive-resize on
set -g destroy-unattached off
set -g visual-bell off
set -g bell-action any
set -g remain-on-exit on
set -g remain-on-exit-format ''
unbind -a -T prefix
unbind -a -T root
unbind -a -T copy-mode
unbind -a -T copy-mode-vi
";

/// The private tmux server the shells live in.
struct Tmux {
    bin: PathBuf,
    sock: PathBuf,
    conf: PathBuf,
}

impl Tmux {
    /// tmux for `space_dir`, if it's installed and the socket path fits (104 bytes on macOS).
    fn find(space_dir: &Path) -> Option<Tmux> {
        let sock = space_dir.join("tmux.sock");
        if sock.as_os_str().len() >= 100 {
            return None;
        }
        Some(Tmux { bin: find_tmux()?, sock, conf: space_dir.join("tmux.conf") })
    }

    fn args(&self) -> Vec<String> {
        ["-u", "-S", &self.sock.display().to_string(), "-f", &self.conf.display().to_string()].map(String::from).to_vec()
    }

    /// Run a tmux command; its output when it worked.
    fn run<S: AsRef<OsStr>>(&self, args: &[S]) -> Option<String> {
        let mut cmd = Command::new(&self.bin);
        cmd.args(self.args()).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        clean_env(|k| {
            cmd.env_remove(k);
        });
        let out = cmd.output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// A client attached to `id`, to run on a PTY.
    fn client(&self, id: &str) -> CommandBuilder {
        let mut cmd = CommandBuilder::new(&self.bin);
        cmd.args(self.args());
        cmd.args(["attach-session", "-t", &format!("={id}")]);
        clean_env(|k| cmd.env_remove(k));
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd
    }
}

/// tmux on `$PATH` or where Homebrew puts it.
fn find_tmux() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).map(|d| d.join("tmux")).chain(TMUX_PATHS.map(PathBuf::from)).find(|p| p.is_file())
}

/// Space's own variables stay out of the shells.
fn clean_env(mut remove: impl FnMut(&OsStr)) {
    for (k, _) in std::env::vars_os() {
        if k.to_str().is_some_and(|k| k.starts_with("SPACE_")) {
            remove(&k);
        }
    }
}

struct Terminal {
    thread_id: String,
    title: String,
    master: Box<dyn MasterPty + Send>,
    /// To the writer thread.
    input: mpsc::Sender<Vec<u8>>,
    /// The shell's pid, which is also its session and process group (in tmux: the client's).
    pid: Option<i32>,
    /// tmux: the shell's exit status, read from its dead pane.
    status: Option<i32>,
    replay: VecDeque<u8>,
    seq: u64,
    /// `Some` once the shell ended (with its exit code when known).
    exited: Option<Option<i32>>,
}

#[derive(Default)]
struct State {
    terminals: Mutex<HashMap<String, Terminal>>,
    host: OnceLock<Host>,
    next: AtomicU64,
    /// Overrides the login shell (tests).
    shell: OnceLock<Vec<String>>,
    /// Where the shells live, when they outlive the plugin.
    tmux: OnceLock<Option<Tmux>>,
}

impl State {
    fn tmux(&self) -> Option<&Tmux> {
        self.tmux.get().and_then(Option::as_ref)
    }

    /// The shell to run (its argv; `None`: the login shell) and its name.
    fn shell(&self) -> (Option<Vec<String>>, String) {
        let custom = self.shell.get().cloned().or_else(|| {
            std::env::var(SHELL_ENV).ok().map(|s| s.split_whitespace().map(String::from).collect::<Vec<_>>()).filter(|v| !v.is_empty())
        });
        match custom {
            Some(argv) => {
                let name = base_name(&argv[0]);
                (Some(argv), name)
            }
            None => (None, base_name(&CommandBuilder::new_default_prog().get_shell())),
        }
    }

    fn command(&self, cwd: &Path) -> (CommandBuilder, String) {
        let (custom, name) = self.shell();
        let mut cmd = match custom {
            Some(argv) => {
                let mut cmd = CommandBuilder::new(&argv[0]);
                cmd.args(&argv[1..]);
                cmd
            }
            // The user's login shell ($SHELL, else the password database), as a login shell.
            None => CommandBuilder::new_default_prog(),
        };
        cmd.cwd(cwd);
        clean_env(|k| cmd.env_remove(k));
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        cmd.env("TERM_PROGRAM", "Space");
        cmd.env("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION"));
        (cmd, name)
    }

    fn open(self: &Arc<Self>, open: TerminalOpen) -> Result<TerminalOpened, String> {
        let size = PtySize { rows: open.rows.max(2), cols: open.cols.max(2), pixel_width: 0, pixel_height: 0 };
        let cwd = Path::new(&open.cwd);
        let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
        let cwd = if cwd.is_dir() { cwd } else { Path::new(&home) };
        let id = self.new_id();
        let (cmd, title) = match self.tmux() {
            Some(tmux) => {
                // A session running the shell, then a client on our PTY. The shell doesn't see
                // tmux: no $TMUX (a tmux the user runs there is their own), Space's TERM_PROGRAM.
                let (custom, title) = self.shell();
                let shell = custom.unwrap_or_else(|| vec![CommandBuilder::new_default_prog().get_shell(), "-l".into()]);
                let version = format!("TERM_PROGRAM_VERSION={}", env!("CARGO_PKG_VERSION"));
                let mut args: Vec<String> = ["new-session", "-d", "-s", &id, "-x", &size.cols.to_string(), "-y", &size.rows.to_string()]
                    .map(String::from)
                    .to_vec();
                args.extend(["-c".into(), cwd.display().to_string(), "--".into()]);
                args.extend(["/usr/bin/env", "-u", "TMUX", "-u", "TMUX_PANE", "TERM_PROGRAM=Space", &version, "COLORTERM=truecolor"].map(String::from));
                args.extend(shell);
                args.extend([";", "set-option", "-t", &format!("={id}:"), "@space_thread", &open.thread_id].map(String::from));
                tmux.run(&args).ok_or("couldn't start the shell in tmux")?;
                (tmux.client(&id), title)
            }
            None => self.command(cwd),
        };
        self.start(id.clone(), open.thread_id, size, cmd, title.clone(), VecDeque::new())?;
        Ok(TerminalOpened { terminal_id: id, title })
    }

    /// Ids sort in the order terminals were opened and stay unique across plugin runs (they
    /// name tmux sessions).
    fn new_id(&self) -> String {
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let salt = (std::process::id() as u64).wrapping_mul(0x9e37_79b9).wrapping_add(n) & 0xffff;
        format!("term-{ms:011x}{salt:04x}")
    }

    /// Run `cmd` on a new PTY as terminal `id`.
    fn start(self: &Arc<Self>, id: String, thread_id: String, size: PtySize, cmd: CommandBuilder, title: String, replay: VecDeque<u8>) -> Result<(), String> {
        let pair = native_pty_system().openpty(size).map_err(|e| format!("couldn't open a terminal: {e}"))?;
        let mut child = pair.slave.spawn_command(cmd).map_err(|e| format!("couldn't start the shell: {e}"))?;
        drop(pair.slave);
        let pid = child.process_id().map(|p| p as i32);
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;

        // Writer: input in order, off the connection's reader (a busy shell may not read).
        let (input, keys) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            while let Ok(bytes) = keys.recv() {
                if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
        });
        // Reader: raw chunks to the batcher.
        let (chunks_tx, chunks) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            let mut buf = vec![0u8; 16 * 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if chunks_tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        // Batcher: numbered batches to the host; then, once the PTY is closed, the exit code.
        let (state, bid) = (self.clone(), id.clone());
        thread::spawn(move || {
            while let Ok(first) = chunks.recv() {
                let mut batch = first;
                let started = Instant::now();
                while batch.len() < MAX_BATCH {
                    let left = FLUSH_EVERY.saturating_sub(started.elapsed());
                    match chunks.recv_timeout(left) {
                        Ok(more) => batch.extend_from_slice(&more),
                        Err(_) => break,
                    }
                }
                state.push_output(&bid, batch);
            }
            let code = child.wait().ok().map(|s| s.exit_code() as i32);
            state.exited(&bid, code);
        });

        self.terminals.lock().unwrap().insert(
            id,
            Terminal { thread_id, title, master: pair.master, input, pid, status: None, replay, seq: 0, exited: None },
        );
        Ok(())
    }

    /// Attach again to the shells a previous plugin left in tmux, each with the history above
    /// its screen (the client then draws the screen).
    fn adopt(self: &Arc<Self>) {
        let Some(tmux) = self.tmux() else { return };
        let Some(sessions) = tmux.run(&["list-sessions", "-F", "#{session_name}\t#{@space_thread}\t#{window_width}\t#{window_height}\t#{pane_current_command}\t#{history_size}"]) else {
            return;
        };
        // An older plugin's settings may be loaded: bring them up to date.
        tmux.run(&[OsStr::new("source-file"), tmux.conf.as_os_str()]);
        for line in sessions.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let [id, thread, cols, rows, program, history] = f[..] else { continue };
            if !id.starts_with("term-") || self.terminals.lock().unwrap().contains_key(id) {
                continue;
            }
            let history = if history == "0" {
                String::new()
            } else {
                tmux.run(&["capture-pane", "-p", "-e", "-J", "-S", "-", "-E", "-1", "-t", &format!("={id}:")]).unwrap_or_default()
            };
            let history = history.trim_end_matches('\n');
            let replay: VecDeque<u8> =
                if history.is_empty() { VecDeque::new() } else { format!("{}\r\n", history.replace('\n', "\r\n")).into_bytes().into() };
            let size = PtySize { rows: rows.parse().unwrap_or(24), cols: cols.parse().unwrap_or(80), pixel_width: 0, pixel_height: 0 };
            let title = if program.is_empty() { self.shell().1 } else { program.to_string() };
            let _ = self.start(id.to_string(), thread.to_string(), size, tmux.client(id), title, replay);
        }
    }

    /// Keep a batch for replays and send it (under the lock, so an attach sees all of it or
    /// none of it).
    fn push_output(&self, id: &str, data: Vec<u8>) {
        let mut terminals = self.terminals.lock().unwrap();
        let Some(t) = terminals.get_mut(id) else { return };
        t.seq += 1;
        t.replay.extend(&data);
        if t.replay.len() > REPLAY_MAX {
            // Drop the oldest, up to a line end so the replay starts at a line.
            let mut cut = t.replay.len() - REPLAY_MAX;
            while cut < t.replay.len() && t.replay[cut - 1] != b'\n' {
                cut += 1;
            }
            t.replay.drain(..cut);
        }
        if let Some(host) = self.host.get() {
            host.terminal_output(id, t.seq, data);
        }
    }

    fn exited(&self, id: &str, code: Option<i32>) {
        let tmux = self.tmux().is_some();
        let mut terminals = self.terminals.lock().unwrap();
        let Some(t) = terminals.get_mut(id) else { return };
        // In tmux the client ended, not the shell: its status comes from the dead pane.
        let code = if tmux { t.status } else { code };
        t.exited = Some(code);
        if let Some(host) = self.host.get() {
            host.terminal_exited(id, code);
        }
    }

    /// Tabs follow the program in front of each shell.
    fn update_titles(&self) {
        if let Some(tmux) = self.tmux() {
            return self.update_tmux(tmux);
        }
        let mut terminals = self.terminals.lock().unwrap();
        for (id, t) in terminals.iter_mut().filter(|(_, t)| t.exited.is_none()) {
            let Some(name) = t.master.process_group_leader().and_then(process_name) else { continue };
            if name != t.title {
                t.title = name;
                if let Some(host) = self.host.get() {
                    host.terminal_title(id, &t.title);
                }
            }
        }
    }

    /// tmux: titles from each pane's program, in one call; a shell that ended leaves a dead pane,
    /// whose status is kept before its session is closed (which ends the client and so the
    /// terminal).
    fn update_tmux(&self, tmux: &Tmux) {
        if self.terminals.lock().unwrap().values().all(|t| t.exited.is_some()) {
            return;
        }
        let Some(panes) = tmux.run(&["list-panes", "-a", "-F", "#{session_name}\t#{pane_dead}\t#{pane_dead_status}\t#{pane_current_command}"]) else {
            return;
        };
        let mut dead = Vec::new();
        {
            let mut terminals = self.terminals.lock().unwrap();
            for line in panes.lines() {
                let f: Vec<&str> = line.split('\t').collect();
                let [id, is_dead, status, program] = f[..] else { continue };
                let Some(t) = terminals.get_mut(id).filter(|t| t.exited.is_none()) else { continue };
                if is_dead == "1" {
                    t.status = status.parse().ok();
                    dead.push(id.to_string());
                } else if !program.is_empty() && program != t.title {
                    t.title = program.to_string();
                    if let Some(host) = self.host.get() {
                        host.terminal_title(id, &t.title);
                    }
                }
            }
        }
        for id in dead {
            tmux.run(&["kill-session", "-t", &format!("={id}")]);
        }
    }

    fn close(&self, id: &str) -> bool {
        let Some(t) = self.terminals.lock().unwrap().remove(id) else { return false };
        self.end(t, id);
        true
    }

    /// End a terminal's shell: its tmux session, or its own session on the PTY.
    fn end(&self, t: Terminal, id: &str) {
        match self.tmux() {
            Some(tmux) => {
                tmux.run(&["kill-session", "-t", &format!("={id}")]);
            }
            None => hang_up(t),
        }
    }

    /// The host went away. In tmux the shells stay for the next plugin and only our clients
    /// go (closing their PTYs); otherwise every shell is stopped now.
    fn shut_down(&self) {
        let gone: Vec<Terminal> = self.terminals.lock().unwrap().drain().map(|(_, t)| t).collect();
        if self.tmux().is_some() {
            // A killed client just detaches. Its PTY isn't closed by us: portable-pty's writer
            // types a newline and ^D on drop, which would reach the shell.
            for pid in gone.iter().filter_map(|t| t.pid).filter(|p| *p > 1) {
                unsafe { libc::kill(pid, libc::SIGKILL) };
            }
            std::mem::forget(gone);
            return;
        }
        let groups: Vec<i32> =
            gone.iter().flat_map(|t| [t.pid, t.master.process_group_leader()]).flatten().filter(|p| *p > 1).collect();
        for g in &groups {
            unsafe { libc::kill(-g, libc::SIGHUP) };
        }
        drop(gone);
        thread::sleep(Duration::from_millis(300));
        for g in &groups {
            unsafe { libc::kill(-g, libc::SIGKILL) };
        }
    }

    fn close_all(&self, thread: Option<&str>) {
        let gone: Vec<(String, Terminal)> = {
            let mut terminals = self.terminals.lock().unwrap();
            let ids: Vec<String> =
                terminals.iter().filter(|(_, t)| thread.is_none_or(|th| t.thread_id == th)).map(|(id, _)| id.clone()).collect();
            ids.into_iter().filter_map(|id| terminals.remove(&id).map(|t| (id, t))).collect()
        };
        for (id, t) in gone {
            self.end(t, &id);
        }
    }
}

/// Hang up a terminal's session (the shell, its jobs, the program in front), then kill what's
/// left after [`KILL_AFTER`].
fn hang_up(t: Terminal) {
    let groups: Vec<i32> = [t.pid, t.master.process_group_leader()].into_iter().flatten().filter(|p| *p > 1).collect();
    for g in &groups {
        // SAFETY: plain syscalls on process groups we started.
        unsafe { libc::kill(-g, libc::SIGHUP) };
    }
    // Closing the PTY hangs up whatever else is attached to it.
    drop(t.master);
    drop(t.input);
    thread::spawn(move || {
        thread::sleep(KILL_AFTER);
        for g in groups {
            unsafe { libc::kill(-g, libc::SIGKILL) };
        }
    });
}

fn base_name(path: &str) -> String {
    Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or(path).trim_start_matches('-').to_string()
}

/// A process's executable name.
#[cfg(target_os = "macos")]
fn process_name(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as large as the call allows.
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| base_name(&String::from_utf8_lossy(&buf[..n as usize])))
}

#[cfg(not(target_os = "macos"))]
fn process_name(pid: i32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|s| s.trim().to_string())
}

/// The SDK wants `Plugin` on a plain value.
#[derive(Default, Clone)]
struct Plugged(Arc<State>);

impl Plugin for Plugged {
    async fn initialize(&self, init: Initialize, host: Host) -> Result<Initialized, RpcError> {
        let _ = self.0.host.set(host);
        let tmux = init.space_dir.as_deref().map(Path::new).and_then(Tmux::find);
        if let Some(tmux) = &tmux {
            let _ = std::fs::write(&tmux.conf, TMUX_CONF);
        }
        let _ = self.0.tmux.set(tmux);
        let state = self.0.clone();
        let _ = tokio::task::spawn_blocking(move || state.adopt()).await;
        let state = Arc::downgrade(&self.0);
        thread::spawn(move || {
            while let Some(state) = state.upgrade() {
                state.update_titles();
                drop(state);
                thread::sleep(TITLE_EVERY);
            }
        });
        Ok(Initialized::default())
    }

    async fn observe(&self, event: Observed) {
        if let Observed::ThreadDeleted { thread_id } = event {
            self.0.close_all(Some(&thread_id));
        }
    }

    async fn terminal_open(&self, open: TerminalOpen) -> Result<TerminalOpened, RpcError> {
        let state = self.0.clone();
        tokio::task::spawn_blocking(move || state.open(open)).await.map_err(|e| RpcError::internal(e.to_string()))?.map_err(RpcError::internal)
    }

    fn terminal_input(&self, input: TerminalInput) {
        if let Some(t) = self.0.terminals.lock().unwrap().get(&input.terminal_id) {
            let _ = t.input.send(input.data.0);
        }
    }

    fn terminal_resize(&self, resize: TerminalResize) {
        if let Some(t) = self.0.terminals.lock().unwrap().get(&resize.terminal_id) {
            let size = PtySize { rows: resize.rows.max(2), cols: resize.cols.max(2), pixel_width: 0, pixel_height: 0 };
            let _ = t.master.resize(size);
        }
    }

    async fn terminal_attach(&self, terminal: TerminalRef) -> Result<TerminalReplay, RpcError> {
        let terminals = self.0.terminals.lock().unwrap();
        let t = terminals.get(&terminal.terminal_id).ok_or_else(|| RpcError::invalid_params(format!("no terminal {}", terminal.terminal_id)))?;
        Ok(TerminalReplay {
            data: Bytes(t.replay.iter().copied().collect()),
            seq: t.seq,
            title: t.title.clone(),
            exit_code: t.exited.flatten(),
            exited: t.exited.is_some(),
        })
    }

    async fn terminal_list(&self) -> Result<TerminalList, RpcError> {
        let terminals = self.0.terminals.lock().unwrap();
        let mut list: Vec<TerminalInfo> = terminals
            .iter()
            .map(|(id, t)| TerminalInfo { terminal_id: id.clone(), thread_id: t.thread_id.clone(), title: t.title.clone(), exited: t.exited.is_some() })
            .collect();
        list.sort_by(|a, b| a.terminal_id.cmp(&b.terminal_id));
        Ok(TerminalList { terminals: list })
    }

    async fn terminal_close(&self, terminal: TerminalRef) -> Result<(), RpcError> {
        self.0.close(&terminal.terminal_id);
        Ok(())
    }
}

fn main() {
    let plugged = Plugged::default();
    let state = plugged.0.clone();
    space_plugin::run(plugged);
    // The host went away (Space quit or restarted the plugin).
    state.shut_down();
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex as StdMutex;

    use space_plugin::Peer;
    use space_plugin::protocol::terminal::{TERMINAL_EXITED, TERMINAL_OUTPUT};
    use space_plugin::rpc::NotificationHandler;

    use super::*;

    #[derive(Default)]
    struct Seen {
        output: HashMap<String, Vec<u8>>,
        last_seq: HashMap<String, u64>,
        exited: HashMap<String, Option<i32>>,
    }

    async fn start() -> (Peer, Arc<StdMutex<Seen>>, Arc<State>) {
        start_in(None).await
    }

    async fn start_in(space_dir: Option<&Path>) -> (Peer, Arc<StdMutex<Seen>>, Arc<State>) {
        let seen = Arc::new(StdMutex::new(Seen::default()));
        let sink: NotificationHandler = {
            let seen = seen.clone();
            Arc::new(move |method: String, params: serde_json::Value| {
                let mut seen = seen.lock().unwrap();
                match method.as_str() {
                    TERMINAL_OUTPUT => {
                        let out: TerminalOutput = serde_json::from_value(params).unwrap();
                        let last = seen.last_seq.entry(out.terminal_id.clone()).or_default();
                        assert_eq!(out.seq, *last + 1, "output numbered in order");
                        *last = out.seq;
                        seen.output.entry(out.terminal_id).or_default().extend(out.data.0);
                    }
                    TERMINAL_EXITED => {
                        let e: TerminalExited = serde_json::from_value(params).unwrap();
                        seen.exited.insert(e.terminal_id, e.exit_code);
                    }
                    _ => {}
                }
            })
        };
        let plugged = Plugged::default();
        let _ = plugged.0.shell.set(vec!["/bin/sh".into()]);
        let state = plugged.0.clone();
        let peer = space_plugin::testing::connect(plugged, sink);
        let init = Initialize { protocol_version: PROTOCOL_VERSION, settings: Default::default(), unreadable: vec![], space_dir: space_dir.map(|d| d.display().to_string()) };
        let _: Initialized = peer.call(INITIALIZE, &init, None).await.unwrap();
        (peer, seen, state)
    }

    async fn open(peer: &Peer, thread: &str, cwd: &Path) -> String {
        let open = TerminalOpen { thread_id: thread.into(), cwd: cwd.display().to_string(), cols: 80, rows: 24 };
        let opened: TerminalOpened = peer.call(TERMINAL_OPEN, &open, None).await.unwrap();
        assert_eq!(opened.title, "sh");
        opened.terminal_id
    }

    fn type_in(peer: &Peer, id: &str, text: &str) {
        peer.notify(TERMINAL_INPUT, TerminalInput { terminal_id: id.into(), data: Bytes(text.as_bytes().to_vec()) });
    }

    async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        for _ in 0..200 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("timed out waiting for {what}");
    }

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[tokio::test]
    async fn runs_a_shell_in_the_folder_and_replays_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (peer, seen, state) = start().await;
        let id = open(&peer, "t1", tmp.path()).await;
        type_in(&peer, &id, "pwd; echo hi-$((40+2))\n");
        let dir = tmp.path().canonicalize().unwrap().display().to_string();
        let out = |seen: &Arc<StdMutex<Seen>>| String::from_utf8_lossy(seen.lock().unwrap().output.get(&id).map_or(&[][..], |v| v)).to_string();
        wait_for("the command's output", || out(&seen).contains("hi-42")).await;
        assert!(out(&seen).contains(&dir), "started in the thread's folder: {}", out(&seen));

        // A replay has everything sent so far, up to the last number.
        let replay: TerminalReplay = peer.call(TERMINAL_ATTACH, &TerminalRef { terminal_id: id.clone() }, None).await.unwrap();
        assert!(String::from_utf8_lossy(&replay.data.0).contains("hi-42"));
        assert_eq!(replay.seq, seen.lock().unwrap().last_seq[&id]);
        assert!(!replay.exited);

        peer.notify(TERMINAL_RESIZE, TerminalResize { terminal_id: id.clone(), cols: 120, rows: 40 });
        type_in(&peer, &id, "stty size\n");
        wait_for("the new size", || out(&seen).contains("40 120")).await;

        let list: TerminalList = peer.call(TERMINAL_LIST, &serde_json::json!({}), None).await.unwrap();
        assert_eq!(list.terminals.len(), 1);
        assert_eq!(list.terminals[0].thread_id, "t1");

        // Closing stops the shell and the program it runs.
        type_in(&peer, &id, "sleep 30\n");
        let pid = state.terminals.lock().unwrap()[&id].pid.unwrap();
        wait_for("sleep to be in front", || {
            state.terminals.lock().unwrap()[&id].master.process_group_leader().is_some_and(|g| g != pid)
        })
        .await;
        let sleeper = state.terminals.lock().unwrap()[&id].master.process_group_leader().unwrap();
        let () = peer.call(TERMINAL_CLOSE, &TerminalRef { terminal_id: id.clone() }, None).await.unwrap();
        wait_for("the shell and sleep to stop", || !alive(pid) && !alive(sleeper)).await;
        let list: TerminalList = peer.call(TERMINAL_LIST, &serde_json::json!({}), None).await.unwrap();
        assert!(list.terminals.is_empty());
    }

    #[tokio::test]
    async fn reports_the_exit_code_and_titles_follow_the_program_in_front() {
        let tmp = tempfile::tempdir().unwrap();
        let (peer, seen, state) = start().await;
        let id = open(&peer, "t1", tmp.path()).await;
        type_in(&peer, &id, "sleep 2\n");
        wait_for("the title to follow sleep", || {
            state.update_titles();
            state.terminals.lock().unwrap()[&id].title == "sleep"
        })
        .await;
        type_in(&peer, &id, "exit 3\n");
        wait_for("the exit", || seen.lock().unwrap().exited.contains_key(&id)).await;
        assert_eq!(seen.lock().unwrap().exited[&id], Some(3));
        let replay: TerminalReplay = peer.call(TERMINAL_ATTACH, &TerminalRef { terminal_id: id }, None).await.unwrap();
        assert!(replay.exited);
        assert_eq!(replay.exit_code, Some(3));
    }

    #[tokio::test]
    async fn deleting_a_thread_closes_its_terminals_only() {
        let tmp = tempfile::tempdir().unwrap();
        let (peer, _seen, state) = start().await;
        let a = open(&peer, "a", tmp.path()).await;
        let b = open(&peer, "b", tmp.path()).await;
        let pid_a = state.terminals.lock().unwrap()[&a].pid.unwrap();
        Plugged(state.clone()).observe(Observed::ThreadDeleted { thread_id: "a".into() }).await;
        wait_for("thread a's shell to stop", || !alive(pid_a)).await;
        let list: TerminalList = peer.call(TERMINAL_LIST, &serde_json::json!({}), None).await.unwrap();
        assert_eq!(list.terminals.iter().map(|t| t.terminal_id.as_str()).collect::<Vec<_>>(), [b.as_str()]);
    }

    /// Stops a test's tmux server.
    struct KillTmux(PathBuf);

    impl Drop for KillTmux {
        fn drop(&mut self) {
            if let Some(tmux) = Tmux::find(&self.0) {
                tmux.run(&["kill-server"]);
            }
        }
    }

    #[tokio::test]
    async fn shells_in_tmux_outlive_the_plugin() {
        if find_tmux().is_none() {
            eprintln!("skipped: tmux isn't installed");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().canonicalize().unwrap();
        let _kill = KillTmux(dir.clone());
        let text = |seen: &Arc<StdMutex<Seen>>, id: &str| String::from_utf8_lossy(seen.lock().unwrap().output.get(id).map_or(&[][..], |v| v)).to_string();

        let (peer, seen, state) = start_in(Some(&dir)).await;
        assert!(state.tmux().is_some());
        let id = open(&peer, "t1", &dir).await;
        type_in(&peer, &id, "echo hi-$((40+2)) [$TMUX] $TERM_PROGRAM\n");
        wait_for("the echo", || text(&seen, &id).contains("hi-42 [] Space")).await;
        type_in(&peer, &id, "sleep 30\n");
        wait_for("the title to follow sleep", || {
            state.update_titles();
            state.terminals.lock().unwrap()[&id].title == "sleep"
        })
        .await;
        type_in(&peer, &id, "\x03");
        // (tmux names the program, `bash`, not the `sh` it was started as.)
        wait_for("^C to stop sleep", || {
            state.update_titles();
            state.terminals.lock().unwrap()[&id].title != "sleep"
        })
        .await;
        type_in(&peer, &id, "seq 1 100\n");
        wait_for("lines to scroll into history", || text(&seen, &id).contains("\n100")).await;

        // The plugin goes (the host quit or restarted it); the shell stays in tmux.
        state.shut_down();
        drop(peer);
        let (peer, seen, state) = start_in(Some(&dir)).await;
        let list: TerminalList = peer.call(TERMINAL_LIST, &serde_json::json!({}), None).await.unwrap();
        assert_eq!(list.terminals.len(), 1);
        assert_eq!((list.terminals[0].terminal_id.as_str(), list.terminals[0].thread_id.as_str()), (id.as_str(), "t1"));
        let replay = || async {
            let r: TerminalReplay = peer.call(TERMINAL_ATTACH, &TerminalRef { terminal_id: id.clone() }, None).await.unwrap();
            String::from_utf8_lossy(&r.data.0).to_string()
        };
        for _ in 0..200 {
            if replay().await.contains("\r\n100") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let old = replay().await;
        assert!(old.contains("hi-42"), "the history above the screen comes back: {old}");
        assert!(old.contains("\r\n100"), "and the screen: {old}");
        type_in(&peer, &id, "echo again-$((1+1))\n");
        wait_for("typing to still work", || text(&seen, &id).contains("again-2")).await;

        // The shell's own exit status, then its session is gone.
        type_in(&peer, &id, "exit 3\n");
        wait_for("the exit", || {
            state.update_titles();
            seen.lock().unwrap().exited.contains_key(&id)
        })
        .await;
        assert_eq!(seen.lock().unwrap().exited[&id], Some(3));
        let tmux = state.tmux().unwrap();
        assert!(tmux.run(&["has-session", "-t", &format!("={id}")]).is_none());

        // Closing ends the session.
        let b = open(&peer, "t2", &dir).await;
        assert!(tmux.run(&["has-session", "-t", &format!("={b}")]).is_some());
        let () = peer.call(TERMINAL_CLOSE, &TerminalRef { terminal_id: b.clone() }, None).await.unwrap();
        assert!(tmux.run(&["has-session", "-t", &format!("={b}")]).is_none());
        let list: TerminalList = peer.call(TERMINAL_LIST, &serde_json::json!({}), None).await.unwrap();
        assert!(list.terminals.iter().all(|t| t.terminal_id != b));
    }

    #[test]
    fn names() {
        assert_eq!(base_name("/bin/zsh"), "zsh");
        assert_eq!(base_name("-zsh"), "zsh");
    }
}
