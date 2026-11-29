//! Long pastes: plain text of more than [`LONG_PASTE`] characters becomes a "Pasted text"
//! attachment instead of going into the message, kept as `<sha256>.txt`; the agent gets the text
//! inline.

use std::path::Path;

use sha2::{Digest as _, Sha256};
use space_core::TextRef;

/// Longer pastes (in characters) become attachments.
pub const LONG_PASTE: usize = 4096;

/// Whether pasted text is long enough to become an attachment.
pub fn is_long(text: &str) -> bool {
    text.len() > LONG_PASTE && text.chars().nth(LONG_PASTE).is_some()
}

/// Lowercase hex sha256 of the text's UTF-8 bytes.
pub fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Write `text` into `dir` as `<sha256>.txt` unless it's already there.
pub fn save(text: &str, dir: &Path) -> std::io::Result<TextRef> {
    let path = crate::images::write_once(dir, &format!("{}.txt", sha256(text)), text.as_bytes())?;
    Ok(TextRef { path, mime: "text/plain".into(), chars: text.chars().count() as u64 })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    #[test]
    fn only_pastes_over_4096_characters_are_long() {
        assert!(!is_long(&"a".repeat(LONG_PASTE)));
        assert!(is_long(&"a".repeat(LONG_PASTE + 1)));
        // Characters, not bytes: 4096 two-byte characters are 8192 bytes, and not long.
        assert!(!is_long(&"é".repeat(LONG_PASTE)));
        assert!(is_long(&"é".repeat(LONG_PASTE + 1)));
        assert!(!is_long(""));
    }

    #[test]
    fn saved_once_by_its_hash() {
        let text = "é".repeat(5000);
        let dir = tempfile::tempdir().unwrap();
        let r = save(&text, dir.path()).unwrap();
        assert_eq!(r, TextRef { path: dir.path().join(format!("{}.txt", sha256(&text))), mime: "text/plain".into(), chars: 5000 });
        assert_eq!(std::fs::read_to_string(&r.path).unwrap(), text);
        assert_eq!(std::fs::metadata(&r.path).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(save(&text, dir.path()).unwrap().path, r.path);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
