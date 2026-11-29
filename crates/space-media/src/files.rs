//! Files attached from a phone: kept in the thread's attachments folder under their own name
//! (in a folder named by their sha256, so two files of one name don't meet), and passed to the
//! agent as paths, as files attached on the computer are.

use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

/// Write `bytes` as `dir/files/<sha256>/<name>` unless it's there already.
pub fn save(bytes: &[u8], name: &str, dir: &Path) -> std::io::Result<PathBuf> {
    let sha: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    let name = clean_name(name);
    crate::images::write_once(&dir.join("files").join(&sha), &name, bytes)
}

/// A file name only: no folders, no control characters, not empty or hidden.
pub fn clean_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = base.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim().trim_start_matches('.');
    if clean.is_empty() { "file".into() } else { clean.chars().take(200).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_under_their_name_once() {
        let dir = tempfile::tempdir().unwrap();
        let a = save(b"hello", "../../etc/notes.md", dir.path()).unwrap();
        assert!(a.starts_with(dir.path().join("files")) && a.ends_with("notes.md"));
        assert_eq!(std::fs::read(&a).unwrap(), b"hello");
        assert_eq!(save(b"hello", "notes.md", dir.path()).unwrap(), a);
        // Another file of the same name doesn't replace it.
        let b = save(b"other", "notes.md", dir.path()).unwrap();
        assert_ne!(a, b);
        assert_eq!(clean_name(".hidden"), "hidden");
        assert_eq!(clean_name("a\u{7}b"), "ab");
        assert_eq!(clean_name("   "), "file");
    }
}
