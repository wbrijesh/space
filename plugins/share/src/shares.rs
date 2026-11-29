//! The threads that are shared, kept in `<spaceDir>/share/shares.json` (in memory only when
//! Space keeps nothing on disk).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// One shared thread: its gist, its link, when what the link shows was published, and the
/// gist's files (an update removes the ones that went).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub gist_id: String,
    pub owner: String,
    pub url: String,
    pub published_ms: u64,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    version: u32,
    shares: BTreeMap<String, Record>,
}

pub struct Shares {
    path: Option<PathBuf>,
    pub by_thread: BTreeMap<String, Record>,
}

impl Shares {
    /// Read `path` (a file that's missing or damaged reads as no shares; damaged is logged).
    pub fn load(path: Option<PathBuf>) -> Self {
        let by_thread = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<File>(&s).map_err(|e| eprintln!("share: ignoring a damaged shares.json: {e}")).ok())
            .map(|f| f.shares)
            .unwrap_or_default();
        Self { path, by_thread }
    }

    /// Write the file: to a temp file first, then renamed over it, so a crash never leaves half.
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let dir = path.parent().ok_or("no folder")?;
        std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't keep the link: {e}"))?;
        let json = serde_json::to_string_pretty(&File { version: 1, shares: self.by_thread.clone() }).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("Couldn't keep the link: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str) -> Record {
        Record { gist_id: id.into(), owner: "ada".into(), url: format!("https://v/t#ada/{id}"), published_ms: 1, files: vec!["thread.jsonl".into()] }
    }

    #[test]
    fn shares_survive_a_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("share/shares.json");
        let mut shares = Shares::load(Some(path.clone()));
        assert!(shares.by_thread.is_empty());
        shares.by_thread.insert("t1".into(), record("g1"));
        shares.save().unwrap();
        assert_eq!(Shares::load(Some(path.clone())).by_thread["t1"], record("g1"));
        assert!(!path.with_extension("json.tmp").exists());
        // Damaged: read as none (and logged), not a failure.
        std::fs::write(&path, "{not json").unwrap();
        assert!(Shares::load(Some(path)).by_thread.is_empty());
        // In memory: nothing written, nothing fails.
        let mut memory = Shares::load(None);
        memory.by_thread.insert("t1".into(), record("g1"));
        memory.save().unwrap();
    }
}
