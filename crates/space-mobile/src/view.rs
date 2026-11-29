//! What a thread shows on the phone, worked out on the Mac from the thread's events with the
//! app's own rules: its work folds into sections ([`space_core::sections`]), with the same
//! labels, notes and texts ([`space_core::format`]). The phone draws [`ThreadView`] as it comes
//! and keeps only which sections were opened or folded by hand.
//!
//! While a thread is open, each change goes out as a [`ViewChange`]: what [`ThreadHead`] became
//! (when it changed) and the blocks from the first one that changed. A reply that is streaming
//! only grows, so then it's just the new text ([`BlocksChange::AppendText`]).

use serde::{Deserialize, Serialize};
use space_core::format;
use space_core::protocol::{ModelInfo, TurnUsage};
use space_core::sections::{self, WorkSection};
use space_core::{PermissionDecision, PermissionRequest, SessionState, ToolCallInfo, ToolStatus, TranscriptItem};

use crate::protocol::{AttachmentKind, Choice};

/// Lines of a tool call's output shown, as on the Mac.
pub const TOOL_OUTPUT_LINES: usize = 40;

/// A thread, whole.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadView {
    pub head: ThreadHead,
    pub blocks: Vec<Block>,
}

/// Everything about a thread but its transcript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ThreadHead {
    pub id: String,
    pub title: String,
    pub project: String,
    pub project_name: String,
    pub pinned: bool,
    pub done: bool,
    /// A turn is running: the composer offers Stop, and a message sent now waits for it.
    pub running: bool,
    /// The row at the end of the transcript while it works and nothing else says so:
    /// "Working…", "Starting…", or why the request waits ("Waiting for the network…").
    pub activity: Option<String>,
    /// Messages waiting for the turn to end, oldest first.
    pub queued: Vec<QueuedMessage>,
    /// The plan shown above the composer.
    pub plan: Option<Vec<PlanStep>>,
    /// The model and effort the thread is on (unknown until its agent said).
    pub model: Option<Choice>,
    pub effort: Option<Choice>,
    /// Why the thread can't go on (its session couldn't be made, say).
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct QueuedMessage {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PlanStep {
    pub text: String,
    /// `pending`, `in_progress` or `completed`.
    pub status: String,
}

/// One block of the transcript. `key` names it for as long as it's there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum Block {
    /// Your message.
    User {
        key: String,
        /// The message's id (the one it was sent with; `None` for messages from before ids).
        id: Option<String>,
        text: String,
        /// Text it quoted from the transcript.
        quote: Option<String>,
        /// Pictures, then long pastes, then files.
        attachments: Vec<Attachment>,
        /// It went to the running turn.
        steered: bool,
        at_ms: Option<u64>,
    },
    /// The agent's reply, in Markdown.
    Reply { key: String, markdown: String },
    /// A run of work, folded to one row: what it did.
    Section {
        key: String,
        /// "Read 4 files, ran 3 commands +2 more" (the first three kinds).
        label: String,
        /// Every kind, for when it's open.
        full_label: String,
        /// How many of its calls failed.
        failed: u32,
        /// Its turn is at it now (a spinner, and the label in the present tense).
        live: bool,
        /// Open unless the phone opened or folded it by hand.
        open: bool,
        rows: Vec<Block>,
    },
    Thought {
        key: String,
        text: String,
        /// Still coming.
        live: bool,
    },
    Tool {
        key: String,
        /// "Bash", "Read"…
        name: String,
        /// The command, path or pattern.
        detail: String,
        /// `read`, `edit`, `execute`, `search`… (`other` when unknown).
        tool_kind: String,
        status: ToolState,
        /// Why it was blocked or is held.
        note: Option<String>,
        /// Its first lines of output.
        output: String,
        /// Lines of output not shown.
        more_lines: u32,
    },
    /// A permission request, answered.
    Answered { key: String, line: String, allowed: bool },
    Plan { key: String, steps: Vec<PlanStep> },
    /// A permission request waiting for you.
    Permission {
        key: String,
        request_id: u64,
        /// "Permission needed", or "Check this call" when a guard asks.
        heading: String,
        name: String,
        detail: String,
        /// Why a guard asks.
        reason: Option<String>,
        options: Vec<PermissionChoice>,
    },
    Error { key: String, text: String },
    /// A line across: a stopped turn, a new session.
    Divider { key: String, note: String },
    /// The end of a turn: when, how long it took ("2m 3s") and what it used ("18.2k tokens").
    TurnEnd { key: String, at_ms: Option<u64>, took: Option<String>, used: Option<String> },
}

