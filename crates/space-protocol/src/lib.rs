//! Shared protocol types for Space.
//!
//! * [`manifest`] — the `space-plugin.toml` plugin manifest.
//! * [`ext`] — Space-specific ACP extension methods (`_space/*`) and payloads.
//! * [`service`] — the JSON-RPC protocol between the host and service plugins.
//! * [`trace`] — traces of every model request and the trajectory seam built on them.
//! * [`terminal`] — the terminal seam: shells a plugin runs for the app's terminal pane.
//!
//! These Rust types are the only definition of the protocol. TypeScript plugins use bindings
//! generated from them (`plugins/claude-agent/src/generated/protocol.ts`; `just protocol`
//! regenerates it, and a test fails while it is stale).
//! * [`acp`] — re-export of the [`agent_client_protocol`] crate, so downstream crates
//!   use exactly the ACP version Space was built against.

pub mod ext;
pub mod manifest;
pub mod service;
pub mod terminal;
pub mod trace;
mod typescript;

/// Version of Space's own protocol: the `_space/*` ACP extensions and the service-plugin
/// protocol. Plugins report the version they were built for when they start, and a plugin on
/// another version is refused. Bump it on any incompatible change to either.
pub const PROTOCOL_VERSION: u32 = 5;

/// Re-export of the Agent Client Protocol SDK.
pub use agent_client_protocol as acp;
/// ACP v1 message types (`InitializeRequest`, `SessionNotification`, ...).
pub use agent_client_protocol::v1::schema as acp_schema;

pub use ext::{
    CommandInfo, Complete, CompleteResult, Confine, ConfineResult, ConfigureSession, ContextSection, ContinueIn, DeleteSessions, DeleteSessionsResult, ForkOf, KeeperOrphanReply, ModelInfo, PreExecute, PreExecuteResult, Retry, RetryKind, RetryState, RewindResult, RewindSession, SessionAt, SpaceStatus,
    SteerImage, SteerResult, SteerSession, SteerText, Steered, TurnUsage, UnsteerResult, UnsteerSession, Verdict,
};
pub use manifest::{
    CAP_AGENT, CAP_CONTEXT, CAP_SANDBOX, CAP_SESSION_STORE, CAP_SESSION_TITLE, CAP_SETTINGS, CAP_SHARE, CAP_TERMINAL, CAP_TRAJECTORY, CATALOG_PERMISSION_MODES, CATALOG_PREFIX, EVENTS,
    HOOK_TOOLS_PRE_EXECUTE, HookSpec, MANIFEST_FILE, Manifest, ManifestError, RunConfig, RunCwd, USE_READ_TRACE, USE_READ_TRANSCRIPT,
};
