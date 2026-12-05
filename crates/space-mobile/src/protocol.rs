//! JSON-RPC 2.0 after the [`crate::hello`]: requests with named params, camelCase throughout.
//!
//! A connection first pairs ([`PAIR`]: the code the Mac shows, for a token) or signs in
//! ([`SIGN_IN`]: with that token). Nothing else is answered before. Then the app reads the thread
//! list ([`THREADS`]) and opens threads ([`OPEN`]) to follow them; the server notifies the list
//! ([`THREADS_CHANGED`]) and each open thread's view ([`THREAD_CHANGED`]) whenever they change.
//!
//! Every request that changes something can be sent again safely: the app sends one again when
//! the connection dropped before its answer came. [`SEND`] carries the message's own id for that.

use serde::{Deserialize, Serialize};

use crate::view::{ThreadView, ViewChange};

// ----- methods -----------------------------------------------------------------------------------

/// [`PairParams`] → [`Paired`].
pub const PAIR: &str = "pair";
/// [`SignInParams`] → [`SignedIn`].
pub const SIGN_IN: &str = "signIn";
/// `null` → [`ThreadList`]; from then on [`THREADS_CHANGED`] sends it again as it changes.
pub const THREADS: &str = "threads";
/// [`ThreadRef`] → [`ThreadView`]: and follow it ([`THREAD_CHANGED`]) until [`CLOSE`].
pub const OPEN: &str = "open";
/// [`ThreadRef`] → `null`: stop following it.
pub const CLOSE: &str = "close";
/// [`NewThreadParams`] → [`ThreadRow`]: a new thread, not listed until its first message.
pub const NEW_THREAD: &str = "newThread";
/// [`SendParams`] → [`Sent`].
pub const SEND: &str = "send";
/// [`ThreadRef`] → [`Vec<crate::view::QueuedMessage>`]: stop the running turn. The messages that
/// were waiting for it come back, for the composer (as on the Mac).
pub const STOP: &str = "stop";
/// [`UnqueueParams`] → `null`: take back a waiting message.
pub const UNQUEUE: &str = "unqueue";
/// [`AnswerParams`] → `null`.
pub const ANSWER: &str = "answer";
/// [`UpdateParams`] → `null`.
pub const UPDATE: &str = "update";
/// [`ConfigureParams`] → `null`.
pub const CONFIGURE: &str = "configure";
/// `{}` → [`Vec<Project>`]: folders threads worked in, for a new thread.
pub const PROJECTS: &str = "projects";
/// [`SearchParams`] → [`SearchResults`]: the saved threads matching, as the Mac's thread search
/// finds them (`space_core::search`).
pub const SEARCH: &str = "search";
/// `{}` → `null`: is the connection alive? (The app asks when it comes back to the front.)
pub const PING: &str = "ping";
/// [`UploadStart`] → [`UploadStarted`]: an attachment for a thread's next message, sent in chunks.
pub const UPLOAD_START: &str = "uploadStart";
/// [`UploadChunk`] → `null`: the next chunk, in order.
pub const UPLOAD_CHUNK: &str = "uploadChunk";
/// [`UploadRef`] → [`crate::view::Attachment`]: all of it came; it's kept, and a message can carry it
/// ([`SendParams::attachments`]).
pub const UPLOAD_FINISH: &str = "uploadFinish";
/// [`FetchParams`] → [`Fetched`]: a chunk of an attachment of a message in an open thread (a
/// thumbnail of a picture, or the whole of it).
pub const FETCH: &str = "fetch";

/// [`ApplyUpdateParams`] → `null`: switch the Mac to its new build ([`MacUpdate`]), as its
/// update notice does. Refused ([`codes::CANT_NOW`]) unless that build is the one ready, so one
/// sent again after the switch does nothing.
pub const APPLY_UPDATE: &str = "applyUpdate";

/// The most a chunk carries, before base64 (a message stays well under the 1 MB a connection
/// takes).
pub const CHUNK: u32 = 512 * 1024;

// ----- notifications from the server -------------------------------------------------------------

/// [`ThreadList`]: the list changed (sent whole; it's small).
pub const THREADS_CHANGED: &str = "threadsChanged";
/// [`ThreadChanged`]: an open thread's view changed.
pub const THREAD_CHANGED: &str = "threadChanged";
/// [`UpdateChanged`]: the Mac's new build changed (found, ready, switching, failed, gone), or
/// how many threads are working (what an Agent update would stop).
pub const UPDATE_CHANGED: &str = "updateChanged";

