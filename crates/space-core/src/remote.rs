//! What the Space app and the Space server say to each other: JSON-RPC over a Unix socket (one
//! message per line, [`space_plugin::rpc`]). The app calls the host's methods by name
//! (`host.*`, `agent.*`, `session.*`); the server reports the host's events (`event`), the
//! state the app reads without asking (`state`) and terminal output (`terminal.data`).
//!
//! The server keeps running when the app quits: its agents keep working and its threads keep
//! being saved. A thread's session events reach the app only once the app has opened the thread
//! (`host.open_thread`, or a session it made itself), so a thread that went on while no app was
//! there is read whole, then followed, with every event exactly once.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use space_protocol::service::{CatalogEntry, SettingValues};

use crate::discovery::DiscoveredPlugin;
use crate::grants::Approval;
use crate::host::{PluginStatus, SettingState};

/// Bumped when a change to these messages would confuse the other side. An app that speaks
/// another version than the server is told so and doesn't half-work.
pub const SERVER_PROTOCOL: u32 = 1;

/// Notification: a [`crate::HostEvent`].
pub const EVENT: &str = "event";
/// Notification: the [`HostState`] changed.
pub const STATE: &str = "state";
/// Notification: [`TerminalData`].
pub const TERMINAL_DATA: &str = "terminal.data";
/// Notification: the server is quitting (Quit Server): the app quits too.
pub const QUITTING: &str = "server.quitting";
/// Notification: a thread's summary ([`crate::protocol::service::ThreadMeta`]) changed on a
/// phone (renamed, pinned, done, reopened), or a thread was made there.
pub const THREAD_META: &str = "thread.meta";
/// Notification: `(LiveSession, AgentInfo, new_conversation)`: a phone's message opened a session
/// for a thread (`new_conversation`: its saved one couldn't be loaded, so it goes on in a new one).
pub const SESSION_OPENED: &str = "session.opened";
/// Notification: `(session id, Vec<Queued>)`: the messages waiting for a session's turn changed.
pub const QUEUE_CHANGED: &str = "queue.changed";

/// What the app reads without asking: a copy kept current by [`STATE`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HostState {
    pub plugins: Vec<DiscoveredPlugin>,
    pub statuses: BTreeMap<String, PluginStatus>,
    pub disabled: Vec<String>,
    pub approvals: BTreeMap<String, Approval>,
    pub catalogs: BTreeMap<String, Vec<CatalogEntry>>,
    pub plugin_settings: BTreeMap<String, Vec<SettingState>>,
    pub has_session_store: bool,
    pub has_terminal: bool,
    pub has_trajectory: bool,
    /// A `share` provider runs: threads have a share button.
    #[serde(default)]
    pub has_share: bool,
    pub terminal_plugin: Option<String>,
    pub project_dir: PathBuf,
    /// A new build of Space, while one is on its way or ready.
    pub update: Option<Update>,
    /// Space on your phone: whether it can be used, and the phones paired.
    #[serde(default)]
    pub mobile: MobileState,
}

/// Space on your phone, as Settings shows it. The phone app talks to this Mac over Tailscale
/// (`space_mobile`); the server keeps this current.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MobileState {
    /// This server can serve phones (it keeps a Space folder): Settings has a Mobile page.
    #[serde(default)]
    pub available: bool,
    /// Turned on in Settings (kept across restarts).
    pub enabled: bool,
    /// What Tailscale on this Mac allows, last time it was looked at.
    pub tailscale: Tailscale,
    /// Phones reach Space at this address (`wss://…`), while it's on and served.
    pub address: Option<String>,
    /// Why turning it on didn't work.
    pub error: Option<String>,
    /// A code to pair a phone with, while one is shown.
    pub pairing: Option<Pairing>,
    pub devices: Vec<MobileDevice>,
}

/// Whether Tailscale lets phones reach this Mac.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum Tailscale {
    /// Not looked at yet.
    #[default]
    Unknown,
    NotInstalled,
    /// Installed, but not connected (or signed out).
    Off,
    /// Connected, but the tailnet doesn't issue HTTPS certificates (or MagicDNS is off).
    NoHttps,
    /// Ready: this Mac's name on the tailnet (`mac.tailnet.ts.net`).
    Ready { host: String },
}

