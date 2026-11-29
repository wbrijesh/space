//! What a message carries besides its text, kept in its thread's attachments folder: pictures
//! (normalized with macOS ImageIO, [`images`]), long pastes ([`texts`]) and files ([`files`]).
//! The app saves what you attach on the computer; the server saves what a phone uploads, the same
//! way, so the agent and the transcript see them alike.

pub mod files;
pub mod images;
pub mod texts;
