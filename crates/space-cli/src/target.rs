//! Which folder and prompt `space`'s words mean.
//!
//! - No words: here.
//! - The first word names a folder that exists: that folder; the rest is the prompt.
//! - Otherwise every word is the prompt, here. A first word that looks like a path but isn't a
//!   folder (`~/projcts/site`, `./src/main.rs`) is an error instead: a typo isn't sent to an
//!   agent as a message.
//! - Words after `--` are always the prompt (`space -- docs` sends "docs").

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

#[derive(Debug, PartialEq, Eq)]
pub struct Target {
    pub dir: PathBuf,
    pub prompt: Option<String>,
}

pub fn resolve(words: &[String], after_dashes: &[String], cwd: &Path, home: &Path) -> Result<Target> {
    let mut dir = cwd.to_path_buf();
    let mut rest = words;
    if let Some(first) = words.first() {
        let path = expand(first, cwd, home);
        if path.is_dir() {
            dir = path;
            rest = &words[1..];
        } else if looks_like_path(first) {
            if path.exists() {
                bail!("{first} is a file, not a folder");
            }
            bail!("no folder {first}");
        }
    }
    let dir = dir.canonicalize().unwrap_or(dir);
    let prompt = rest.iter().chain(after_dashes).map(String::as_str).collect::<Vec<_>>().join(" ");
    let prompt = Some(prompt).filter(|p| !p.trim().is_empty());
    Ok(Target { dir, prompt })
}

/// Why Space won't make a project in `dir`, if it won't: your home folder and `/` hold
/// everything, so an agent there works on all of it (and it's usually a terminal that hasn't
/// `cd`ed anywhere yet).
pub fn refused(dir: &Path, home: &Path) -> Option<&'static str> {
    if dir == home {
        Some("your home folder")
    } else if dir.parent().is_none() {
        Some("the root of your disk")
    } else {
        None
    }
}

/// `~` and `~/…` from `home`, else relative to `cwd`.
fn expand(word: &str, cwd: &Path, home: &Path) -> PathBuf {
    match word.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') => home.join(&rest[1..]),
        _ => cwd.join(word),
    }
}

/// One word that reads as a path: it starts with `/`, `~` or `.`, or has a `/` in it.
fn looks_like_path(word: &str) -> bool {
    !word.contains(char::is_whitespace) && (word.starts_with(['/', '~', '.']) || word.contains('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
    }

    struct Tree {
        _tmp: tempfile::TempDir,
        home: PathBuf,
        cwd: PathBuf,
    }

    /// home/{project/{src/, main.rs}, other/}; working in home/project.
    fn tree() -> Tree {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(home.join("project/src")).unwrap();
        std::fs::create_dir_all(home.join("other")).unwrap();
        std::fs::write(home.join("project/main.rs"), "").unwrap();
        let cwd = home.join("project");
        Tree { _tmp: tmp, home, cwd }
    }

    fn go(t: &Tree, w: &[&str], after: &[&str]) -> Result<Target> {
        resolve(&words(w), &words(after), &t.cwd, &t.home)
    }

    #[test]
    fn nothing_is_here() {
        let t = tree();
        assert_eq!(go(&t, &[], &[]).unwrap(), Target { dir: t.cwd.clone(), prompt: None });
    }

    #[test]
    fn a_folder_first_then_the_prompt() {
        let t = tree();
        assert_eq!(go(&t, &["src"], &[]).unwrap(), Target { dir: t.cwd.join("src"), prompt: None });
        assert_eq!(go(&t, &["~/other", "fix", "it"], &[]).unwrap(), Target { dir: t.home.join("other"), prompt: Some("fix it".into()) });
        assert_eq!(go(&t, &["..", "look around"], &[]).unwrap(), Target { dir: t.home.clone(), prompt: Some("look around".into()) });
        assert_eq!(go(&t, &["~"], &[]).unwrap().dir, t.home);
    }

    #[test]
    fn anything_else_is_the_prompt_here() {
        let t = tree();
        assert_eq!(go(&t, &["fix the flaky test"], &[]).unwrap(), Target { dir: t.cwd.clone(), prompt: Some("fix the flaky test".into()) });
        // Unquoted words are one prompt.
        assert_eq!(go(&t, &["fix", "the", "test"], &[]).unwrap().prompt.as_deref(), Some("fix the test"));
        // A sentence with a path in it is a prompt.
        assert_eq!(go(&t, &["look at src/nope.rs please"], &[]).unwrap().prompt.as_deref(), Some("look at src/nope.rs please"));
    }

    #[test]
    fn a_path_that_isnt_a_folder_is_an_error_not_a_prompt() {
        let t = tree();
        assert_eq!(go(&t, &["~/projcts/site"], &[]).unwrap_err().to_string(), "no folder ~/projcts/site");
        assert_eq!(go(&t, &["./nope", "do it"], &[]).unwrap_err().to_string(), "no folder ./nope");
        assert_eq!(go(&t, &["./main.rs"], &[]).unwrap_err().to_string(), "./main.rs is a file, not a folder");
    }

    #[test]
    fn after_dashes_is_always_the_prompt() {
        let t = tree();
        assert_eq!(go(&t, &[], &["src"]).unwrap(), Target { dir: t.cwd.clone(), prompt: Some("src".into()) });
        assert_eq!(go(&t, &["~/other"], &["-v", "is", "broken"]).unwrap(), Target { dir: t.home.join("other"), prompt: Some("-v is broken".into()) });
    }

    #[test]
    fn home_and_root_are_refused() {
        let t = tree();
        assert!(refused(&t.home, &t.home).is_some());
        assert!(refused(Path::new("/"), &t.home).is_some());
        assert!(refused(&t.cwd, &t.home).is_none());
    }
}
