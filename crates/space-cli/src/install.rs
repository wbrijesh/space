//! `space-cli --install` (Space ▸ Install Command Line Tool…, `just install-cli`): `space` in
//! `~/.local/bin`, a launcher that runs the `space-cli` in the build Space last switched to
//! (`<Space folder>/builds/current`), so it follows Space's updates; else this one.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

/// A line every launcher has: one that doesn't isn't replaced.
const MARK: &str = "# space: Space's command line tool";

/// Install the launcher; what to tell you.
pub fn install(home: &Path, space_dir: &Path) -> Result<String> {
    let me = std::env::current_exe().context("finding space-cli")?;
    let me = me.canonicalize().unwrap_or(me);
    let bin = home.join(".local/bin");
    let path = bin.join("space");
    if let Ok(existing) = std::fs::read_to_string(&path)
        && !existing.contains(MARK)
    {
        bail!("{} is there already and isn't Space's: move it away, then try again", path.display());
    }
    std::fs::create_dir_all(&bin).with_context(|| format!("making {}", bin.display()))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, launcher(&space_dir.join("builds/current"), &me))?;
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    std::fs::rename(&tmp, &path)?;
    let mut said = format!("Installed {}. Try `space help`.", path.display());
    if !on_path(&bin) {
        said.push_str(&format!(
            "\n\n{} isn't on your PATH. Add this to your shell's profile (~/.zshrc):\n  export PATH=\"$HOME/.local/bin:$PATH\"",
            bin.display()
        ));
    }
    Ok(said)
}

fn launcher(current: &Path, fallback: &Path) -> String {
    format!(
        "#!/bin/sh\n\
         {MARK}, installed by Space (Space ▸ Install Command Line Tool…).\n\
         # It runs the one in the build Space last switched to, so it follows Space's updates.\n\
         app=\"$(cat {current} 2>/dev/null)\"\n\
         cli=\"$app/Contents/Helpers/space-cli\"\n\
         [ -n \"$app\" ] && [ -x \"$cli\" ] || cli={fallback}\n\
         exec \"$cli\" \"$@\"\n",
        current = quote(current),
        fallback = quote(fallback),
    )
}

/// `path` in single quotes, for sh.
fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
}

/// Whether your shell finds commands in `bin`: this process's PATH from a terminal; from the app
/// (whose PATH is macOS's minimal one), your login shell's.
fn on_path(bin: &Path) -> bool {
    let has = |path: &str| std::env::split_paths(path).any(|p| p == bin);
    if std::io::stdout().is_terminal() || std::io::stderr().is_terminal() {
        return std::env::var("PATH").is_ok_and(|p| has(&p));
    }
    login_path().is_some_and(|p| has(&p))
}

/// PATH as your interactive login shell sets it, if it says within a few seconds.
fn login_path() -> Option<String> {
    let shell = std::env::var_os("SHELL").map(PathBuf::from).unwrap_or_else(|| "/bin/zsh".into());
    let mut child = std::process::Command::new(shell)
        .args(["-ilc", "printf '\\n%s' \"$PATH\""])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        if child.try_wait().ok()?.is_some() {
            break;
        }
        if started.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut out = String::new();
    std::io::Read::read_to_string(&mut child.stdout.take()?, &mut out).ok()?;
    // What the profile printed comes first; the PATH is the last line.
    out.lines().last().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launcher_runs_the_current_build_else_this_one() {
        let tmp = tempfile::tempdir().unwrap();
        let fallback = tmp.path().join("fallback");
        std::fs::write(&fallback, "#!/bin/sh\necho fallback \"$@\"\n").unwrap();
        let current = tmp.path().join("current");
        let script = tmp.path().join("space");
        std::fs::write(&script, launcher(&current, &fallback)).unwrap();
        use std::os::unix::fs::PermissionsExt as _;
        for f in [&script, &fallback] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let run = || String::from_utf8(std::process::Command::new(&script).args(["a b", "c"]).output().unwrap().stdout).unwrap();
        // No current build: this one.
        assert_eq!(run(), "fallback a b c\n");
        // The current build's.
        let helpers = tmp.path().join("Space it's.app/Contents/Helpers");
        std::fs::create_dir_all(&helpers).unwrap();
        std::fs::write(helpers.join("space-cli"), "#!/bin/sh\necho current \"$@\"\n").unwrap();
        std::fs::set_permissions(helpers.join("space-cli"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(&current, format!("{}\n", tmp.path().join("Space it's.app").display())).unwrap();
        assert_eq!(run(), "current a b c\n");
    }
}
