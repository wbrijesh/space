//! Pure presentation helpers: friendly names, path/branch labels, thread titles and previews.

use std::path::{Path, PathBuf};

use crate::protocol::ModelInfo;
use crate::{SessionState, TranscriptItem};

/// "Opus 5.5" for `claude-opus-5-5` / "Claude Opus 5.5": drop the vendor prefix and any
/// "(latest)" suffix from the provider's display name, else derive it from the id.
pub fn model_label(id: &str, info: Option<&ModelInfo>) -> String {
    if let Some(name) = info.and_then(|m| m.name.as_deref()) {
        let name = name.trim();
        let name = name.strip_suffix("(latest)").unwrap_or(name).trim_end();
        let name = name.strip_prefix("Claude ").unwrap_or(name);
        if !name.is_empty() {
            return name.to_string();
        }
    }
    // claude-opus-5-5 -> Opus 5.5; other ids: capitalized words, version digits joined by '.'.
    let id = id.strip_prefix("claude-").unwrap_or(id);
    let mut words: Vec<String> = Vec::new();
    let mut version: Vec<&str> = Vec::new();
    for part in id.split(['-', '_']) {
        if !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()) && part.len() < 4 {
            version.push(part);
        } else if !part.is_empty() {
            let mut chars = part.chars();
            let first = chars.next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
            words.push(first + chars.as_str());
        }
    }
    if !version.is_empty() {
        words.push(version.join("."));
    }
    words.join(" ")
}

/// "medium" -> "Medium", "xhigh" -> "Extra high".
pub fn effort_label(level: &str) -> String {
    match level {
        "xhigh" => "Extra high".into(),
        "off" => "No thinking".into(),
        _ => {
            let mut chars = level.chars();
            chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
        }
    }
}

/// `/Users/me/projects/space` -> `~/projects/space`.
pub fn abbreviate_home(path: &Path) -> String {
    if let Some(home) = dirs_home()
        && let Ok(rest) = path.strip_prefix(&home)
    {
        return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
    }
    path.display().to_string()
}

pub fn dirs_home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Last path component (the project name).
pub fn dir_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// The project a folder is part of: the nearest git repository at or above it, or the folder
/// itself when there's none. A worktree belongs to its repository's project (it's that code, on
/// another branch). The search stops below `home`, so a home folder kept as a repository
/// (dotfiles) doesn't make everything under it one project; `home` itself is its own project.
pub fn project_root(dir: &Path, home: Option<&Path>) -> PathBuf {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        if home == Some(d) && d != dir {
            break;
        }
        let dot_git = d.join(".git");
        if dot_git.is_dir() {
            return d.to_path_buf();
        }
        if dot_git.is_file() {
            return worktree_main(d, &dot_git).unwrap_or_else(|| d.to_path_buf());
        }
        cur = d.parent();
    }
    dir.to_path_buf()
}

/// [`project_root`] under the user's home folder.
pub fn project_of(dir: &Path) -> PathBuf {
    project_root(dir, dirs_home().as_deref())
}

/// A linked worktree's main repository: its `.git` file says `gitdir: <repo>/.git/worktrees/<name>`.
/// `None` for anything else with a `.git` file (a submodule is a project of its own).
fn worktree_main(dir: &Path, dot_git: &Path) -> Option<PathBuf> {
    let text = std::fs::read_to_string(dot_git).ok()?;
    let gitdir = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
    let gitdir = if gitdir.is_absolute() { gitdir } else { dir.join(gitdir) };
    let worktrees = gitdir.parent()?;
    let repo_git = worktrees.parent()?;
    (worktrees.file_name()? == "worktrees" && repo_git.file_name()? == ".git").then(|| repo_git.parent().map(Path::to_path_buf)).flatten()
}

/// Current git branch of the repository containing `dir` (short sha when detached).
pub fn git_branch(dir: &Path) -> Option<String> {
    let mut cur = Some(dir);
    while let Some(d) = cur {
        let dot_git = d.join(".git");
        let git_dir = if dot_git.is_dir() {
            Some(dot_git)
        } else if dot_git.is_file() {
            // Worktrees / submodules: `gitdir: <path>`.
            let text = std::fs::read_to_string(&dot_git).ok()?;
            let p = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
            Some(if p.is_absolute() { p } else { d.join(p) })
        } else {
            None
        };
        if let Some(git_dir) = git_dir {
            let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
            let head = head.trim();
            return Some(match head.strip_prefix("ref: refs/heads/") {
                Some(branch) => branch.to_string(),
                None => head.chars().take(7).collect(),
            });
        }
        cur = d.parent();
    }
    None
}

