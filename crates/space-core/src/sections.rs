//! A turn's work folds into sections: each run of work between two pieces of text (thinking,
//! tool calls, plan updates, answered permissions) is one row, summarising what it did ("Read 4
//! files, ran 3 commands"), in its place among the replies. Text splits sections and is always
//! shown; text with nothing visible in it doesn't count. Errors and a permission still waiting
//! split them too, and stay shown.
//!
//! A section is open while it's live (its turn runs and nothing but a waiting permission came
//! after it), and the last one of a stopped or failed turn stays open; the rest are folded.
//! Opening or folding one by hand sticks (see [`SectionOverrides`]).
//!
//! A section of one row (a thought, a tool call, an answered permission) has nothing to
//! summarise: that row stands in its place, with no header (see [`WorkSection::single`]). A live
//! section says what's going on in the present tense ("Thought, reading 2 files…").
//!
//! Pure rules, shared by the app's transcript and the server's view for phones.

use std::collections::HashMap;

use crate::{NEW_SESSION, PlanEntry, SessionState, ToolStatus, TranscriptItem};

/// Sections opened or folded by hand: open (`true`) or not, by the section's first item.
pub type SectionOverrides = HashMap<usize, bool>;

/// A run of work: items `start..end`, all work or text with nothing visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkSection {
    pub start: usize,
    pub end: usize,
    /// Its turn runs and nothing that counts came after it yet.
    pub live: bool,
    /// The last section of a turn that was stopped or failed.
    pub stopped: bool,
}

impl WorkSection {
    /// Open unless folded by hand: while live, and at the end of a stopped turn.
    pub fn open(&self, overrides: &SectionOverrides) -> bool {
        overrides.get(&self.start).copied().unwrap_or(self.live || self.stopped)
    }

    /// Its only item, when it holds just one and that one is a row of its own (a thought, a
    /// tool call, an answered permission): shown in the header's place. A plan card keeps its
    /// header, which folds it.
    pub fn single(&self, items: &[TranscriptItem]) -> Option<usize> {
        let mut shown = (self.start..self.end).filter(|&ix| !is_blank_reply(&items[ix]));
        let only = shown.next().filter(|_| shown.next().is_none())?;
        matches!(items[only], TranscriptItem::Thought(_) | TranscriptItem::Tool(_) | TranscriptItem::Permission { .. }).then_some(only)
    }
}

/// A tool call still going: running or about to (not held or blocked).
pub fn tool_going(call: &crate::ToolCallInfo) -> bool {
    matches!(call.status, ToolStatus::InProgress | ToolStatus::Pending) && call.held.is_none() && call.blocked.is_none()
}

/// Goes in a section.
fn is_work(item: &TranscriptItem) -> bool {
    matches!(
        item,
        TranscriptItem::Thought(_) | TranscriptItem::Tool(_) | TranscriptItem::Plan(_) | TranscriptItem::Permission { resolved: Some(_), .. }
    )
}

/// Text with nothing visible: shown as nothing, and doesn't split a section.
pub fn is_blank_reply(item: &TranscriptItem) -> bool {
    matches!(item, TranscriptItem::Agent(md) if md.trim().is_empty())
}

/// The work sections of `items`, in order. `running`: the last turn is still going.
pub fn work_sections(items: &[TranscriptItem], running: bool) -> Vec<WorkSection> {
    let mut out: Vec<WorkSection> = Vec::new();
    // The section being gathered: its first and last work item.
    let mut gathering: Option<(usize, usize)> = None;
    // Where the current turn's sections start in `out`.
    let mut turn_first = 0;
    for (ix, item) in items.iter().enumerate() {
        if is_work(item) {
            gathering = Some((gathering.map_or(ix, |(start, _)| start), ix));
            continue;
        }
        if is_blank_reply(item) {
            continue;
        }
        if let Some((start, last)) = gathering.take() {
            out.push(WorkSection { start, end: last + 1, live: false, stopped: false });
        }
        match item {
            TranscriptItem::User { .. } => turn_first = out.len(),
            TranscriptItem::TurnEnd { reason, .. } => {
                if reason != "end_turn"
                    && reason != NEW_SESSION
                    && let Some(last) = out[turn_first..].last_mut()
                {
                    last.stopped = true;
                }
                turn_first = out.len();
            }
            _ => {}
        }
    }
    if let Some((start, last)) = gathering {
        out.push(WorkSection { start, end: last + 1, live: false, stopped: false });
    }
    // The running turn's last section is live while nothing but a waiting permission (or text
    // with nothing in it) came after it.
    if running
        && let Some(last) = out[turn_first..].last_mut()
        && items[last.end..].iter().all(|i| is_blank_reply(i) || matches!(i, TranscriptItem::Permission { resolved: None, .. }))
    {
        last.live = true;
    }
    out
}