// ----- errors ------------------------------------------------------------------------------------

/// Error codes besides JSON-RPC's own.
pub mod codes {
    /// Pair or sign in first.
    pub const NOT_SIGNED_IN: i64 = -32010;
    /// The pairing code is wrong, used or expired.
    pub const BAD_CODE: i64 = -32011;
    /// The token isn't this Mac's (never paired, or removed on the Mac).
    pub const UNKNOWN_DEVICE: i64 = -32012;
    /// No such thread (deleted, or never sent anything and gone).
    pub const NO_THREAD: i64 = -32013;
    /// The thread can't take that now (a message while it's being set up, say); the message says why.
    pub const CANT_NOW: i64 = -32014;
    /// Too many tries: wait before pairing again.
    pub const SLOW_DOWN: i64 = -32015;
    /// The attachment is too big, or not something that can be sent.
    pub const NOT_ACCEPTED: i64 = -32016;
}

// ----- pairing and signing in --------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PairParams {
    /// The code the Mac shows (in its QR code, or typed).
    pub code: String,
    /// What the Mac lists the phone as ("iPhone", from the app).
    pub device_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Paired {
    /// Signs in from now on ([`SIGN_IN`]). Kept on the phone; the Mac keeps only its hash.
    pub token: String,
    /// The Mac's name, to list it by on the phone.
    pub mac_name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SignInParams {
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SignedIn {
    pub mac_name: String,
    /// What the agent offers, for the model and effort pickers.
    pub agent: AgentOffer,
    /// The Mac's new build, if there is one ([`UPDATE_CHANGED`] follows it).
    pub update: Option<MacUpdate>,
}

// ----- updates -----------------------------------------------------------------------------------

/// A new build of Space on the Mac, as its update notice shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct MacUpdate {
    /// Its version ("e4f5a6b", or "0.1.9").
    pub version: String,
    pub stage: UpdateStage,
    /// What switching to it costs (once ready).
    pub kind: Option<UpdateKind>,
    /// It waits for every thread to finish before restarting (Restart when idle).
    pub waiting_for_idle: bool,
    /// Threads working now: what an Agent update would stop.
    pub working: u32,
    /// Why it isn't ready (didn't build, or was switched to and went back).
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum UpdateStage {
    /// Being built or downloaded.
    Getting,
    Ready,
    /// The Mac is switching to it now: the connection drops, and comes back on the new build.
    Switching,
    Failed,
}

/// What switching costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum UpdateKind {
    /// Only the Mac's window relaunches. Nothing stops; phones stay connected.
    App,
    /// The server restarts. Nothing stops; phones reconnect.
    Server,
    /// Agents restart, so working threads stop (or it waits until none is working).
    Agent,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ApplyUpdateParams {
    /// [`MacUpdate::version`]: the build the phone showed.
    pub version: String,
    /// An Agent update: once no thread is working, instead of now. While it waits, `false`
    /// restarts at once.
    pub when_idle: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UpdateChanged {
    pub update: Option<MacUpdate>,
}

/// The models and efforts the agent offers ([`ConfigureParams`] picks from them).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AgentOffer {
    pub models: Vec<Choice>,
    pub efforts: Vec<Choice>,
}

/// One choice in a picker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Choice {
    pub id: String,
    /// As the Mac shows it ("Opus 5.5", "Medium").
    pub label: String,
}

// ----- the thread list ---------------------------------------------------------------------------

/// The sidebar, laid out as the Mac's (`space_core::sidebar`): the inbox's pinned threads, then
/// the inbox by project (pinned threads again under theirs), then Done by project. Projects come
/// alphabetically with `~` last; a phone puts the ones it pinned first and collapses projects
/// itself. Threads are newest first in each project: the inbox's by when their first message
/// went, Done's by when they were done.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadList {
    pub pinned: Vec<ThreadRow>,
    pub inbox: Vec<ProjectGroup>,
    pub done: Vec<ProjectGroup>,
}