/// Collapse whitespace into single spaces.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Thread title: the first user message, first non-empty line.
pub fn thread_title(state: &SessionState) -> Option<String> {
    state.items.iter().find_map(|i| match i {
        TranscriptItem::User { text, .. } => {
            text.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| truncate_chars(l, 120))
        }
        _ => None,
    })
}

/// What the sidebar shows under a thread title.
#[derive(Debug, Clone, PartialEq)]
pub enum Preview {
    /// Latest assistant text.
    Text(String),
    Working(Option<String>),
    NeedsInput,
    Error(String),
    Empty,
}

pub fn thread_preview(state: &SessionState) -> Preview {
    if state.pending_permission().is_some() {
        return Preview::NeedsInput;
    }
    if state.running {
        let tool = state.items.iter().rev().find_map(|i| match i {
            TranscriptItem::Tool(t) if t.status == crate::ToolStatus::InProgress => Some(tool_parts(&t.title)),
            _ => None,
        });
        return Preview::Working(tool.map(|(name, detail)| one_line(&format!("{name} {detail}"))));
    }
    // An error after the last user message wins.
    for item in state.items.iter().rev() {
        match item {
            TranscriptItem::Error(e) => return Preview::Error(truncate_chars(&one_line(&clean_error(e)), 200)),
            TranscriptItem::Agent(t) => {
                let plain = strip_markdown(t);
                if !plain.is_empty() {
                    return Preview::Text(truncate_chars(&plain, 220));
                }
            }
            TranscriptItem::User { .. } => break,
            _ => {}
        }
    }
    Preview::Empty
}

/// The readable part of a host error: without the `session/prompt failed:` wrapper and
/// the plugin stderr tail.
pub fn clean_error(message: &str) -> String {
    let main = message.split("\nplugin stderr:").next().unwrap_or(message).trim();
    let main = main.strip_prefix("session/prompt failed: ").unwrap_or(main);
    let main = main.strip_prefix("Internal error: ").unwrap_or(main);
    main.trim().trim_matches('"').to_string()
}

/// Rough markdown → plain text for one-line previews.
pub fn strip_markdown(text: &str) -> String {
    let mut out = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code || l.is_empty() {
            continue;
        }
        let l = l.trim_start_matches(['#', '>', ' ']);
        let l = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).unwrap_or(l);
        out.push(l.replace(['*', '`'], ""));
    }
    one_line(&out.join(" "))
}

pub fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// Tool titles like `bash: ls -la` → ("Bash", "ls -la") and `web search: q` → ("Web search", "q");
/// other titles → (title, ""). A name is one or two words, not a path.
pub fn tool_parts(title: &str) -> (String, String) {
    match title.split_once(": ") {
        Some((name, detail)) if !name.is_empty() && name.split(' ').count() <= 2 && !name.contains(['/', '\\']) => {
            let mut chars = name.chars();
            let name = chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
            (name, detail.to_string())
        }
        _ => (title.to_string(), String::new()),
    }
}

/// Context-ring tooltip: "Context: 18.2k / 1M tokens · 2%".
pub fn context_usage(tokens: u64, window: Option<u64>) -> String {
    match window {
        Some(window) if window > 0 => {
            let pct = tokens as f64 / window as f64 * 100.;
            let pct = if tokens > 0 && pct < 1. { "<1%".to_string() } else { format!("{pct:.0}%") };
            format!("Context: {} / {} tokens · {pct}", compact_tokens(tokens), compact_tokens(window))
        }
        _ => "Context usage not reported yet".to_string(),
    }
}

/// 18234 → "18.2k", 1000000 → "1M".
pub fn compact_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        let v = n as f64 / 1_000_000.;
        if v.fract() < 0.05 { format!("{v:.0}M") } else { format!("{v:.1}M") }
    } else if n >= 1000 {
        let v = n as f64 / 1000.;
        if v >= 100. || v.fract() < 0.05 { format!("{v:.0}k") } else { format!("{v:.1}k") }
    } else {
        n.to_string()
    }
}

