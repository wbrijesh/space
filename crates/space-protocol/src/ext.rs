//! Space extensions to ACP.
//!
//! Extension methods use the `_space/` prefix (ACP reserves leading-underscore method
//! names for extensions), so any ACP peer that does not know them can ignore them.

use agent_client_protocol::{JsonRpcNotification, JsonRpcRequest, JsonRpcResponse};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Method name of the [`SpaceStatus`] notification (agent → client).
pub const STATUS_METHOD: &str = "_space/status";
/// Method name of the [`ConfigureSession`] request (client → agent).
pub const CONFIGURE_METHOD: &str = "_space/session/configure";
/// Method name of the [`PreExecute`] request (agent → client).
pub const PRE_EXECUTE_METHOD: &str = "_space/tools/preExecute";
/// Method name of the [`Confine`] request (agent → client).
pub const CONFINE_METHOD: &str = "_space/sandbox/confine";
/// Method name of the [`Complete`] request (client → agent).
pub const COMPLETE_METHOD: &str = "_space/complete";
/// Method name of the [`SteerSession`] request (client → agent).
pub const STEER_METHOD: &str = "_space/session/steer";
/// Method name of the [`UnsteerSession`] request (client → agent).
pub const UNSTEER_METHOD: &str = "_space/session/unsteer";
/// Method name of the [`Steered`] notification (agent → client).
pub const STEERED_METHOD: &str = "_space/steered";
/// Method name of the [`Retry`] notification (agent → client).
pub const RETRY_METHOD: &str = "_space/retry";
/// `_meta` key of the ACP `initialize` response: `true` when the agent takes
/// [`SteerSession`] (messages delivered between the steps of a running turn).
pub const STEER_META_KEY: &str = "space/steer";
/// `_meta` key of a `session/prompt` carrying the prompt's hidden [`ContextSection`]s.
pub const CONTEXT_META_KEY: &str = "space/context";
/// `_meta` key of ACP `session/new` and `session/load` making the session a side chat of the
/// session it names: it starts from a copy of that conversation, follows what's added to it
/// after (each prompt is told what's new there), and can only read, never change anything.
pub const SIDE_OF_META_KEY: &str = "space/sideOf";
/// `_meta` key of a `session/prompt` response carrying the turn's [`TurnUsage`] (ACP's own
/// `usage` field is still unstable).
pub const USAGE_META_KEY: &str = "space/usage";
/// `_meta` key of the ACP `initialize` response: `true` when the agent can go back to an earlier
/// message ([`RewindSession`], [`FORK_OF_META_KEY`]). Needs [`MESSAGE_ID_META_KEY`] on prompts.
pub const REWIND_META_KEY: &str = "space/rewind";
/// `_meta` key of a `session/prompt` carrying the client's id for the message (a UUID): the agent
/// knows the message by it when asked to go back to it. A steered message's id is
/// [`SteerSession::id`].
pub const MESSAGE_ID_META_KEY: &str = "space/messageId";
/// `_meta` key of ACP `session/new` making the session a copy of another one's conversation up to
/// just before one of its messages ([`ForkOf`]): the conversation goes on from there, and the
/// other session stays as it was.
pub const FORK_OF_META_KEY: &str = "space/forkOf";
/// `_meta` key of an ACP `tool_call`: `true` when a subagent made the call, not the conversation
/// itself (Claude Code's file checkpoints don't cover a subagent's edits).
pub const SUBAGENT_META_KEY: &str = "space/subagent";
/// Method name of the [`RewindSession`] request (client → agent).
pub const REWIND_METHOD: &str = "_space/session/rewind";
/// `_meta` key of the ACP `initialize` response: `true` when the agent deletes what it keeps of
/// sessions when asked ([`DeleteSessions`]).
pub const DELETE_SESSIONS_META_KEY: &str = "space/deleteSessions";
/// Method name of the [`DeleteSessions`] request (client → agent).
pub const DELETE_SESSIONS_METHOD: &str = "_space/sessions/delete";
/// `_meta` key of ACP `initialize` carrying [`crate::PROTOCOL_VERSION`], both ways. An agent that
/// speaks the `_space/*` methods answers with the version it was built for, and the host refuses
/// it on a mismatch; a plain ACP agent leaves it out.
pub const PROTOCOL_VERSION_META_KEY: &str = "space/protocolVersion";

