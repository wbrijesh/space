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
//! summarise: that row stands in its place, with no header (see [`WorkSection::single`]). When a
//! second item comes, the header takes the row's place and the rows go under it. A live section
//! has one spinner, on its header, and says what's going on in the present tense ("Thought,
//! reading 2 files…").
//!
//! Also [`StreamReveal`]: the streaming reply shown at an even pace instead of in bursts.

use std::collections::HashMap;
use std::rc::Rc;

use gpui::component::Icon;
use gpui::assets::IconName as Lucide;
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use space_core::{NEW_SESSION, ToolStatus, TranscriptItem};

use super::loaders::Spinner;
use crate::theme::{color, radius, size, text};

/// Sections opened or folded by hand: open (`true`) or not, by the section's first item.
pub type SectionOverrides = HashMap<usize, bool>;
/// A section's row was clicked: its first item, and whether it's to be open.
pub type SectionToggleHandler = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;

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
pub fn tool_going(call: &space_core::ToolCallInfo) -> bool {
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

/// A section's row: what it did (a spinner while it's live), how many of its calls failed, and
/// a chevron. A click (or Return, once focused) opens or folds it.
pub fn section_row(
    section: WorkSection,
    items: &[TranscriptItem],
    open: bool,
    window: &mut Window,
    cx: &mut App,
    on_toggle: SectionToggleHandler,
) -> Stateful<Div> {
    let start = section.start;
    let (label, failed) = section_summary(&items[section.start..section.end], open, section.live);
    let reduce_motion = cx.reduce_motion();
    let focus = window.use_keyed_state(("section-focus", start), cx, |_, cx| cx.focus_handle()).read(cx).clone();
    let (toggle, focus_for_click) = (on_toggle.clone(), focus.clone());
    // The chevron turns from right to down; the animation restarts when `open` flips.
    let (from, to): (f32, f32) = if open { (0., 90.) } else { (90., 0.) };
    let chevron = Icon::new(Lucide::ChevronRight).size(size::ICON_SM);
    let chevron: AnyElement = if reduce_motion {
        chevron.rotate(Radians(to.to_radians())).into_any_element()
    } else {
        chevron
            .with_animation(
                ElementId::Name(format!("section-chevron-{start}-{open}").into()),
                Animation::new(std::time::Duration::from_millis(120)).with_easing(ease_out_quint()),
                move |icon, t| icon.rotate(Radians((from + (to - from) * t).to_radians())),
            )
            .into_any_element()
    };
    let icon: AnyElement = if section.live {
        Spinner::new(size::SPINNER_MD).into_any_element()
    } else {
        Icon::new(Lucide::ListChecks).size(size::ICON).into_any_element()
    };
    div()
        .id(("section", start))
        .track_focus(&focus)
        .flex()
        .items_center()
        .gap_1p5()
        .min_h(size::ROW_H)
        .px_2()
        .rounded(radius::LG)
        .text_size(text::SM)
        .text_color(color::text_3())
        .cursor_pointer()
        .hover(|s| s.text_color(color::text_2()).bg(color::surface()))
        .child(div().flex_none().child(icon))
        .child(div().min_w_0().child(label))
        .when(failed > 0, |d| d.child(div().flex_none().text_color(color::red()).child(format!("· {failed} failed"))))
        .child(div().flex_none().child(chevron))
        .on_click(move |_, w, cx| {
            w.focus(&focus_for_click, cx);
            toggle(start, !open, w, cx)
        })
        .on_key_down(move |e, w, cx| {
            if e.keystroke.key == "enter" {
                on_toggle(start, !open, w, cx);
            }
        })
}

// ----- streaming pace ----------------------------------------------------------------------------

/// The streaming reply shown at an even pace: the shown part catches up with what has arrived in
/// about [`StreamReveal::LAG`] seconds, and never slower than [`StreamReveal::MIN_CPS`], so a
/// burst flows in instead of appearing at once. A reply that was already there (another thread
/// opened, a reload) shows whole.
#[derive(Debug, Clone, Default)]
pub struct StreamReveal {
    /// The reply being revealed: (thread, item index).
    item: Option<(u64, usize)>,
    /// Characters shown.
    shown: f64,
    /// Animation time of the last step.
    last: Option<f64>,
}

impl StreamReveal {
    /// Seconds the shown text trails what arrived.
    pub const LAG: f64 = 0.2;
    /// Characters per second at the least.
    pub const MIN_CPS: f64 = 240.;

    /// How many bytes of `full` (item `ix` of thread `key`) to show at animation time `now`, and
    /// whether more is still to come. `instant`: show it all (reduced motion, a pinned clock).
    pub fn advance(&mut self, key: u64, ix: usize, full: &str, now: f64, instant: bool) -> (usize, bool) {
        let total = full.chars().count() as f64;
        match self.item {
            Some((k, i)) if k == key && i == ix => {}
            // Another reply of the same thread starts from nothing; one already there (another
            // thread opened) shows whole.
            Some((k, _)) if k == key => self.shown = 0.,
            _ => self.shown = total,
        }
        self.item = Some((key, ix));
        let dt = self.last.map_or(0., |l| (now - l).clamp(0., 0.1));
        self.last = Some(now);
        if instant {
            self.shown = total;
        } else if self.shown < total {
            let backlog = total - self.shown;
            self.shown = (self.shown + (Self::MIN_CPS * dt).max(backlog * dt / Self::LAG)).min(total);
        }
        let chars = self.shown.floor() as usize;
        let bytes = full.char_indices().nth(chars).map_or(full.len(), |(b, _)| b);
        (bytes, bytes < full.len())
    }

    /// Nothing streams in the shown thread: the next reply of thread `key` starts from nothing.
    pub fn idle(&mut self, key: u64) {
        self.item = Some((key, usize::MAX));
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use space_core::{PermissionDecision, PermissionRequest, ToolCallInfo, ToolCallPatch, ToolStatus, TranscriptItem};

    use super::{SectionOverrides, StreamReveal, WorkSection, section_summary, short_span, work_sections};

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
        let items = vec![user(None), tool(), end(space_core::NEW_SESSION, None)];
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

    #[test]
    fn reveal_paces_bursts_and_shows_existing_replies_whole() {
        let mut r = StreamReveal::default();
        // A reply already there when the thread is opened: whole.
        let text = "x".repeat(400);
        assert_eq!(r.advance(1, 3, &text, 0.0, false), (400, false));
        // Its next reply starts from nothing and catches up in about LAG.
        r.idle(1);
        let (b0, more0) = r.advance(1, 5, &text, 1.0, false);
        assert_eq!((b0, more0), (0, true));
        let (b1, more1) = r.advance(1, 5, &text, 1.016, false);
        assert!(b1 > 0 && b1 < 400 && more1, "{b1}");
        let mut t = 1.016;
        let mut shown = b1;
        while shown < 400 {
            t += 0.016;
            shown = r.advance(1, 5, &text, t, false).0;
        }
        assert!(t - 1.0 < 1.0, "caught up in {:.2}s", t - 1.0);
        // Multi-byte characters: never splits one.
        let mut r = StreamReveal::default();
        r.idle(2);
        let accents = "é".repeat(50);
        r.advance(2, 1, &accents, 0.0, false);
        let (b, _) = r.advance(2, 1, &accents, 0.05, false);
        assert!(accents.is_char_boundary(b));
        // Instant (reduced motion, pinned clock): everything.
        assert_eq!(r.advance(2, 1, &accents, 0.06, true), (accents.len(), false));
    }
}