/// A row of a section shows a spinner of its own while it's going: a thought still coming, a
/// call running.
pub fn row_going(item: &TranscriptItem) -> bool {
    match item {
        TranscriptItem::Thought(_) => true,
        TranscriptItem::Tool(call) => call.status == ToolStatus::InProgress && tool_going(call),
        _ => false,
    }
}

/// The "Working…" row shows at the end of the transcript (or the retry row, while the request
/// waits out a bad network): while a turn runs and nothing else says so. A live section shows
/// the work going on (a spinner on its header, or on its one row while that row is going), a
/// live thought its own "Thinking…" row, and a waiting permission its card.
pub fn shows_working_row<'a>(state: &SessionState, sections: impl IntoIterator<Item = &'a WorkSection>) -> bool {
    let items = &state.items;
    state.running
        && state.pending_permission().is_none()
        && (state.retry.is_some() || !sections.into_iter().any(|s| s.live && s.single(items).is_none_or(|ix| row_going(&items[ix]))))
        && (state.retry.is_some() || !matches!(items.last(), Some(TranscriptItem::Thought(_))))
}

/// The plan shown above the composer: the latest one, while it's from the last turn or has
/// steps still to do.
pub fn shown_plan(items: &[TranscriptItem]) -> Option<&[PlanEntry]> {
    let at = items.iter().rposition(|i| matches!(i, TranscriptItem::Plan(_)))?;
    let TranscriptItem::Plan(entries) = &items[at] else { return None };
    let last_user = items.iter().rposition(|i| matches!(i, TranscriptItem::User { .. }));
    let from_last_turn = last_user.is_none_or(|u| at > u);
    (!entries.is_empty() && (from_last_turn || entries.iter().any(|e| e.status != "completed"))).then_some(entries.as_slice())
}

/// What a section did, by kind, in the order each kind first came: "Read 4 files, searched 2
/// patterns, ran 3 commands". Folded, the first three parts and "+2 more"; open, all of them.
/// And how many of its tool calls failed.
///
/// `live`: the section's turn is still at it. A kind with something still going (the last
/// thought, a running tool call) reads in the present tense, and the label ends in "…":
/// "Thought, reading 2 files…".
pub fn section_summary(items: &[TranscriptItem], all: bool, live: bool) -> (String, usize) {
    // Each kind: how many, and whether one of them is still going.
    let mut parts: Vec<(&'static str, usize, bool)> = Vec::new();
    let mut add = |kind: &'static str, going: bool| match parts.iter_mut().find(|(k, ..)| *k == kind) {
        Some((_, n, g)) => {
            *n += 1;
            *g |= going;
        }
        None => parts.push((kind, 1, going)),
    };
    let last = items.iter().rposition(|i| !is_blank_reply(i));
    let mut failed = 0;
    for (ix, item) in items.iter().enumerate() {
        match item {
            // A thought is still coming while it's the last thing in a live section.
            TranscriptItem::Thought(_) => add("think", live && last == Some(ix)),
            TranscriptItem::Plan(_) => add("plan", false),
            TranscriptItem::Tool(call) => {
                if call.status == ToolStatus::Failed {
                    failed += 1;
                }
                let going = live && tool_going(call);
                add(match call.kind.as_str() {
                    _ if call.subagent => "agent",
                    "read" => "read",
                    "edit" => "edit",
                    "delete" => "delete",
                    "move" => "move",
                    "search" => "search",
                    "execute" => "execute",
                    "fetch" => "fetch",
                    "think" => "think",
                    _ => "other",
                }, going)
            }
            _ => {}
        }
    }
    let plural = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
    let words: Vec<String> = parts
        .iter()
        .map(|&(kind, n, going)| {
            // The verb: done, or still going.
            let verb = |done: &str, now: &str| if going { now.to_string() } else { done.to_string() };
            match kind {
                "think" => verb("thought", "thinking"),
                "plan" => verb("updated the plan", "updating the plan"),
                "read" => format!("{} {}", verb("read", "reading"), plural(n, "file", "files")),
                "edit" => format!("{} {}", verb("edited", "editing"), plural(n, "file", "files")),
                "delete" => format!("{} {}", verb("deleted", "deleting"), plural(n, "file", "files")),
                "move" => format!("{} {}", verb("moved", "moving"), plural(n, "file", "files")),
                "search" => format!("{} {}", verb("searched", "searching"), plural(n, "pattern", "patterns")),
                "execute" => format!("{} {}", verb("ran", "running"), plural(n, "command", "commands")),
                "fetch" => format!("{} {}", verb("fetched", "fetching"), plural(n, "page", "pages")),
                "agent" => format!("{} {}", verb("ran", "running"), plural(n, "subagent", "subagents")),
                _ => format!("{} {}", verb("used", "using"), plural(n, "tool", "tools")),
            }
        })
        .collect();
    const SHOWN: usize = 3;
    let mut label = if all || words.len() <= SHOWN {
        words.join(", ")
    } else {
        format!("{} +{} more", words[..SHOWN].join(", "), words.len() - SHOWN)
    };
    if parts.iter().any(|&(_, _, going)| going) {
        label.push('…');
    }
    if let Some(first) = label.get(..1) {
        label = first.to_uppercase() + &label[1..];
    }
    (label, failed)
}