/// Tokens a turn used, summed over every model request it made (retries and tool steps
/// included). The input buckets don't overlap: the whole prompt is `input + cacheRead +
/// cacheWrite`. A bucket is left out when the provider didn't report it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct TurnUsage {
    /// Prompt tokens read without the cache.
    pub input: u64,
    pub output: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write: Option<u64>,
    /// The part of `output` spent reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<u64>,
    /// The models that answered (`provider/model`), in order, without repeats.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
}

impl TurnUsage {
    /// Every token the turn's requests read or wrote.
    pub fn total(&self) -> u64 {
        self.input + self.cache_read.unwrap_or(0) + self.cache_write.unwrap_or(0) + self.output
    }

    /// The share of the prompt read from the cache, in percent (`None`: not reported, or no prompt).
    pub fn cache_hit_percent(&self) -> Option<u64> {
        let read = self.cache_read?;
        let prompt = self.input + read + self.cache_write.unwrap_or(0);
        (prompt > 0).then(|| (read * 100 + prompt / 2) / prompt)
    }
}

/// A model the agent can switch a session to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    pub provider: String,
    pub id: String,
    /// Display name as the provider reports it (e.g. `"Claude Opus 5.5"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// `_space/status` (agent → client notification, also the response of
/// `_space/session/configure`): what the session is running on and what it could run on.
///
/// All fields except `sessionId` are optional so an agent can send partial updates; the
/// client merges them.
#[derive(
    Debug,
    Clone,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    JsonSchema,
    JsonRpcNotification,
    JsonRpcResponse,
)]
#[notification(method = "_space/status")]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct SpaceStatus {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<String>,
    /// Models the session can be switched to with `_space/session/configure`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_models: Option<Vec<ModelInfo>>,
    /// Thinking levels the current model supports (e.g. `["low", "medium", "high"]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_levels: Option<Vec<String>>,
    /// Estimated tokens currently in the model context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// Context window of the current model, in tokens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// How to continue this session outside Space (the Trajectory page copies it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continue_in: Option<ContinueIn>,
    /// The slash commands the agent runs, for the composer's `/` menu.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<Vec<CommandInfo>>,
}

/// A slash command: a prompt that is exactly `/<name>`, or `/<name> <arguments>`, runs it
/// instead of going to the model as text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct CommandInfo {
    /// Without the slash: `compact`.
    pub name: String,
    pub description: String,
    /// What the arguments are, for the menu (`<instructions>`); absent when it takes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Not a prompt: it opens the client's side chat (a session made with [`SIDE_OF_META_KEY`])
    /// and the arguments go there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub side: bool,
}

/// A command that continues a session in another tool, from a copy of it (the session's own
/// files are never touched).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ContinueIn {
    /// The tool, for the button: "Claude Code" ("Continue in Claude Code").
    pub app: String,
    /// The shell command, ready to paste into a terminal.
    pub command: String,
}

impl SpaceStatus {
    /// Overlay the fields present in `other` onto `self`.
    pub fn merge(&mut self, other: &SpaceStatus) {
        fn take<T: Clone>(dst: &mut Option<T>, src: &Option<T>) {
            if src.is_some() {
                dst.clone_from(src);
            }
        }
        if !other.session_id.is_empty() {
            self.session_id.clone_from(&other.session_id);
        }
        take(&mut self.provider, &other.provider);
        take(&mut self.model, &other.model);
        take(&mut self.thinking_level, &other.thinking_level);
        take(&mut self.available_models, &other.available_models);
        take(&mut self.thinking_levels, &other.thinking_levels);
        take(&mut self.context_tokens, &other.context_tokens);
        take(&mut self.context_window, &other.context_window);
        take(&mut self.continue_in, &other.continue_in);
        take(&mut self.commands, &other.commands);
    }

