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
/// [`ThreadsParams`] → [`ThreadList`].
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
/// `{}` → `null`: is the connection alive? (The app asks when it comes back to the front.)
pub const PING: &str = "ping";

// ----- notifications from the server -------------------------------------------------------------

/// [`ThreadList`]: the list changed (sent whole; it's small).
pub const THREADS_CHANGED: &str = "threadsChanged";
/// [`ThreadChanged`]: an open thread's view changed.
pub const THREAD_CHANGED: &str = "threadChanged";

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadsParams {
    /// The phone's time zone, minutes ahead of UTC: the list's date headers are by its days.
    /// Also used for [`THREADS_CHANGED`] on this connection.
    pub utc_offset_minutes: i32,
}

/// The sidebar, as the Mac shows it: open threads (pinned first, then newest first) and done
/// ones (last done first), each with the date header of the section it starts, if any.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadList {
    pub open: Vec<ThreadRow>,
    pub done: Vec<ThreadRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadRow {
    pub id: String,
    pub title: String,
    /// The folder it works in, with `~` for home.
    pub project: String,
    /// The folder's name.
    pub project_name: String,
    /// The date section this row starts ("Today", "Pinned", "October"), if it starts one.
    pub header: Option<String>,
    pub pinned: bool,
    /// When it was marked done (Unix ms); `None`: open.
    pub done_ms: Option<u64>,
    /// A turn is running.
    pub running: bool,
    /// It waits for an answer to a permission request.
    pub needs_you: bool,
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

/// The full thread when opened.
pub type Opened = ThreadView;