/// "45s", "2m 3s", "2m", "1h 5m": at most two units.
pub fn short_span(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0 => "<1s".to_string(),
        1..60 => format!("{s}s"),
        60..3600 => match s % 60 {
            0 => format!("{}m", s / 60),
            r => format!("{}m {r}s", s / 60),
        },
        _ => match (s % 3600) / 60 {
            0 => format!("{}h", s / 3600),
            m => format!("{}h {m}m", s / 3600),
        },
    }
}

#[cfg(test)]
mod tests {
    use crate::{PermissionDecision, PermissionRequest, ToolCallInfo, ToolCallPatch, ToolStatus, TranscriptItem};

    use super::{SectionOverrides, WorkSection, section_summary, short_span, work_sections};

    fn user(at: Option<u64>) -> TranscriptItem {
        TranscriptItem::User { text: "do it".into(), quote: None, attachments: vec![], images: vec![], texts: vec![], at_ms: at, id: None, steered: false }
    }
    fn tool() -> TranscriptItem {
        tool_of("execute", ToolStatus::Completed)
    }
    fn tool_of(kind: &str, status: ToolStatus) -> TranscriptItem {
        TranscriptItem::Tool(ToolCallInfo {
            id: "t".into(),
            title: "bash: ls".into(),
            kind: kind.into(),
            status,
            output: String::new(),
            locations: vec![],
            blocked: None,
            held: None,
            subagent: false,
        })
    }
    fn end(reason: &str, at: Option<u64>) -> TranscriptItem {
        TranscriptItem::TurnEnd { reason: reason.into(), at_ms: at, usage: None }
    }
    fn permission(resolved: Option<PermissionDecision>) -> TranscriptItem {
        TranscriptItem::Permission {
            request: PermissionRequest { request_id: 1, tool_call: ToolCallPatch::default(), options: vec![], reason: None },
            resolved,
        }
    }

    fn span(start: usize, end: usize) -> WorkSection {
        WorkSection { start, end, live: false, stopped: false }
    }

    #[test]
    fn spans_use_at_most_two_units() {
        let cases = [(0, "<1s"), (999, "<1s"), (45_000, "45s"), (123_000, "2m 3s"), (120_000, "2m"), (3_900_000, "1h 5m"), (7_200_000, "2h")];
        for (ms, want) in cases {
            assert_eq!(short_span(ms), want, "{ms}");
        }
    }

    #[test]
    fn text_splits_work_and_blank_text_does_not() {
        use TranscriptItem::{Agent, Error, Thought};
        let items = vec![
            user(None),
            Agent("I'll look first.".into()),
            Thought("hm".into()),
            tool(),
            Agent("  \n".into()),
            tool(),
            Agent("Found it. Two options:\n\nOne.\n\nTwo.".into()),
            tool(),
            Error("boom".into()),
            tool(),
            Agent("Done.".into()),
            end("end_turn", None),
        ];
        assert_eq!(work_sections(&items, false), [span(2, 6), span(7, 8), span(9, 10)]);
    }

    #[test]
    fn answered_permissions_are_work_and_a_waiting_one_keeps_the_section_live() {
        let answered = permission(Some(PermissionDecision::Selected("allow".into())));
        let items = vec![user(None), tool(), answered, tool(), end("end_turn", None)];
        assert_eq!(work_sections(&items, false), [span(1, 4)]);

        let items = vec![user(None), tool(), permission(None)];
        assert_eq!(work_sections(&items, true), [WorkSection { live: true, ..span(1, 2) }]);
    }

