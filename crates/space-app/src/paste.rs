//! Long pastes. Plain text of more than `space_media::texts::LONG_PASTE` characters pasted into
//! the composer doesn't go into the input: it becomes a "Pasted text" attachment. It's kept in the
//! thread's attachments folder as `<sha256>.txt` when sent, and the agent gets the text inline.

use std::path::Path;

use gpui::SharedString;
use space_core::TextRef;
pub use space_media::texts::is_long;

/// A long paste in a draft or a queued message.
#[derive(Clone, Debug)]
pub struct Paste {
    pub text: SharedString,
    pub chars: u64,
}

impl Paste {
    pub fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self { chars: text.chars().count() as u64, text }
    }
}

/// Write the paste into `dir` as `<sha256>.txt` unless it's already there.
pub fn save(p: &Paste, dir: &Path) -> std::io::Result<TextRef> {
    space_media::texts::save(&p.text, dir)
}

/// Save a message's pastes and images (in the background, before it's sent).
pub fn save_all(images: &[crate::images::Prepared], pastes: &[Paste], dir: &Path) -> std::io::Result<(Vec<space_core::ImageRef>, Vec<TextRef>)> {
    let images = images.iter().map(|i| crate::images::save(i, dir)).collect::<std::io::Result<_>>()?;
    let texts = pastes.iter().map(|p| save(p, dir)).collect::<std::io::Result<_>>()?;
    Ok((images, texts))
}