/// A pairing code, shown on the Mac until it's used or it expires.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pairing {
    /// As typed on the phone ("K7QX-M2TD").
    pub code: String,
    /// What the QR code holds: the phone app's pairing link, with the Mac's address and the code.
    pub link: String,
    /// Unix ms.
    pub expires_ms: u64,
}

/// A paired phone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MobileDevice {
    pub id: String,
    pub name: String,
    pub paired_ms: u64,
    pub last_seen_ms: Option<u64>,
    /// Connected now.
    pub connected: bool,
}

/// A new build of Space: found, being built (development) or downloaded (release), ready to
/// switch to, or failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Update {
    /// Its version ("e4f5a6b", or "0.1.9").
    pub version: String,
    pub stage: UpdateStage,
    /// What switching to it costs (once ready).
    pub kind: Option<UpdateKind>,
    /// Waiting for every thread to finish before restarting (Restart when idle).
    pub waiting_for_idle: bool,
    /// Why it isn't ready (didn't build, didn't download), with where the log is.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateStage {
    /// Being built or downloaded.
    Getting,
    Ready,
    Failed,
}

/// What switching to a build costs, by what changed in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UpdateKind {
    /// Only the window: the app relaunches. Nothing stops.
    App,
    /// The server (and maybe the app): it restarts, the app relaunches. Nothing stops.
    Server,
    /// An agent, the keeper or the protocol between server and agents: agents restart, so
    /// running turns stop (or it waits until none runs).
    Agent,
}

/// What each part of a build is (`components.json`, from `scripts/components.sh`):
/// comparing two says what an update between them changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Components {
    pub app: String,
    pub server: String,
    pub agent: String,
    #[serde(default)]
    pub keeper: String,
    pub protocol: u32,
}

impl Components {
    /// What switching from `running` (unknown: `None`) to `self` costs; `None`: nothing changed.
    pub fn kind_from(&self, running: Option<&Components>) -> Option<UpdateKind> {
        let Some(old) = running else { return Some(UpdateKind::Agent) };
        if old.agent != self.agent || old.keeper != self.keeper || old.protocol != self.protocol {
            Some(UpdateKind::Agent)
        } else if old.server != self.server {
            Some(UpdateKind::Server)
        } else if old.app != self.app {
            Some(UpdateKind::App)
        } else {
            None
        }
    }

    /// Whether the keeper changed (everything restarts, not only the agents).
    pub fn keeper_changed(&self, running: Option<&Components>) -> bool {
        running.is_none_or(|old| old.keeper != self.keeper)
    }
}

/// Notification: start the app again from this executable (an update).
pub const RELAUNCH: &str = "server.relaunch";

/// The answer to `server.hello`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Welcome {
    pub protocol: u32,
    /// The server's process id (0 for one inside the app).
    pub pid: u32,
    /// Its build ([`crate::build_info::Build::version`]).
    pub version: String,
    pub state: HostState,
    /// Agents running now (an app that opens later finds them here).
    pub agents: Vec<AgentInfo>,
    /// Sessions open now, with the thread each was made for.
    pub sessions: Vec<LiveSession>,
}

/// A running agent, as an app sees it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentInfo {
    pub plugin_id: String,
    pub agent_name: Option<String>,
    pub can_load_session: bool,
    pub accepts_images: bool,
    pub accepts_embedded_text: bool,
    pub can_steer: bool,
    pub can_rewind: bool,
}

/// An open session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveSession {
    pub session_id: String,
    pub plugin_id: String,
    pub thread_id: Option<String>,
    pub cwd: PathBuf,
    /// A turn is running.
    pub running: bool,
    pub mode: String,
    /// Messages waiting for the turn to end, oldest first.
    #[serde(default)]
    pub queued: Vec<Queued>,
}

/// A message waiting for its session's turn to end: the server sends it then (once the turn
/// ended normally), even with no app open.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    /// The message's id (it's the `UserMessage`'s once sent).
    pub id: String,
    pub input: crate::session::UserInput,
}

/// Terminal output (`data` in base64).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TerminalData {
    pub id: String,
    pub seq: u64,
    pub data: space_protocol::terminal::Bytes,
}

/// `host.set_text_settings`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextSettings {
    pub plugin_id: String,
    pub values: SettingValues,
}