/// Something a message carried. Only what's needed to list it comes with the view; a picture's
/// thumbnail and the whole of anything are fetched ([`crate::protocol::FETCH`]) when shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Attachment {
    /// Names it in its thread ([`attachment_id`]).
    pub id: String,
    pub kind: AttachmentKind,
    /// A picture's or file's name, when it had one.
    pub name: Option<String>,
    pub mime: String,
    /// Bytes (unknown: the file is gone).
    pub size: Option<u64>,
    /// A picture's size in pixels.
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// A paste's length in characters, and its first lines.
    pub chars: Option<u64>,
    pub preview: Option<String>,
}

/// An attachment's id in its thread: from its path on the computer, which the computer alone
/// turns back into the file (only for a message in that thread).
pub fn attachment_id(path: &std::path::Path) -> String {
    // FNV-1a, 64 bits: stable across builds (unlike std's hasher), plenty within one thread.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.as_os_str().as_encoded_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// What the view needs from a file it can't know from the thread's events: its size, and a
/// paste's first lines. The server reads them (and remembers them).
pub trait Files {
    fn size(&self, path: &std::path::Path) -> Option<u64>;
    fn preview(&self, path: &std::path::Path) -> Option<String>;
}

/// No files to look at (tests).
pub struct NoFiles;

impl Files for NoFiles {
    fn size(&self, _: &std::path::Path) -> Option<u64> {
        None
    }
    fn preview(&self, _: &std::path::Path) -> Option<String> {
        None
    }
}

/// A paste's preview: its first lines, at most this many characters.
pub const PREVIEW_CHARS: usize = 400;

/// The first lines of `text` for a preview: up to [`PREVIEW_CHARS`] characters and 8 lines.
pub fn preview_of(text: &str) -> String {
    let lines: Vec<&str> = text.lines().take(8).collect();
    let joined = lines.join("\n");
    joined.chars().take(PREVIEW_CHARS).collect()
}

/// The attachments of a message, as the view lists them.
pub fn attachments(images: &[space_core::ImageRef], texts: &[space_core::TextRef], files: &[std::path::PathBuf], look: &dyn Files) -> Vec<Attachment> {
    let name_of = |p: &std::path::Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    images
        .iter()
        .map(|i| Attachment {
            id: attachment_id(&i.path),
            kind: AttachmentKind::Image,
            name: i.name.clone(),
            mime: i.mime.clone(),
            size: look.size(&i.path),
            width: Some(i.width),
            height: Some(i.height),
            chars: None,
            preview: None,
        })
        .chain(texts.iter().map(|t| Attachment {
            id: attachment_id(&t.path),
            kind: AttachmentKind::Text,
            name: None,
            mime: t.mime.clone(),
            size: look.size(&t.path),
            width: None,
            height: None,
            chars: Some(t.chars),
            preview: look.preview(&t.path),
        }))
        .chain(files.iter().map(|f| Attachment {
            id: attachment_id(f),
            kind: AttachmentKind::File,
            name: name_of(f),
            mime: mime_of(f).into(),
            size: look.size(f),
            width: None,
            height: None,
            chars: None,
            preview: None,
        }))
        .collect()
}

/// A file's type, by its extension (what a phone needs to open it).
pub fn mime_of(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("heic") => "image/heic",
        Some("pdf") => "application/pdf",
        Some("mp4" | "m4v") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("mp3") => "audio/mpeg",
        Some("m4a") => "audio/mp4",
        Some("wav") => "audio/wav",
        Some("txt" | "md" | "rs" | "ts" | "tsx" | "js" | "py" | "toml" | "yaml" | "yml" | "sh" | "log" | "csv") => "text/plain",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/html",
        Some("zip") => "application/zip",
        _ => "application/octet-stream",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum ToolState {
    Pending,
    Running,
    Done,
    Failed,
    /// The host holds it until a guard can decide.
    Held,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct PermissionChoice {
    pub id: String,
    pub name: String,
    pub allow: bool,
}

/// What an open thread's view became.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ViewChange {
    /// The new head, when it changed.
    pub head: Option<ThreadHead>,
    pub blocks: BlocksChange,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[cfg_attr(test, derive(ts_rs::TS))]
pub enum BlocksChange {
    Same,
    /// Blocks from `from` on are these (fewer: the rest went).
    Replace { from: u32, blocks: Vec<Block> },
    /// The reply at `index` grew by `text`.
    AppendText { index: u32, text: String },
}

/// What the view is made from besides the thread's events.
#[derive(Clone)]
pub struct Facts<'a> {
    pub id: &'a str,
    /// The saved title, if any, and whether it's a real one (generated or yours) rather than the
    /// first message's line.
    pub title: Option<&'a str>,
    pub titled: bool,
    pub project: &'a std::path::Path,
    pub pinned: bool,
    pub done: bool,
    pub queued: Vec<QueuedMessage>,
    /// Its session is being made or loaded before a message goes.
    pub starting: bool,
    pub problem: Option<String>,
    /// The models the agent offers, for the model's label.
    pub models: &'a [ModelInfo],
    /// Attachments' sizes and pastes' first lines.
    pub files: &'a dyn Files,
}

/// The thread's view.
pub fn thread_view(state: &SessionState, facts: &Facts) -> ThreadView {
    ThreadView { head: head(state, facts), blocks: blocks(state, facts.files) }
}

/// The thread's title, as the Mac's sidebar shows it: a generated title or yours, else the first
/// line of its first message, else what was saved.
pub fn title(state: &SessionState, saved: Option<&str>, titled: bool) -> String {
    let saved = saved.filter(|t| !t.trim().is_empty());
    match saved {
        Some(t) if titled => t.to_string(),
        _ => format::thread_title(state).or_else(|| saved.map(str::to_string)).unwrap_or_else(|| "New thread".into()),
    }
}

fn head(state: &SessionState, facts: &Facts) -> ThreadHead {
    let sections = sections::work_sections(&state.items, state.running);
    let activity = if facts.starting {
        Some("Starting…".to_string())
    } else if sections::shows_working_row(state, &sections) {
        Some(state.retry.as_ref().map_or_else(|| "Working…".to_string(), format::retry_label))
    } else {
        None
    };
    let status = &state.status;
    let model = status.model.as_deref().map(|id| Choice {
        id: id.to_string(),
        label: format::model_label(id, facts.models.iter().find(|m| m.id == id)),
    });
    let effort = status.thinking_level.as_deref().map(|l| Choice { id: l.to_string(), label: format::effort_label(l) });
    ThreadHead {
        id: facts.id.to_string(),
        title: title(state, facts.title, facts.titled),
        project: format::abbreviate_home(facts.project),
        project_name: format::dir_name(facts.project),
        pinned: facts.pinned,
        done: facts.done,
        running: state.running || facts.starting,
        activity,
        queued: facts.queued.clone(),
        plan: sections::shown_plan(&state.items).map(plan_steps),
        model,
        effort,
        problem: facts.problem.clone(),
    }
}

fn plan_steps(entries: &[space_core::PlanEntry]) -> Vec<PlanStep> {
    entries.iter().map(|e| PlanStep { text: e.content.clone(), status: e.status.clone() }).collect()
}

/// The transcript's blocks: text and what waits for you as they are, each run of work as a
/// section (or, when it holds one row, that row).
pub fn blocks(state: &SessionState, files: &dyn Files) -> Vec<Block> {
    let items = &state.items;
    let all = sections::work_sections(items, state.running);
    let mut out = Vec::new();
    let mut next = all.iter().peekable();
    // When the turn being read began, for its duration.
    let mut turn_start: Option<u64> = None;
    let mut ix = 0;
    while ix < items.len() {
        if let Some(section) = next.next_if(|s| s.start == ix) {
            out.push(section_block(items, section, files));
            ix = section.end;
            continue;
        }
        let item = &items[ix];
        if let TranscriptItem::User { at_ms, steered: false, .. } = item {
            turn_start = *at_ms;
        }
        if let Some(block) = block(items, ix, item, turn_start, None, files) {
            out.push(block);
        }
        ix += 1;
    }
    out
}

fn section_block(items: &[TranscriptItem], s: &WorkSection, files: &dyn Files) -> Block {
    let rows = |live: Option<usize>| -> Vec<Block> {
        (s.start..s.end).filter_map(|ix| block(items, ix, &items[ix], None, live, files)).collect()
    };
    // The row still going in a live section: its last item.
    let live_row = s.live.then(|| (s.start..s.end).rev().find(|&ix| !sections::is_blank_reply(&items[ix]))).flatten();
    if let Some(only) = s.single(items) {
        return block(items, only, &items[only], None, live_row, files).expect("a section's row is shown");
    }
    let (label, failed) = sections::section_summary(&items[s.start..s.end], false, s.live);
    let (full_label, _) = sections::section_summary(&items[s.start..s.end], true, s.live);
    Block::Section {
        key: format!("s{}", s.start),
        label,
        full_label,
        failed: failed as u32,
        live: s.live,
        open: s.open(&Default::default()),
        rows: rows(live_row),
    }
}

/// One item's block (`None`: shown as nothing). `live`: the item of a live section still going.
fn block(items: &[TranscriptItem], ix: usize, item: &TranscriptItem, turn_start: Option<u64>, live: Option<usize>, files: &dyn Files) -> Option<Block> {
    let key = ix.to_string();
    Some(match item {
        TranscriptItem::User { text, quote, attachments, images, texts, at_ms, steered, id } => Block::User {
            key,
            id: id.clone(),
            text: text.clone(),
            quote: quote.clone(),
            attachments: self::attachments(images, texts, attachments, files),
            steered: *steered,
            at_ms: *at_ms,
        },
        TranscriptItem::Agent(md) if md.trim().is_empty() => return None,
        TranscriptItem::Agent(md) => Block::Reply { key, markdown: md.clone() },
        TranscriptItem::Thought(text) => Block::Thought { key, text: text.clone(), live: live == Some(ix) },
        TranscriptItem::Tool(call) => tool_block(key, call),
        TranscriptItem::Permission { request, resolved: Some(decision) } => answered(key, request, decision),
        TranscriptItem::Permission { request, resolved: None } => permission(key, request),
        TranscriptItem::Plan(entries) => Block::Plan { key, steps: plan_steps(entries) },
        TranscriptItem::Error(message) => Block::Error { key, text: format::clean_error(message) },
        TranscriptItem::TurnEnd { reason, at_ms, usage } => match reason.as_str() {
            "end_turn" | "error" => Block::TurnEnd {
                key,
                at_ms: *at_ms,
                took: at_ms.zip(turn_start.or_else(|| turn_start_before(items, ix))).map(|(end, start)| sections::short_span(end.saturating_sub(start))),
                used: usage.as_ref().map(TurnUsage::total).map(|n| format!("{} tokens", format::compact_tokens(n))),
            },
            _ => Block::Divider { key, note: format::divider_note(reason) },
        },
    })
}

/// When the turn ending at `end` began: its user message's time.
fn turn_start_before(items: &[TranscriptItem], end: usize) -> Option<u64> {
    items[..end].iter().rev().find_map(|i| match i {
        TranscriptItem::User { at_ms, steered: false, .. } => Some(*at_ms),
        _ => None,
    })?
}

fn tool_block(key: String, call: &ToolCallInfo) -> Block {
    let (name, detail) = format::tool_parts(&call.title);
    let status = match (&call.blocked, &call.held, call.status) {
        (Some(_), _, _) => ToolState::Blocked,
        (_, Some(_), _) => ToolState::Held,
        (_, _, ToolStatus::Pending) => ToolState::Pending,
        (_, _, ToolStatus::InProgress) => ToolState::Running,
        (_, _, ToolStatus::Completed) => ToolState::Done,
        (_, _, ToolStatus::Failed) => ToolState::Failed,
    };
    let lines: Vec<&str> = call.output.lines().collect();
    Block::Tool {
        key,
        name,
        detail,
        tool_kind: if call.subagent { "agent".into() } else { call.kind.clone() },
        status,
        note: call.blocked.clone().or_else(|| call.held.clone()),
        output: lines.iter().take(TOOL_OUTPUT_LINES).copied().collect::<Vec<_>>().join("\n"),
        more_lines: lines.len().saturating_sub(TOOL_OUTPUT_LINES) as u32,
    }
}

fn answered(key: String, request: &PermissionRequest, decision: &PermissionDecision) -> Block {
    let (line, allowed) = format::permission_answer(request, decision);
    Block::Answered { key, line, allowed }
}

fn permission(key: String, request: &PermissionRequest) -> Block {
    let title = request.tool_call.title.clone().unwrap_or_else(|| request.tool_call.id.clone());
    let (name, detail) = format::tool_parts(&title);
    Block::Permission {
        key,
        request_id: request.request_id,
        heading: format::permission_heading(request).to_string(),
        name,
        detail,
        reason: request.reason.clone(),
        options: request.options.iter().map(|o| PermissionChoice { id: o.id.clone(), name: o.name.clone(), allow: o.kind.is_allow() }).collect(),
    }
}

/// How `old` became `new`; `None`: nothing changed.
pub fn change(old: &ThreadView, new: &ThreadView) -> Option<ViewChange> {
    let head = (old.head != new.head).then(|| new.head.clone());
    let first = old.blocks.iter().zip(&new.blocks).position(|(a, b)| a != b);
    let blocks = match first {
        None if old.blocks.len() == new.blocks.len() => BlocksChange::Same,
        None => {
            let from = old.blocks.len().min(new.blocks.len());
            BlocksChange::Replace { from: from as u32, blocks: new.blocks[from..].to_vec() }
        }
        Some(ix) => match (&old.blocks[ix], &new.blocks[ix]) {
            // Only the last reply grew: just what came.
            (Block::Reply { key: k1, markdown: was }, Block::Reply { key: k2, markdown: now })
                if k1 == k2 && ix + 1 == old.blocks.len() && ix + 1 == new.blocks.len() && now.starts_with(was.as_str()) =>
            {
                BlocksChange::AppendText { index: ix as u32, text: now[was.len()..].to_string() }
            }
            _ => BlocksChange::Replace { from: ix as u32, blocks: new.blocks[ix..].to_vec() },
        },
    };
    (head.is_some() || blocks != BlocksChange::Same).then_some(ViewChange { head, blocks })
}

/// `view` with `change` applied, as the phone does it (for tests, and to check a change).
pub fn apply(view: &mut ThreadView, change: &ViewChange) {
    if let Some(head) = &change.head {
        view.head = head.clone();
    }
    match &change.blocks {
        BlocksChange::Same => {}
        BlocksChange::Replace { from, blocks } => {
            view.blocks.truncate(*from as usize);
            view.blocks.extend(blocks.iter().cloned());
        }
        BlocksChange::AppendText { index, text } => {
            if let Some(Block::Reply { markdown, .. }) = view.blocks.get_mut(*index as usize) {
                markdown.push_str(text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use space_core::{PermissionKind, PermissionOption, SessionEvent, ToolCallPatch};

    use super::*;

    fn user(text: &str, at: u64) -> SessionEvent {
        SessionEvent::UserMessage { text: text.into(), quote: None, attachments: vec![], images: vec![], texts: vec![], at_ms: Some(at), id: Some(format!("m{at}")), steered: false }
    }

    fn tool(id: &str, kind: &str, status: ToolStatus) -> SessionEvent {
        SessionEvent::ToolCall(ToolCallInfo {
            id: id.into(),
            title: "Bash: cargo test".into(),
            kind: kind.into(),
            status,
            output: (1..=45).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n"),
            locations: vec![],
            blocked: None,
            held: None,
            subagent: false,
        })
    }

    fn state(events: &[SessionEvent]) -> SessionState {
        let mut s = SessionState::default();
        for e in events {
            s.apply(e);
        }
        s
    }

    fn facts() -> Facts<'static> {
        Facts {
            id: "t1",
            title: None,
            titled: false,
            project: Path::new("/tmp/space"),
            pinned: false,
            done: false,
            queued: vec![],
            starting: false,
            problem: None,
            models: &[],
            files: &NoFiles,
        }
    }

    #[test]
    fn work_folds_into_sections_with_the_apps_labels() {
        let s = state(&[
            user("fix it", 1_000),
            SessionEvent::TurnStarted,
            SessionEvent::AgentThought { text: "hm".into() },
            tool("a", "read", ToolStatus::Completed),
            tool("b", "execute", ToolStatus::Failed),
            SessionEvent::AgentText { text: "Fixed.".into() },
            SessionEvent::TurnEnded { stop_reason: "end_turn".into(), at_ms: Some(124_000), usage: None },
        ]);
        let view = thread_view(&s, &facts());
        let kinds: Vec<_> = view.blocks.iter().map(|b| serde_json::to_value(b).unwrap()["kind"].as_str().unwrap().to_string()).collect();
        assert_eq!(kinds, ["user", "section", "reply", "turnEnd"]);
        let Block::Section { label, failed, open, rows, live, .. } = &view.blocks[1] else { panic!() };
        assert_eq!((label.as_str(), *failed, *open, *live), ("Thought, read 1 file, ran 1 command", 1, false, false));
        assert_eq!(rows.len(), 3);
        let Block::Tool { output, more_lines, status, name, .. } = &rows[2] else { panic!() };
        assert_eq!((output.lines().count(), *more_lines, *status, name.as_str()), (40, 5, ToolState::Failed, "Bash"));
        let Block::TurnEnd { took, .. } = &view.blocks[3] else { panic!() };
        assert_eq!(took.as_deref(), Some("2m 3s"));
        assert_eq!(view.head.title, "fix it");
        assert_eq!(view.head.activity, None);
    }

    #[test]
    fn a_running_turn_shows_what_goes_on_once() {
        let mut events = vec![user("go", 1), SessionEvent::TurnStarted];
        // Nothing yet: the working row.
        assert_eq!(thread_view(&state(&events), &facts()).head.activity.as_deref(), Some("Working…"));
        // A live thought says so itself.
        events.push(SessionEvent::AgentThought { text: "hm".into() });
        let view = thread_view(&state(&events), &facts());
        assert_eq!(view.head.activity, None);
        assert!(matches!(&view.blocks[1], Block::Thought { live: true, .. }));
        // A running call in a live section: its spinner, no working row.
        events.push(tool("a", "read", ToolStatus::InProgress));
        let view = thread_view(&state(&events), &facts());
        assert_eq!(view.head.activity, None);
        let Block::Section { live, open, label, .. } = &view.blocks[1] else { panic!() };
        assert!(*live && *open);
        assert_eq!(label, "Thought, reading 1 file…");
    }

    #[test]
    fn a_waiting_permission_is_a_card_with_its_choices() {
        let request = PermissionRequest {
            request_id: 7,
            tool_call: ToolCallPatch { id: "a".into(), title: Some("Bash: rm -rf build".into()), ..Default::default() },
            options: vec![
                PermissionOption { id: "allow".into(), name: "Allow once".into(), kind: PermissionKind::AllowOnce },
                PermissionOption { id: "reject".into(), name: "Reject".into(), kind: PermissionKind::RejectOnce },
            ],
            reason: None,
        };
        let s = state(&[user("go", 1), SessionEvent::TurnStarted, SessionEvent::PermissionRequested(request.clone())]);
        let view = thread_view(&s, &facts());
        let Block::Permission { request_id, heading, name, detail, options, .. } = &view.blocks[1] else { panic!("{:?}", view.blocks) };
        assert_eq!((*request_id, heading.as_str(), name.as_str(), detail.as_str()), (7, "Permission needed", "Bash", "rm -rf build"));
        assert_eq!(options.iter().map(|o| o.allow).collect::<Vec<_>>(), [true, false]);
        assert_eq!(view.head.activity, None);
        // Answered, it's a line.
        let s = state(&[
            user("go", 1),
            SessionEvent::TurnStarted,
            SessionEvent::PermissionRequested(request),
            SessionEvent::PermissionResolved { request_id: 7, decision: PermissionDecision::Selected("allow".into()) },
        ]);
        let view = thread_view(&s, &facts());
        assert!(matches!(&view.blocks[1], Block::Answered { allowed: true, line, .. } if line == "Allow once · Bash rm -rf build"));
    }

    #[test]
    fn a_streaming_reply_sends_only_what_came() {
        let mut events = vec![user("go", 1), SessionEvent::TurnStarted, SessionEvent::AgentText { text: "Hel".into() }];
        let before = thread_view(&state(&events), &facts());
        events.push(SessionEvent::AgentText { text: "lo".into() });
        let after = thread_view(&state(&events), &facts());
        let change = change(&before, &after).expect("changed");
        assert_eq!(change.blocks, BlocksChange::AppendText { index: 1, text: "lo".into() });
        let mut view = before.clone();
        apply(&mut view, &change);
        assert_eq!(view, after);
        assert_eq!(super::change(&after, &after), None);
    }

    #[test]
    fn any_change_applied_to_the_old_view_gives_the_new_one() {
        // Every prefix of a turn against every later one: the change always rebuilds it.
        let events = vec![
            user("go", 1),
            SessionEvent::TurnStarted,
            SessionEvent::AgentThought { text: "hm".into() },
            tool("a", "read", ToolStatus::InProgress),
            SessionEvent::AgentText { text: "Now ".into() },
            SessionEvent::AgentText { text: "the fix.".into() },
            tool("b", "edit", ToolStatus::Completed),
            SessionEvent::Error { message: "session/prompt failed: boom".into() },
            SessionEvent::TurnEnded { stop_reason: "error".into(), at_ms: Some(9), usage: None },
            user("again", 10),
        ];
        let views: Vec<_> = (0..=events.len()).map(|n| thread_view(&state(&events[..n]), &facts())).collect();
        for (i, old) in views.iter().enumerate() {
            for new in &views[i..] {
                let mut v = old.clone();
                if let Some(c) = change(old, new) {
                    apply(&mut v, &c);
                }
                assert_eq!(&v, new);
            }
        }
        let last = views.last().unwrap();
        assert!(last.blocks.iter().any(|b| matches!(b, Block::Error { text, .. } if text == "boom")));
    }

    /// Changes between views of one turn as it goes, for the phone app's own `applyChange` to
    /// be checked against (`web/app/src/view-changes.json`; `just mobile-protocol` writes it).
    #[test]
    fn the_apps_apply_is_checked_against_these() {
        let events = vec![
            user("go", 1),
            SessionEvent::TurnStarted,
            SessionEvent::AgentThought { text: "hm".into() },
            tool("a", "read", ToolStatus::InProgress),
            SessionEvent::AgentText { text: "Now ".into() },
            SessionEvent::AgentText { text: "the fix.".into() },
            tool("b", "edit", ToolStatus::Completed),
            SessionEvent::Error { message: "boom".into() },
            SessionEvent::TurnEnded { stop_reason: "error".into(), at_ms: Some(9), usage: None },
            user("again", 10),
        ];
        let views: Vec<_> = (0..=events.len()).map(|n| thread_view(&state(&events[..n]), &facts())).collect();
        let mut cases = Vec::new();
        for i in 0..views.len() {
            for j in [i + 1, views.len() - 1] {
                if j > i && j < views.len() && let Some(c) = change(&views[i], &views[j]) {
                    cases.push(serde_json::json!({ "old": views[i], "change": c, "new": views[j] }));
                }
            }
        }
        let out = serde_json::to_string_pretty(&cases).unwrap() + "\n";
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/app/src/view-changes.json");
        if std::env::var_os("SPACE_WRITE_PROTOCOL").is_some() {
            std::fs::write(file, &out).unwrap();
        } else {
            assert!(std::fs::read_to_string(file).unwrap_or_default() == out, "web/app/src/view-changes.json is stale: run `just mobile-protocol`");
        }
    }

    #[test]
    fn a_message_lists_what_it_carried() {
        struct Look;
        impl Files for Look {
            fn size(&self, _: &Path) -> Option<u64> {
                Some(42)
            }
            fn preview(&self, p: &Path) -> Option<String> {
                Some(format!("first lines of {}", p.display()))
            }
        }
        let image = space_core::ImageRef { path: "/t/a.jpg".into(), mime: "image/jpeg".into(), width: 800, height: 600, name: Some("shot.png".into()) };
        let text = space_core::TextRef { path: "/t/b.txt".into(), mime: "text/plain".into(), chars: 5000 };
        let s = state(&[SessionEvent::UserMessage {
            text: "look".into(),
            quote: None,
            attachments: vec!["/t/files/x/notes.pdf".into()],
            images: vec![image],
            texts: vec![text],
            at_ms: None,
            id: Some("m".into()),
            steered: false,
        }]);
        let mut f = facts();
        f.files = &Look;
        let Block::User { attachments, .. } = &thread_view(&s, &f).blocks[0] else { panic!() };
        let kinds: Vec<_> = attachments.iter().map(|a| a.kind).collect();
        assert_eq!(kinds, [AttachmentKind::Image, AttachmentKind::Text, AttachmentKind::File]);
        assert_eq!((attachments[0].width, attachments[0].name.as_deref(), attachments[0].size), (Some(800), Some("shot.png"), Some(42)));
        assert_eq!((attachments[1].chars, attachments[1].preview.as_deref()), (Some(5000), Some("first lines of /t/b.txt")));
        assert_eq!((attachments[2].name.as_deref(), attachments[2].mime.as_str()), (Some("notes.pdf"), "application/pdf"));
        // Ids are stable, and differ by path.
        assert_eq!(attachments[0].id, attachment_id(Path::new("/t/a.jpg")));
        assert_ne!(attachments[0].id, attachments[1].id);
        assert_eq!(preview_of(&"line\n".repeat(20)).lines().count(), 8);
    }

    #[test]
    fn titles_follow_the_sidebar() {
        let s = state(&[user("please fix the login page\nit redirects", 1)]);
        assert_eq!(title(&s, None, false), "please fix the login page");
        assert_eq!(title(&s, Some("Fix login redirect"), true), "Fix login redirect");
        assert_eq!(title(&SessionState::default(), Some("Saved"), false), "Saved");
        assert_eq!(title(&SessionState::default(), None, false), "New thread");
    }
}