    /// The [`ModelInfo`] of the current model, if the agent listed it.
    pub fn current_model(&self) -> Option<&ModelInfo> {
        let model = self.model.as_deref()?;
        self.available_models.as_ref()?.iter().find(|m| {
            m.id == model && self.provider.as_deref().is_none_or(|p| p == m.provider)
        })
    }
}

/// `_space/session/configure` (client → agent request): change a session's model and/or
/// thinking level. Omitted fields stay as they are. `provider` defaults to the session's
/// current provider. The agent answers with the session's full [`SpaceStatus`] after the
/// change (a thinking level the model does not support may be clamped).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/session/configure", response = SpaceStatus)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct ConfigureSession {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<String>,
}

/// An image in a [`SteerSession`]: the saved file's bytes and where it is.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct SteerImage {
    /// Base64.
    pub data: String,
    pub mime_type: String,
    /// `file://` URI of the saved image.
    pub uri: String,
}

/// A long paste in a [`SteerSession`]: its text and the saved file it's in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct SteerText {
    pub text: String,
    pub mime_type: String,
    /// `file://` URI of the saved text.
    pub uri: String,
}

/// `_space/session/steer` (client → agent request): a message for a running turn, to be
/// delivered after the current step (the reply being written and its tool calls), before the
/// model is asked again. The agent answers at once; when it hands the message to the model it
/// sends [`Steered`] with the same `id`. A message still undelivered when the turn ends without
/// another step is delivered as the turn's last step. Only for agents that set
/// [`STEER_META_KEY`] in `initialize`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/session/steer", response = SteerResult)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct SteerSession {
    pub session_id: String,
    /// The client's id for the message (echoed in [`Steered`]).
    pub id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<SteerImage>,
    /// Long pastes, given to the model as text (like ACP embedded resources).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub texts: Vec<SteerText>,
    /// `file://` URIs of attached files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcResponse)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct SteerResult {}

/// `_space/session/unsteer` (client → agent request): drop the session's undelivered
/// [`SteerSession`] messages (the turn was stopped, or the user took them back). Answers with
/// the ids it dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/session/unsteer", response = UnsteerResult)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct UnsteerSession {
    pub session_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcResponse)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct UnsteerResult {
    #[serde(default)]
    pub ids: Vec<String>,
}

/// `_space/steered` (agent → client notification): a [`SteerSession`] message was handed to the
/// model; it belongs in the transcript here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcNotification)]
#[notification(method = "_space/steered")]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct Steered {
    pub session_id: String,
    pub id: String,
}

/// `_keeper/orphanReply` (keeper → client notification): the agent answered a request an earlier
/// host sent (the `session/prompt` of a turn that ran across a host restart); the keeper hands
/// the answer on as this, since the request's id means nothing to this host.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema, JsonRpcNotification)]
#[notification(method = "_keeper/orphanReply")]
#[serde(rename_all = "camelCase")]
pub struct KeeperOrphanReply {
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<serde_json::Value>,
}

/// `_space/retry` (agent → client notification): a model request waits out a bad network
/// (`state`; absent: nothing waits any more), or a request that failed after part of its reply
/// streamed is sent again, so that part leaves the transcript (`discard`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcNotification)]
#[notification(method = "_space/retry")]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct Retry {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<RetryState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discard: Option<bool>,
}

/// Why a model request waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct RetryState {
    pub kind: RetryKind,
    /// Retries so far in this run of failures (1 for the first).
    pub attempt: u32,
    /// The last error.
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub enum RetryKind {
    /// Claude can't be reached: it resumes once it can.
    Offline,
    /// A connection error while the network is up: it retries after a backoff.
    Retrying,
    /// Claude is overloaded or limiting requests.
    Busy,
}