// ----- the `space` command line tool -------------------------------------------------------------
//
// The CLI (`crates/space-cli`) talks to the server on the same socket, without `server.hello`:
// it isn't an app, so it gets no events or state. Asking Space to open something goes through
// the server to the app, which does it as if you had (a new thread, a message sent, a thread
// shown). With no app open, the server opens Space and holds the request until the app has
// listed its threads and takes it.

/// Request, CLI → server: [`OpenRequest`] → `()` once an app has it (an error if none took it
/// in time).
pub const CLI_OPEN: &str = "cli.open";
/// Request, CLI → server: a folder (absolute) → `Vec<`[`FolderThread`]`>`, its threads.
pub const CLI_THREADS: &str = "cli.threads";
/// Request, CLI → server: `()` → [`ServerStatus`].
pub const CLI_STATUS: &str = "cli.status";
/// Notification, server → app: an [`OpenRequest`] to do now.
pub const APP_OPEN: &str = "app.open";
/// Request, app → server: `()` → `Vec<`[`OpenRequest`]`>`, the ones waiting for it. The app is
/// ready for [`APP_OPEN`] from then on.
pub const APP_TAKE_OPENS: &str = "app.take_opens";

/// Something to show in Space, from the `space` command.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenRequest {
    /// The folder (absolute): a new thread works in it.
    pub dir: PathBuf,
    /// Sent as the new thread's first message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Text piped into the command: goes with the message as a paste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<String>,
    /// Show this saved thread instead of starting one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}

/// A saved thread in a folder, for `space -r`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderThread {
    pub id: String,
    pub title: String,
    /// When you last sent a message in it (Unix ms).
    pub last_used_ms: u64,
    pub done: bool,
    pub pinned: bool,
    /// A turn is running in it.
    pub running: bool,
}

/// What `space status` shows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ServerStatus {
    /// The server's build ("2333b87", or "0.1.9"), and whether it's a release.
    pub version: String,
    pub release: bool,
    pub pid: u32,
    pub up_secs: u64,
    /// Space's window is open (an app is connected).
    pub app_open: bool,
    /// Threads working, waiting for you, or with messages queued.
    pub threads: Vec<ThreadStatus>,
    pub terminals: usize,
    /// A new build, as the menu bar item says it ("Space e4f5a6b is ready (restarts agents)").
    pub update: Option<String>,
    /// Phones paired and connected now, while Space on your phone is on.
    pub phones: Option<(usize, usize)>,
    /// What quitting would stop ("2 threads working and 3 terminals"); `None`: nothing.
    pub stops: Option<String>,
}

/// A thread with something going on, for [`ServerStatus`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadStatus {
    pub title: String,
    pub dir: PathBuf,
    pub running: bool,
    /// A permission request waits for you.
    pub needs_you: bool,
    pub queued: usize,
}

/// The socket a server listens on, in a Space data folder.
pub fn socket_path(space_dir: &std::path::Path) -> PathBuf {
    space_dir.join("server.sock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_changed_decides_what_an_update_costs() {
        let base = Components { app: "a".into(), server: "s".into(), agent: "g".into(), keeper: "k".into(), protocol: 5 };
        let with = |f: fn(&mut Components)| {
            let mut c = base.clone();
            f(&mut c);
            c
        };
        assert_eq!(base.kind_from(Some(&base)), None);
        assert_eq!(with(|c| c.app = "a2".into()).kind_from(Some(&base)), Some(UpdateKind::App));
        assert_eq!(with(|c| c.server = "s2".into()).kind_from(Some(&base)), Some(UpdateKind::Server));
        // The app changing too doesn't make a server update cost more.
        assert_eq!(with(|c| { c.server = "s2".into(); c.app = "a2".into() }).kind_from(Some(&base)), Some(UpdateKind::Server));
        assert_eq!(with(|c| c.agent = "g2".into()).kind_from(Some(&base)), Some(UpdateKind::Agent));
        assert_eq!(with(|c| c.protocol = 6).kind_from(Some(&base)), Some(UpdateKind::Agent));
        let keeper = with(|c| c.keeper = "k2".into());
        assert_eq!(keeper.kind_from(Some(&base)), Some(UpdateKind::Agent));
        assert!(keeper.keeper_changed(Some(&base)) && !base.keeper_changed(Some(&base)));
        // Not knowing what runs: the most careful.
        assert_eq!(base.kind_from(None), Some(UpdateKind::Agent));
    }
}