/// A pasted text's size: 5230 → "5.2k chars".
pub fn chars_label(n: u64) -> String {
    format!("{} char{}", compact_tokens(n), if n == 1 { "" } else { "s" })
}

/// "45s", "2m 14s", "1h 5m": a short, human duration (whole seconds).
pub fn short_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}

/// "Last tried 2m 14s ago · next try in 2m 46s", from Unix milliseconds; `None` when neither
/// time is known. A next try that's due reads "trying again now".
pub fn attempt_times(last_ms: Option<u64>, next_ms: Option<u64>, now_ms: u64) -> Option<String> {
    let ms = std::time::Duration::from_millis;
    let last = last_ms.map(|t| format!("Last tried {} ago", short_duration(ms(now_ms.saturating_sub(t)))));
    let next = next_ms.map(|t| match t.checked_sub(now_ms).filter(|d| *d >= 1000) {
        Some(wait) => format!("next try in {}", short_duration(ms(wait))),
        None => "trying again now".to_string(),
    });
    match (last, next) {
        (Some(l), Some(n)) => Some(format!("{l} · {n}")),
        (Some(one), None) | (None, Some(one)) => Some(one),
        (None, None) => None,
    }
}

/// "just now", "1 minute ago", "7 hours ago", "yesterday", "3 days ago", "4 weeks ago",
/// "2 months ago", "3 years ago": how long ago Unix ms `at` was, rounded down to the largest
/// whole unit.
pub fn time_ago(at_ms: u64, now_ms: u64) -> String {
    let s = now_ms.saturating_sub(at_ms) / 1000;
    let (n, unit) = match s {
        0..45 => return "just now".to_string(),
        45..3600 => ((s / 60).max(1), "minute"),
        3600..86_400 => (s / 3600, "hour"),
        86_400..172_800 => return "yesterday".to_string(),
        172_800..604_800 => (s / 86_400, "day"),
        604_800..2_592_000 => (s / 604_800, "week"),
        2_592_000..31_536_000 => ((s / 2_592_000).min(11), "month"),
        _ => (s / 31_536_000, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// "Sat, Nov 8 at 2:55 PM" (local time), with the year when it isn't this one.
pub fn exact_time(at_ms: u64) -> String {
    use chrono::{Datelike as _, Local, TimeZone as _};
    let Some(t) = Local.timestamp_millis_opt(at_ms as i64).single() else { return String::new() };
    if t.year() == Local::now().year() {
        t.format("%a, %b %-d at %-I:%M %p").to_string()
    } else {
        t.format("%a, %b %-d, %Y at %-I:%M %p").to_string()
    }
}

/// The local calendar day of `at_ms` (days since 1970-01-01), with the zone `offset_secs`
/// ahead of UTC.
pub fn local_day(at_ms: u64, offset_secs: i32) -> i64 {
    (at_ms as i64 / 1000 + offset_secs as i64).div_euclid(86_400)
}

/// The sidebar's date section for a thread made (open threads) or marked done (Done) at
/// `at_ms`, coarser with age, as Finder and Mail group by date: "Today", "Yesterday", "Previous 7 Days", "Previous 30
/// Days", then the month ("October") while it's this year, else the year ("2025"). The windows
/// roll back from today rather than following the calendar week, so none is empty on a Monday.
/// Days are local, the zone `offset_secs` ahead of UTC; a time after `now_ms` (a clock that
/// moved back) counts as today.
pub fn date_section(at_ms: u64, now_ms: u64, offset_secs: i32) -> String {
    use chrono::{DateTime, Datelike as _};
    let (day, today) = (local_day(at_ms, offset_secs), local_day(now_ms, offset_secs));
    match today - day {
        ..=0 => "Today".into(),
        1 => "Yesterday".into(),
        2..=7 => "Previous 7 Days".into(),
        8..=30 => "Previous 30 Days".into(),
        _ => {
            let date = |d: i64| DateTime::from_timestamp(d * 86_400, 0).map(|t| t.date_naive());
            let (Some(date), Some(now)) = (date(day), date(today)) else { return String::new() };
            if date.year() == now.year() { date.format("%B").to_string() } else { date.year().to_string() }
        }
    }
}

/// Each item with the header of the date section it starts ([`date_section`] of `at(item)`);
/// none at all when everything is in one section. Items come in the order shown.
pub fn date_headers<T>(items: impl IntoIterator<Item = T>, at: impl Fn(&T) -> u64, now_ms: u64, offset_secs: i32) -> Vec<(T, Option<String>)> {
    let mut last = None;
    let mut items: Vec<_> = items
        .into_iter()
        .map(|item| {
            let section = date_section(at(&item), now_ms, offset_secs);
            let header = (last.as_ref() != Some(&section)).then(|| section.clone());
            last = Some(section);
            (item, header)
        })
        .collect();
    if items.iter().filter(|(_, header)| header.is_some()).count() == 1 {
        items.iter_mut().for_each(|(_, header)| *header = None);
    }
    items
}

/// The first local day of `at_ms`'s [`date_section`]: sections sort by it, the newest first.
pub fn date_section_start(at_ms: u64, now_ms: u64, offset_secs: i32) -> i64 {
    use chrono::{DateTime, Datelike as _, NaiveDate};
    let (day, today) = (local_day(at_ms, offset_secs), local_day(now_ms, offset_secs));
    match today - day {
        ..=0 => today,
        1 => today - 1,
        2..=7 => today - 7,
        8..=30 => today - 30,
        _ => {
            let date = |d: i64| DateTime::from_timestamp(d * 86_400, 0).map(|t| t.date_naive());
            let (Some(date), Some(now)) = (date(day), date(today)) else { return day };
            let start = if date.year() == now.year() { date.with_day(1) } else { NaiveDate::from_ymd_opt(date.year(), 1, 1) };
            start.map_or(day, |s| s.signed_duration_since(NaiveDate::default()).num_days())
        }
    }
}

/// Where an open thread goes in the sidebar (sort ascending): pinned ones first, then the rest by
/// the date section of the last message you sent in it, so a thread you write in today is under
/// Today; within a section (and among the pinned), the thread whose first message went last comes
/// first. Sending never moves a thread within its section, so ⌘-numbers stay put.
pub fn open_order(pinned: bool, started_ms: u64, last_sent_ms: u64, now_ms: u64, offset_secs: i32) -> (bool, std::cmp::Reverse<i64>, std::cmp::Reverse<u64>) {
    let section = if pinned { 0 } else { date_section_start(last_sent_ms, now_ms, offset_secs) };
    (!pinned, std::cmp::Reverse(section), std::cmp::Reverse(started_ms))
}

/// The headers over the sidebar's open threads, one per row, in [`open_order`]: "Pinned" over
/// the first pinned one, then the date sections of the rest by when you last sent a message in
/// each ([`date_headers`]).
pub fn open_list_headers(pinned: usize, last_sent_ms: &[u64], now_ms: u64, offset_secs: i32) -> Vec<Option<String>> {
    let pinned = pinned.min(last_sent_ms.len());
    let dates = date_headers(&last_sent_ms[pinned..], |t| **t, now_ms, offset_secs);
    (0..pinned).map(|ix| (ix == 0).then(|| "Pinned".to_string())).chain(dates.into_iter().map(|(_, h)| h)).collect()
}

/// The working row's label while the model request waits out a bad network.
pub fn retry_label(retry: &crate::protocol::RetryState) -> String {
    use crate::protocol::RetryKind;
    match retry.kind {
        RetryKind::Offline => "Waiting for the network…".into(),
        RetryKind::Retrying => format!("Connection lost · reconnecting (attempt {})…", retry.attempt),
        RetryKind::Busy => format!("Claude is busy · retrying (attempt {})…", retry.attempt),
    }
}

/// The note on a turn's divider (a stopped turn, a new session, …).
pub fn divider_note(reason: &str) -> String {
    match reason {
        "cancelled" => "Stopped".to_string(),
        "max_tokens" | "max_turn_requests" => "Reply stopped at the output limit".to_string(),
        "refusal" => "The model declined to continue".to_string(),
        crate::NEW_SESSION => "Continuing in a new session, without the earlier context".to_string(),
        other => format!("Turn ended: {other}"),
    }
}

/// A permission card's heading: a guardrail's question, or the agent's own.
pub fn permission_heading(request: &crate::PermissionRequest) -> &'static str {
    if request.reason.is_some() { "Check this call" } else { "Permission needed" }
}

/// An answered permission's line ("Allow once · Bash ls"), and whether it allowed the call.
pub fn permission_answer(request: &crate::PermissionRequest, decision: &crate::PermissionDecision) -> (String, bool) {
    let title = request.tool_call.title.clone().unwrap_or_else(|| request.tool_call.id.clone());
    let (name, detail) = tool_parts(&title);
    match decision {
        crate::PermissionDecision::Selected(id) => {
            let opt = request.options.iter().find(|o| &o.id == id);
            let label = opt.map_or(id.as_str(), |o| o.name.as_str());
            (format!("{label} · {name} {detail}"), opt.is_some_and(|o| o.kind.is_allow()))
        }
        crate::PermissionDecision::Cancelled => (format!("Permission request cancelled · {name} {detail}"), false),
    }
}

/// How far this Mac's time zone is ahead of UTC right now, in seconds.
pub fn local_offset_secs() -> i32 {
    chrono::Local::now().offset().local_minus_utc()
}

/// 9413 → "9,413".
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionEvent;

    #[test]
    fn pasted_text_sizes() {
        assert_eq!(chars_label(4097), "4.1k chars");
        assert_eq!(chars_label(5230), "5.2k chars");
        assert_eq!(chars_label(123_456), "123k chars");
        assert_eq!(chars_label(1_250_000), "1.2M chars");
        assert_eq!(chars_label(1), "1 char");
    }

    #[test]
    fn a_folder_belongs_to_the_nearest_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let mk = |p: &Path| std::fs::create_dir_all(p).unwrap();
        // A repository, a folder inside it, and a submodule inside that.
        let repo = home.join("code/app");
        mk(&repo.join(".git"));
        mk(&repo.join("crates/core/src"));
        let sub = repo.join("vendor/lib");
        mk(&sub);
        std::fs::write(sub.join(".git"), "gitdir: ../../.git/modules/lib\n").unwrap();
        // A worktree of it, elsewhere.
        let wt = home.join("trees/app-fix");
        mk(&wt);
        mk(&repo.join(".git/worktrees/app-fix"));
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", repo.join(".git/worktrees/app-fix").display())).unwrap();
        // No repository at all.
        let plain = home.join("notes/ideas");
        mk(&plain);
        let at = |d: &Path| project_root(d, Some(&home));
        assert_eq!(at(&repo), repo);
        assert_eq!(at(&repo.join("crates/core/src")), repo, "inside a repo: the repo");
        assert_eq!(at(&sub), sub, "a submodule is its own project");
        assert_eq!(at(&wt), repo, "a worktree is its repo's");
        assert_eq!(at(&plain), plain, "no repo: the folder itself");
        // A home folder kept as a repository: folders under it aren't all one project…
        mk(&home.join(".git"));
        assert_eq!(at(&plain), plain);
        // …but home itself is a project.
        assert_eq!(at(&home), home);
    }

    #[test]
    fn section_starts_follow_the_sections() {
        // 2026-11-10 12:00 UTC: each section starts no later than the one before it, and times in
        // one section share a start.
        let now = 1_794_312_000_000;
        let day = 86_400_000;
        let ago = [0, 1, 2, 7, 8, 30, 31, 40, 41, 313, 314, 800];
        let starts: Vec<i64> = ago.iter().map(|d| date_section_start(now - d * day, now, 0)).collect();
        assert!(starts.windows(2).all(|w| w[0] >= w[1]), "{starts:?}");
        for (a, b) in ago.iter().zip(&ago[1..]) {
            let (sa, sb) = (date_section(now - a * day, now, 0), date_section(now - b * day, now, 0));
            assert_eq!(sa == sb, date_section_start(now - a * day, now, 0) == date_section_start(now - b * day, now, 0), "{a} and {b} days ago");
        }
    }

    #[test]
    fn open_threads_group_by_last_sent_and_order_by_first() {
        // 2026-11-10 12:00 UTC.
        let now = 1_794_312_000_000;
        let (hour, day) = (3_600_000, 86_400_000);
        // (name, pinned, first message, last message)
        let threads = [
            ("old, used today", false, now - 20 * day, now - hour),
            ("started this morning", false, now - 3 * hour, now - 3 * hour),
            ("started an hour ago", false, now - hour, now - hour),
            ("used yesterday", false, now - 3 * day, now - day),
            ("pinned, old", true, now - 40 * day, now - 40 * day),
            ("pinned, new", true, now - day, now - day),
            ("untouched for weeks", false, now - 12 * day, now - 12 * day),
        ];
        let mut order = threads.to_vec();
        order.sort_by_key(|(_, pinned, first, last)| open_order(*pinned, *first, *last, now, 0));
        let names: Vec<_> = order.iter().map(|t| t.0).collect();
        assert_eq!(
            names,
            ["pinned, new", "pinned, old", "started an hour ago", "started this morning", "old, used today", "used yesterday", "untouched for weeks"]
        );
        let last: Vec<u64> = order.iter().map(|t| t.3).collect();
        let headers = open_list_headers(2, &last, now, 0);
        assert_eq!(
            headers,
            [Some("Pinned".into()), None, Some("Today".into()), None, None, Some("Yesterday".into()), Some("Previous 30 Days".into())]
        );
    }

    #[test]
    fn date_sections_coarsen_with_age() {
        // 2026-11-10 12:00 UTC.
        let now = 1_794_312_000_000;
        let (hour, day) = (3_600_000, 86_400_000);
        let at = |ms: u64| date_section(ms, now, 0);
        assert_eq!(at(now), "Today");
        assert_eq!(at(now - 12 * hour), "Today"); // 00:00 the same day
        assert_eq!(at(now - 12 * hour - 1), "Yesterday"); // 23:59:59.999 the day before
        assert_eq!(at(now - 36 * hour), "Yesterday");
        assert_eq!(at(now - 2 * day), "Previous 7 Days");
        assert_eq!(at(now - 7 * day), "Previous 7 Days"); // 3 Nov
        assert_eq!(at(now - 8 * day), "Previous 30 Days"); // 2 Nov
        assert_eq!(at(now - 30 * day), "Previous 30 Days"); // 11 Oct
        assert_eq!(at(now - 31 * day), "October"); // 10 Oct
        assert_eq!(at(now - 40 * day), "October"); // 1 Oct
        assert_eq!(at(now - 41 * day), "September"); // 30 Sep
        assert_eq!(at(now - 313 * day), "January"); // 1 Jan
        assert_eq!(at(now - 314 * day), "2025"); // 31 Dec last year
        assert_eq!(at(now - 800 * day), "2024");
        // A clock that moved back: still today.
        assert_eq!(at(now + hour), "Today");
        // The zone decides the day. At 12:00 UTC, 11:00 UTC was earlier today in UTC+14 (01:00
        // and 02:00 on the 11th), but in UTC-12 it was 23:00 on the 9th and now is 00:00 on the 10th.
        let eleven = now - hour;
        assert_eq!(date_section(eleven, now, 14 * 3600), "Today");
        assert_eq!(date_section(eleven, now, -12 * 3600), "Yesterday");
        // Early in January, a month back is last year: the year, not "December".
        let jan_5 = 1_799_150_400_000; // 2027-01-05 12:00 UTC
        assert_eq!(date_section(jan_5 - 31 * day, jan_5, 0), "2026"); // 5 Dec 2026
        assert_eq!(date_section(jan_5 - 30 * day, jan_5, 0), "Previous 30 Days");
    }

    #[test]
    fn time_ago_steps_up_at_each_unit() {
        let ago = |secs: u64| time_ago(1_000_000_000_000 - secs * 1000, 1_000_000_000_000);
        let (min, hour, day, week, month, year) = (60, 3600, 86_400, 604_800, 2_592_000, 31_536_000);
        let cases = [
            (0, "just now"),
            (44, "just now"),
            (45, "1 minute ago"),
            (3 * min + 59, "3 minutes ago"),
            (hour - 1, "59 minutes ago"),
            (hour, "1 hour ago"),
            (7 * hour + 30 * min, "7 hours ago"),
            (day - 1, "23 hours ago"),
            (day, "yesterday"),
            (2 * day, "2 days ago"),
            (week - 1, "6 days ago"),
            (week, "1 week ago"),
            (4 * week, "4 weeks ago"),
            (month, "1 month ago"),
            (2 * month + day, "2 months ago"),
            (year - 1, "11 months ago"),
            (year, "1 year ago"),
            (3 * year, "3 years ago"),
        ];
        for (secs, want) in cases {
            assert_eq!(ago(secs), want, "{secs}s");
        }
        // A time a little in the future (clocks) reads as now.
        assert_eq!(time_ago(2000, 1000), "just now");
    }

    #[test]
    fn thousands_groups_digits() {
        assert_eq!([thousands(0), thousands(999), thousands(9413), thousands(1_234_567)], ["0", "999", "9,413", "1,234,567"]);
    }

    fn info(name: &str) -> ModelInfo {
        ModelInfo { provider: "claude-cli".into(), id: "x".into(), name: Some(name.into()) }
    }

    #[test]
    fn model_labels() {
        assert_eq!(model_label("claude-opus-5-5", Some(&info("Claude Opus 5.5"))), "Opus 5.5");
        assert_eq!(model_label("claude-haiku-4-5", Some(&info("Claude Haiku 4.5 (latest)"))), "Haiku 4.5");
        assert_eq!(model_label("claude-opus-5-5", None), "Opus 5.5");
        assert_eq!(model_label("claude-sonnet-5-5", None), "Sonnet 5.5");
        assert_eq!(model_label("claude-haiku-5-5", None), "Haiku 5.5");
        assert_eq!(model_label("claude-fable-5", None), "Fable 5");
        assert_eq!(model_label("stub-model", Some(&info("Stub Model"))), "Stub Model");
        assert_eq!(model_label("gpt-x-mini", None), "Gpt X Mini");
    }

    #[test]
    fn effort_labels() {
        assert_eq!(effort_label("medium"), "Medium");
        assert_eq!(effort_label("xhigh"), "Extra high");
        assert_eq!(effort_label("max"), "Max");
    }

    #[test]
    fn titles_and_previews() {
        let mut s = SessionState::new("s");
        assert_eq!(thread_preview(&s), Preview::Empty);
        s.apply(&SessionEvent::UserMessage { text: "\n  Fix the tests\nplease".into(), quote: None, attachments: vec![], images: vec![], texts: vec![], at_ms: None, id: None, steered: false });
        s.apply(&SessionEvent::TurnStarted);
        assert_eq!(thread_title(&s).as_deref(), Some("Fix the tests"));
        assert_eq!(thread_preview(&s), Preview::Working(None));
        s.apply(&SessionEvent::AgentText { text: "## Done\n\nAll **green**:\n```\nok\n```\n- `cargo test`".into() });
        s.apply(&SessionEvent::turn_ended("end_turn"));
        assert_eq!(thread_preview(&s), Preview::Text("Done All green: cargo test".into()));
        s.apply(&SessionEvent::Error { message: "boom".into() });
        assert_eq!(thread_preview(&s), Preview::Error("boom".into()));
    }

    #[test]
    fn misc() {
        assert_eq!(tool_parts("bash: ls -la"), ("Bash".into(), "ls -la".into()));
        assert_eq!(tool_parts("Run tests"), ("Run tests".into(), String::new()));
        assert_eq!(tool_parts("web search: iOS Safari"), ("Web search".into(), "iOS Safari".into()));
        assert_eq!(tool_parts("Fix the bug in this: thing"), ("Fix the bug in this: thing".into(), String::new()));
        assert_eq!(tool_parts("src/a.rs: line 3"), ("src/a.rs: line 3".into(), String::new()));
        assert_eq!(
            clean_error("session/prompt failed: The model request failed\nplugin stderr:\nx"),
            "The model request failed"
        );
        assert_eq!(compact_tokens(18_234), "18.2k");
        assert_eq!(compact_tokens(1_000_000), "1M");
        assert_eq!(compact_tokens(200_000), "200k");
        assert_eq!(truncate_chars("abcdef", 4), "abc…");
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(git_branch(repo).is_some_and(|b| !b.is_empty()));
    }

    #[test]
    fn durations_and_attempt_times() {
        use std::time::Duration;
        assert_eq!(short_duration(Duration::from_secs(45)), "45s");
        assert_eq!(short_duration(Duration::from_secs(134)), "2m 14s");
        assert_eq!(short_duration(Duration::from_secs(3900)), "1h 5m");
        let now = 1_000_000;
        assert_eq!(
            attempt_times(Some(now - 134_000), Some(now + 166_000), now).as_deref(),
            Some("Last tried 2m 14s ago · next try in 2m 46s")
        );
        assert_eq!(attempt_times(Some(now - 1_000), Some(now - 5), now).as_deref(), Some("Last tried 1s ago · trying again now"));
        assert_eq!(attempt_times(None, None, now), None);
    }
}