/// `_space/tools/preExecute` (agent → client request): may the agent run this tool call now?
/// The client runs its tool pipeline (and may ask the user) before answering, so the request
/// can take as long as the user does. An agent that gets an error must not run the call.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/tools/preExecute", response = PreExecuteResult)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct PreExecute {
    pub session_id: String,
    pub tool_call_id: String,
    /// The agent's tool name (`bash`, `read`, `edit`, ...).
    pub tool: String,
    /// ACP tool kind (`read`, `edit`, `execute`, `search`, `fetch`, `other`, ...).
    pub kind: String,
    /// The tool's arguments as the agent will run them.
    #[serde(default)]
    pub args: serde_json::Value,
    /// Working directory the call runs in, if not the session's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

/// The answer to [`PreExecute`]: `allow` or `deny` (an "ask" has already been put to the user).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcResponse)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct PreExecuteResult {
    pub decision: Verdict,
    /// Why a call is denied, for the model and the transcript.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Allow,
    Deny,
}

/// `_space/sandbox/confine` (agent → client request): the argv to spawn instead of `argv` for
/// this session (wrapped in a sandbox, or unchanged). An agent that gets an error must not
/// spawn the command.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/sandbox/confine", response = ConfineResult)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct Confine {
    pub session_id: String,
    pub argv: Vec<String>,
    pub cwd: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcResponse)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ConfineResult {
    pub argv: Vec<String>,
}

/// `_space/complete` (client → agent request): one short, tool-free completion of `prompt` by
/// the model of session `session_id`, or by `provider`/`model` when given (`provider` defaults
/// to the session's). It doesn't touch the session's conversation. The host forwards plugins'
/// `agent/complete` calls here, with the same params.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/complete", response = CompleteResult)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct Complete {
    pub session_id: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The answer to [`Complete`]: the model's reply as plain text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcResponse)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CompleteResult {
    pub text: String,
}

/// The value of [`FORK_OF_META_KEY`]: the session to copy, and the message the copy stops before
/// (it and everything after it are left out).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ForkOf {
    pub session_id: String,
    pub message_id: String,
}

/// `_space/session/rewind` (client → agent request): going back to just before message
/// `messageId` (a [`MESSAGE_ID_META_KEY`] id). The agent says whether its conversation can go back
/// there (the client then starts a session with [`FORK_OF_META_KEY`] for the next message), and
/// which files its own edits since then changed. With `restoreFiles` it also puts those files back
/// as they were before the message; otherwise it changes nothing. Only for agents that set
/// [`REWIND_META_KEY`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/session/rewind", response = RewindResult)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct RewindSession {
    pub session_id: String,
    pub message_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[cfg_attr(test, ts(optional, as = "Option<bool>"))]
    pub restore_files: bool,
}

/// A session the agent ran, and the folder it ran in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct SessionAt {
    pub session_id: String,
    pub cwd: String,
}

/// `_space/sessions/delete` (client → agent request): the threads these sessions belonged to were
/// deleted, so the agent deletes everything it keeps of them (its transcripts, checkpoints and
/// the like). Sessions it doesn't know are skipped; none of them need to be running. Only for
/// agents that set [`DELETE_SESSIONS_META_KEY`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcRequest)]
#[request(method = "_space/sessions/delete", response = DeleteSessionsResult)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct DeleteSessions {
    pub sessions: Vec<SessionAt>,
}

/// The answer to [`DeleteSessions`]: how many of the sessions the agent had kept something of.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcResponse)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct DeleteSessionsResult {
    pub deleted: u32,
}

/// The answer to [`RewindSession`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema, JsonRpcResponse)]
#[cfg_attr(test, derive(ts_rs::TS), ts(optional_fields))]
#[serde(rename_all = "camelCase")]
pub struct RewindResult {
    /// The conversation can go back to before the message.
    pub found: bool,
    /// The agent kept the files as they were before the message (`false`: it can't put them
    /// back, see `reason`).
    pub files: bool,
    /// Why the files can't be put back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Absolute paths of the files that differ from then (and are, or were, put back).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<String>,
    /// Files left as they are because putting them back wasn't safe (a link in the way).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<u32>,
}

