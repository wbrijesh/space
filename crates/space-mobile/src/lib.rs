//! What Space's phone app and the Space server say to each other, and the server's view of a
//! thread for it.
//!
//! The phone app is a web app hosted apart from any Mac (`space.brijesh.dev`). It talks to the
//! user's own Mac directly, over Tailscale: a WebSocket to the Mac's `*.ts.net` name, which
//! `tailscale serve` passes to the server on `127.0.0.1`. Each message is one JSON text frame.
//!
//! - **The hello** ([`hello`]) comes first and never changes, in any version: the app's loader
//!   asks which protocol the Mac speaks and loads the build of the app made for it. Each build
//!   speaks exactly one [`MOBILE_PROTOCOL`], so it never has to handle another.
//! - **Then JSON-RPC 2.0** with named params ([`protocol`]): pairing or signing in, then the
//!   thread list, a thread's view and what can be done in it. The server sends the list and the
//!   open threads' views again as they change.
//!
//! The server works out what a thread shows ([`view`]) with the same rules as the app's
//! transcript (`space_core::sections`, `space_core::format`), so the phone only draws it.
//!
//! The TypeScript types the app uses are generated from these (`src/typescript.rs`), and a test
//! fails if their shape changes while [`MOBILE_PROTOCOL`] doesn't.

pub mod hello;
pub mod protocol;
pub mod view;

#[cfg(test)]
mod typescript;

/// The version of [`protocol`] and [`view`]: what a build of the phone app is made for. Bumped
/// with any change to what goes over the wire (the test in `src/typescript.rs` insists).
pub const MOBILE_PROTOCOL: u32 = 2;
