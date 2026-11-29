//! The first message each way, before anything else. **Never change these**: every build of the
//! phone app's loader, past and future, sends [`Hello`] and reads [`Welcome::protocol`] to choose
//! the build to load. New fields may be added to [`Welcome`]; none may be removed or renamed.

use serde::{Deserialize, Serialize};

/// The value of [`Hello::space`] and [`Welcome::space`].
pub const HELLO: &str = "hello";

/// The app's first message: `{"space":"hello"}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Hello {
    pub space: String,
}

/// The server's answer, sent to anyone who says hello: nothing in it is private.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Welcome {
    pub space: String,
    /// The [`crate::MOBILE_PROTOCOL`] this Mac speaks.
    pub protocol: u32,
    /// Space's build on this Mac ("0.1.7", or a commit for a development build).
    pub build: String,
    /// A newer build of Space is ready on this Mac (the app suggests switching to it).
    pub update_ready: bool,
}