/// Hidden text a plugin adds to a prompt (the agent puts it in its system prompt, never in
/// the user's message or the transcript).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct ContextSection {
    /// Stable id (the agent may use it as a prompt-section name).
    pub id: String,
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol::JsonRpcMessage;

    #[test]
    fn status_wire_format() {
        let json = r#"{"sessionId":"s1","model":"claude-opus-5-5","provider":"claude-cli","thinkingLevel":"high",
            "availableModels":[{"provider":"claude-cli","id":"claude-opus-5-5","name":"Claude Opus 5.5"}],
            "thinkingLevels":["low","high"],"contextTokens":1200,"contextWindow":1000000}"#;
        let s: SpaceStatus = serde_json::from_str(json).unwrap();
        assert_eq!(s.session_id, "s1");
        assert_eq!(s.thinking_level.as_deref(), Some("high"));
        assert_eq!(s.current_model().and_then(|m| m.name.as_deref()), Some("Claude Opus 5.5"));
        assert_eq!(s.thinking_levels.as_deref().map(<[String]>::len), Some(2));
        assert_eq!(s.context_window, Some(1_000_000));
        assert_eq!(s.method(), STATUS_METHOD);
    }

    #[test]
    fn configure_wire_format() {
        let req = ConfigureSession {
            session_id: "s1".into(),
            model: Some("claude-sonnet-5-5".into()),
            ..Default::default()
        };
        assert_eq!(req.method(), CONFIGURE_METHOD);
        assert_eq!(
            serde_json::to_value(&req).unwrap(),
            serde_json::json!({"sessionId": "s1", "model": "claude-sonnet-5-5"})
        );
    }

    #[test]
    fn pre_execute_wire_format() {
        let req: PreExecute = serde_json::from_value(serde_json::json!({
            "sessionId": "s", "toolCallId": "c1", "tool": "bash", "kind": "execute", "args": {"command": "ls"}
        }))
        .unwrap();
        assert_eq!(req.method(), PRE_EXECUTE_METHOD);
        assert_eq!(req.args["command"], "ls");
        let res = PreExecuteResult { decision: Verdict::Deny, reason: Some("no".into()) };
        assert_eq!(serde_json::to_value(&res).unwrap(), serde_json::json!({"decision": "deny", "reason": "no"}));
        let c = Confine { session_id: "s".into(), argv: vec!["ls".into()], cwd: "/".into() };
        assert_eq!(c.method(), CONFINE_METHOD);
        let c = Complete { session_id: "s".into(), prompt: "p".into(), model: Some("m".into()), ..Default::default() };
        assert_eq!(c.method(), COMPLETE_METHOD);
        assert_eq!(serde_json::to_value(&c).unwrap(), serde_json::json!({"sessionId": "s", "prompt": "p", "model": "m"}));
    }

    #[test]
    fn status_merge() {
        let mut a = SpaceStatus { session_id: "s".into(), model: Some("m".into()), ..Default::default() };
        a.merge(&SpaceStatus {
            session_id: String::new(),
            provider: Some("p".into()),
            thinking_levels: Some(vec!["low".into()]),
            ..Default::default()
        });
        assert_eq!(a.model.as_deref(), Some("m"));
        assert_eq!(a.provider.as_deref(), Some("p"));
        assert_eq!(a.thinking_levels, Some(vec!["low".to_string()]));
        assert_eq!(a.session_id, "s");
    }

    #[test]
    fn commands_wire_format() {
        let s: SpaceStatus = serde_json::from_value(serde_json::json!({
            "sessionId": "s",
            "commands": [{"name": "compact", "description": "Summarize", "hint": "<instructions>"}, {"name": "btw", "description": "Ask", "side": true}]
        }))
        .unwrap();
        let commands = s.commands.unwrap();
        assert_eq!(commands[0].hint.as_deref(), Some("<instructions>"));
        assert!(!commands[0].side && commands[1].side);
        assert_eq!(
            serde_json::to_value(&commands[0]).unwrap(),
            serde_json::json!({"name": "compact", "description": "Summarize", "hint": "<instructions>"})
        );
    }
}
