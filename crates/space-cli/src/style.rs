//! A little color in what `space` prints, when it prints to a terminal and `NO_COLOR` isn't set.

use std::io::IsTerminal as _;
use std::sync::OnceLock;

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()) && std::io::stdout().is_terminal())
}

fn paint(code: &str, text: &str) -> String {
    if on() { format!("\x1b[{code}m{text}\x1b[0m") } else { text.to_string() }
}

pub fn bold(text: &str) -> String {
    paint("1", text)
}

pub fn dim(text: &str) -> String {
    paint("2", text)
}

pub fn green(text: &str) -> String {
    paint("32", text)
}

pub fn yellow(text: &str) -> String {
    paint("33", text)
}

pub fn cyan(text: &str) -> String {
    paint("36", text)
}

/// Gray italics: what you fill in, in help.
pub fn muted_italic(text: &str) -> String {
    paint("3;90", text)
}

/// `~/projects/site` for a folder under your home folder.
pub fn folder(dir: &std::path::Path, home: &std::path::Path) -> String {
    match dir.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => dir.display().to_string(),
    }
}

/// "just now", "5 min ago", "3 h ago", "2 days ago".
pub fn ago(ms: u64, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(ms) / 1000;
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        86400..172800 => "yesterday".into(),
        _ => format!("{} days ago", s / 86400),
    }
}

/// "3 h 12 min", "12 min", "40 s".
pub fn uptime(s: u64) -> String {
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn folders_under_home_are_short() {
        let home = Path::new("/Users/me");
        assert_eq!(folder(Path::new("/Users/me/code/site"), home), "~/code/site");
        assert_eq!(folder(home, home), "~");
        assert_eq!(folder(Path::new("/tmp/x"), home), "/tmp/x");
    }

    #[test]
    fn times_read_naturally() {
        let now = 1_000_000_000;
        assert_eq!(ago(now - 5_000, now), "just now");
        assert_eq!(ago(now - 5 * 60_000, now), "5 min ago");
        assert_eq!(ago(now - 3 * 3_600_000, now), "3 h ago");
        assert_eq!(ago(now - 30 * 3_600_000, now), "yesterday");
        assert_eq!(ago(now - 5 * 86_400_000, now), "5 days ago");
        assert_eq!(uptime(40), "40 s");
        assert_eq!(uptime(3 * 3600 + 12 * 60), "3 h 12 min");
    }
}