    #[test]
    fn the_running_section_is_live_until_text_follows_it() {
        use TranscriptItem::Agent;
        let mut items = vec![user(None), tool(), tool()];
        assert_eq!(work_sections(&items, true), [WorkSection { live: true, ..span(1, 3) }]);
        items.push(Agent("Now the fix.".into()));
        assert_eq!(work_sections(&items, true), [span(1, 3)]);
        // An earlier turn's section isn't live, even with nothing after it.
        let items = vec![user(None), tool(), end("end_turn", None), user(None)];
        assert_eq!(work_sections(&items, true), [span(1, 2)]);
    }

    #[test]
    fn a_stopped_or_failed_turn_keeps_its_last_section_open() {
        use TranscriptItem::{Agent, Error};
        let items = vec![user(None), tool(), Agent("next".into()), tool(), end("cancelled", None)];
        assert_eq!(work_sections(&items, false), [span(1, 2), WorkSection { stopped: true, ..span(3, 4) }]);
        let items = vec![user(None), tool(), Error("boom".into()), end("error", None)];
        assert_eq!(work_sections(&items, false), [WorkSection { stopped: true, ..span(1, 2) }]);
        // A new session's divider isn't a stop.
        let items = vec![user(None), tool(), end(crate::NEW_SESSION, None)];
        assert_eq!(work_sections(&items, false), [span(1, 2)]);
    }

    #[test]
    fn opening_or_folding_by_hand_wins() {
        let live = WorkSection { live: true, ..span(1, 2) };
        let mut overrides = SectionOverrides::new();
        assert!(live.open(&overrides) && !span(4, 5).open(&overrides));
        overrides.insert(1, false);
        overrides.insert(4, true);
        assert!(!live.open(&overrides) && span(4, 5).open(&overrides));
    }

    #[test]
    fn summaries_count_by_kind_in_order_and_flag_failures() {
        use ToolStatus::{Completed, Failed};
        let items = vec![
            tool_of("read", Completed),
            tool_of("read", Completed),
            tool_of("search", Completed),
            TranscriptItem::Thought("hm".into()),
            tool_of("execute", Failed),
            tool_of("edit", Completed),
            tool_of("read", Completed),
        ];
        assert_eq!(section_summary(&items, false, false), ("Read 3 files, searched 1 pattern, thought +2 more".to_string(), 1));
        assert_eq!(section_summary(&items, true, false).0, "Read 3 files, searched 1 pattern, thought, ran 1 command, edited 1 file");
        assert_eq!(section_summary(&[tool()], false, false).0, "Ran 1 command");
    }

    #[test]
    fn a_live_summary_says_what_is_still_going() {
        use ToolStatus::{Completed, InProgress};
        use TranscriptItem::Thought;
        // The last thought is still coming; an earlier one is done.
        assert_eq!(section_summary(&[tool_of("read", Completed), Thought("hm".into())], true, true).0, "Read 1 file, thinking…");
        assert_eq!(section_summary(&[Thought("hm".into()), tool_of("read", Completed)], true, true).0, "Thought, read 1 file");
        // Any running call puts its kind in the present tense.
        let items = [Thought("hm".into()), tool_of("read", InProgress), tool_of("read", Completed)];
        assert_eq!(section_summary(&items, true, true).0, "Thought, reading 2 files…");
        // Once the turn is over, nothing is going.
        assert_eq!(section_summary(&items, true, false).0, "Thought, read 2 files");
    }

    #[test]
    fn a_section_of_one_row_is_that_row() {
        use TranscriptItem::{Agent, Plan, Thought};
        let items = vec![user(None), Thought("hm".into()), Agent(" ".into()), tool(), Agent("ok".into()), Thought("hm".into()), Agent("ok".into()), Plan(vec![])];
        let s = work_sections(&items, false);
        assert_eq!(s, [span(1, 4), span(5, 6), span(7, 8)]);
        // Two items (blank text between them doesn't count): a header.
        assert_eq!(s[0].single(&items), None);
        assert_eq!(s[1].single(&items), Some(5));
        // A plan card alone keeps its header, which folds it.
        assert_eq!(s[2].single(&items), None);
        let answered = permission(Some(PermissionDecision::Selected("allow".into())));
        let items = vec![user(None), answered];
        assert_eq!(work_sections(&items, false)[0].single(&items), Some(1));
    }

}