/// A project and its threads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ProjectGroup {
    /// Its folder: what new threads in it start in, and what a phone keeps pins and collapse by.
    pub path: String,
    /// The folder's name (`~` for home).
    pub name: String,
    /// The folder it's in, when another project listed has the same name.
    pub parent: Option<String>,
    pub threads: Vec<ThreadRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadRow {
    pub id: String,
    pub title: String,
    pub pinned: bool,
    /// When it was marked done (Unix ms); `None`: in the inbox.
    pub done_ms: Option<u64>,
    pub icon: RowIcon,
}

/// What a row shows on its right, as the Mac's sidebar: the most pressing of paused > waiting for
/// you > working > a new error > a new reply ("new": since this phone last had it open). A thread
/// open on the phone shows no dots (you're looking at it), only work and pauses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum RowIcon {
    #[default]
    None,
    Working,
    NeedsYou,
    Paused,
    Unread,
    Error,
}

// ----- one thread --------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadRef {
    pub thread_id: String,
}

/// What an open thread's view became.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadChanged {
    pub thread_id: String,
    pub change: ViewChange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct NewThreadParams {
    /// One of [`PROJECTS`]'s paths.
    pub project: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SearchParams {
    pub query: String,
    /// Done threads too.
    pub done: bool,
}

/// The threads that matched, by project as the list groups them (a phone puts its pinned
/// projects first), the inbox's before done ones in each.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SearchResults {
    pub groups: Vec<SearchGroup>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SearchGroup {
    pub path: String,
    pub name: String,
    pub parent: Option<String>,
    pub threads: Vec<SearchRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SearchRow {
    pub id: String,
    pub title: String,
    pub done: bool,
    /// The line it matched in, when that isn't its title.
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Project {
    /// As [`NewThreadParams::project`] takes it.
    pub path: String,
    /// With `~` for home.
    pub label: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SendParams {
    pub thread_id: String,
    /// The message's id, made by the app (a UUID). A message sent twice with one id is sent once.
    pub message_id: String,
    pub text: String,
    /// Uploads it carries ([`UPLOAD_FINISH`]ed for this thread), in order.
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub attachments: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Sent {
    /// It waits for the running turn to end (it's in the view's `queued` until then).
    pub queued: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UnqueueParams {
    pub thread_id: String,
    pub message_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct AnswerParams {
    pub thread_id: String,
    /// The view's [`crate::view::Block::Permission`] `requestId`.
    pub request_id: u64,
    /// One of its options; `None`: dismiss it (the call doesn't run).
    pub option_id: Option<String>,
}

/// Changes to a thread's summary; what's absent stays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UpdateParams {
    pub thread_id: String,
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub pinned: Option<bool>,
    /// `true`: mark it done (its turn stops); `false`: reopen it.
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub done: Option<bool>,
    /// A name of your own (as ⌘R on the Mac).
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub title: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ConfigureParams {
    pub thread_id: String,
    /// One of [`AgentOffer::models`].
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub model: Option<String>,
    /// One of [`AgentOffer::efforts`].
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    pub effort: Option<String>,
}

/// What an attachment is, for what's done with it on the computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum AttachmentKind {
    /// A picture: normalized as on the computer (upright, at most 1568 px, no metadata).
    Image,
    /// A long paste: the agent gets the text inline.
    Text,
    /// Any other file: the agent gets its path.
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UploadStart {
    pub thread_id: String,
    pub kind: AttachmentKind,
    pub name: String,
    pub mime: String,
    /// Bytes, all of it.
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UploadStarted {
    pub upload_id: String,
    /// Chunks are this many bytes (the last one fewer).
    pub chunk: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UploadChunk {
    pub upload_id: String,
    /// Where it goes: chunks come in order, and one sent again (after a reconnect) is taken once.
    pub offset: u64,
    /// Base64.
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct UploadRef {
    pub upload_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct FetchParams {
    pub thread_id: String,
    /// The view's [`crate::view::Attachment::id`].
    pub attachment_id: String,
    /// A picture's thumbnail (about 320 px) instead of the whole of it.
    pub thumbnail: bool,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Fetched {
    pub mime: String,
    /// Bytes, all of it.
    pub size: u64,
    pub offset: u64,
    /// Base64, at most [`CHUNK`] bytes.
    pub data: String,
}

/// The full thread when opened.
pub type Opened = ThreadView;
