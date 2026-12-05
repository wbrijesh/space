//! Space plugin host (no UI dependencies).
//!
//! ```no_run
//! # async fn demo() -> anyhow::Result<()> {
//! use space_core::{Host, HostOptions};
//! let (host, mut events) = Host::new(tokio::runtime::Handle::current(), HostOptions::for_project("."));
//! let agent = host.start_agent("claude-agent").await?;
//! let session = agent.new_session(".").await?;
//! tokio::spawn(async move { while let Some(e) = events.recv().await { println!("{e:?}"); } });
//! let stop_reason = session.prompt("Reply with exactly: pong").await?;
//! # Ok(()) }
//! ```

pub mod build_info;
mod convert;
pub mod discovery;
pub mod format;
pub mod grants;
mod host;
pub mod process;
pub mod remote;
pub mod search;
pub mod secrets;
pub mod sections;
pub mod sidebar;
pub mod session;
pub mod smoke;
pub mod stub_script;

pub use discovery::{DiscoveredPlugin, DiscoveryOptions, DiscoveryReport, PluginSource};
pub use grants::Approval;
pub use host::{
    AgentHandle, EventReceiver, GRANTS_FILE, HELD_RECHECK, Host, HostEvent, HostOptions, PluginStatus, Session, SettingError, SettingState,
    SAVE_DELAY, TITLE_TIMEOUT, TerminalSink, ThreadSave, record_for_saving,
};
pub use secrets::Secrets;
pub use session::{
    ImageRef, NEW_SESSION, PermissionDecision, PermissionKind, PermissionOption, PermissionRequest, PlanEntry, Rewind, SessionEvent, SessionId, SessionState,
    TextRef, ToolCallInfo, ToolCallPatch, ToolStatus, TranscriptItem, UserInput, new_message_id, new_thread_id,
};
pub use space_protocol as protocol;

/// Now, in Unix milliseconds (the times on messages, turn ends and traces).
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
