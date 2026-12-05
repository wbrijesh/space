//! Searching threads: what of a thread is searched, and how a query matches. Searched: its title,
//! its project's name (so typing a project's name lists its threads), your messages with what
//! they quote and their long pastes, the agent's replies and thinking, and the titles and paths
//! of tool calls; side chats count as their thread's. Not searched: tool output (file contents,
//! logs and diffs would match nearly everything) and pictures.
//!
//! A query is words; each must appear somewhere in the thread (not necessarily together), case
//! aside. A hit says where it matched best (title first, then project, your messages, replies,
//! thinking, tool calls) and, for a match inside the thread, a line around it.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::SessionEvent;

/// Where a thread matched, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
    Title,
    Project,
    Message,
    Reply,
    Thinking,
    Tool,
}

/// A thread's searchable text, built from its events as they come.
#[derive(Debug, Clone, Default)]
pub struct Doc {
    parts: Vec<Part>,
}

#[derive(Debug, Clone)]
struct Part {
    field: Field,
    text: String,
    lower: String,
}

impl Doc {
    pub fn from_events<'a>(events: impl IntoIterator<Item = &'a SessionEvent>, read_text: impl Fn(&Path) -> Option<String>) -> Self {
        let mut doc = Self::default();
        for e in events {
            doc.apply(e, &read_text);
        }
        doc
    }

    /// Add what `event` says. Replies and thinking stream in pieces: a piece goes on the part
    /// before it while that's the same kind. `read_text` reads a long paste's file.
    pub fn apply(&mut self, event: &SessionEvent, read_text: impl Fn(&Path) -> Option<String>) {
        match event {
            SessionEvent::UserMessage { text, quote, texts, .. } => {
                for t in quote.iter().chain(std::iter::once(text)) {
                    self.push(Field::Message, t, false);
                }
                for paste in texts {
                    if let Some(t) = read_text(&paste.path) {
                        self.push(Field::Message, &t, false);
                    }
                }
            }
            SessionEvent::AgentText { text } => self.push(Field::Reply, text, true),
            SessionEvent::AgentThought { text } => self.push(Field::Thinking, text, true),
            SessionEvent::ToolCall(call) => {
                self.push(Field::Tool, &call.title, false);
                for l in &call.locations {
                    self.push(Field::Tool, l, false);
                }
            }
            SessionEvent::ToolCallUpdate(patch) => {
                for t in patch.title.iter().chain(patch.locations.iter().flatten()) {
                    self.push(Field::Tool, t, false);
                }
            }
            _ => {}
        }
    }

    fn push(&mut self, field: Field, text: &str, streamed: bool) {
        if text.trim().is_empty() && !streamed {
            return;
        }
        match self.parts.last_mut() {
            Some(last) if streamed && last.field == field => {
                last.text.push_str(text);
                last.lower.push_str(&text.to_lowercase());
            }
            _ => self.parts.push(Part { field, text: text.to_string(), lower: text.to_lowercase() }),
        }
    }
}

/// A query's words, lower case. Empty: it matches nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Query {
    words: Vec<String>,
}

impl Query {
    pub fn new(text: &str) -> Self {
        let mut words: Vec<String> = Vec::new();
        for w in text.split_whitespace().map(str::to_lowercase) {
            if !words.contains(&w) {
                words.push(w);
            }
        }
        Self { words }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// How a thread matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub field: Field,
    /// For a match inside the thread: a line around it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

/// A thread that matched (`host.search_threads`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHit {
    pub thread_id: String,
    #[serde(flatten)]
    pub hit: Hit,
}

/// How the thread called `title`, in the project called `project`, with its text in `docs` (its
/// own and its side chats'), matches `query`, if it does.
pub fn matches(query: &Query, title: &str, project: &str, docs: &[&Doc]) -> Option<Hit> {
    if query.is_empty() {
        return None;
    }
    let (title_l, project_l) = (title.to_lowercase(), project.to_lowercase());
    let parts = || docs.iter().flat_map(|d| d.parts.iter());
    let found = |w: &str| title_l.contains(w) || project_l.contains(w) || parts().any(|p| p.lower.contains(w));
    if !query.words.iter().all(|w| found(w)) {
        return None;
    }
    let count = |text: &str| query.words.iter().filter(|w| text.contains(w.as_str())).count();
    // The part with the most of the words; the better field among equals.
    let candidates = [(count(&title_l), Field::Title, None), (count(&project_l), Field::Project, None)]
        .into_iter()
        .chain(parts().map(|p| (count(&p.lower), p.field, Some(p))));
    let (_, field, part) = candidates.filter(|(n, _, _)| *n > 0).fold(None::<(usize, Field, Option<&Part>)>, |best, c| match best {
        Some(b) if b.0 > c.0 || (b.0 == c.0 && b.1 <= c.1) => Some(b),
        _ => Some(c),
    })?;
    let snippet = part.map(|p| snippet(p, &query.words));
    Some(Hit { field, snippet })
}

/// About this many characters of context go before the match in a snippet.
const BEFORE: usize = 30;
/// A snippet is at most this many characters.
const SNIPPET: usize = 120;

/// One line of `part` around the first of `words` it has, with "…" where it's cut.
fn snippet(part: &Part, words: &[String]) -> String {
    let at = words.iter().filter_map(|w| part.lower.find(w.as_str())).min().unwrap_or(0);
    // Where the match is in the text, by characters (lower case can change byte lengths).
    let at_char = part.lower[..at].chars().count();
    let chars: Vec<char> = part.text.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect();
    let at_char = at_char.min(chars.len());
    let start = at_char.saturating_sub(BEFORE);
    let end = (start + SNIPPET).min(chars.len());
    let mut s: String = chars[start..end].iter().collect::<String>();
    s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if start > 0 {
        s.insert(0, '…');
    }
    if end < chars.len() {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::{Doc, Field, Query, matches};
    use crate::SessionEvent;
    use crate::session::{ToolCallInfo, ToolStatus};

    fn doc(events: &[SessionEvent]) -> Doc {
        Doc::from_events(events, |_| Some("a long paste about Kubernetes".into()))
    }

    fn user(text: &str) -> SessionEvent {
        SessionEvent::UserMessage { text: text.into(), quote: None, attachments: vec![], images: vec![], texts: vec![], at_ms: None, id: None, steered: false }
    }

    fn tool(title: &str, output: &str) -> SessionEvent {
        SessionEvent::ToolCall(ToolCallInfo {
            id: "t".into(),
            title: title.into(),
            kind: "execute".into(),
            status: ToolStatus::Completed,
            output: output.into(),
            locations: vec!["src/auth.rs".into()],
            blocked: None,
            held: None,
            subagent: false,
        })
    }

    #[test]
    fn every_word_must_be_somewhere_in_the_thread_case_aside() {
        let d = doc(&[
            user("Why does the Migration fail?"),
            SessionEvent::AgentText { text: "The migration fails because the ".into() },
            SessionEvent::AgentText { text: "index already exists.".into() },
        ]);
        let hit = |q: &str| matches(&Query::new(q), "Fix the DB", "space", &[&d]);
        // Across a reply streamed in pieces, and across title and content.
        assert_eq!(hit("because the index").map(|h| h.field), Some(Field::Reply));
        // "db" is in the title, "index" in a reply: a tie goes to the title.
        assert_eq!(hit("db index").map(|h| h.field), Some(Field::Title));
        assert_eq!(hit("MIGRATION").map(|h| h.field), Some(Field::Message));
        assert_eq!(hit("migration nowhere"), None);
        assert_eq!(hit("   "), None);
        // The title wins when it has as many of the words; the project's name matches too.
        assert_eq!(hit("fix"), Some(super::Hit { field: Field::Title, snippet: None }));
        assert_eq!(hit("space").map(|h| h.field), Some(Field::Project));
    }

    #[test]
    fn thinking_tool_titles_paths_and_pastes_count_but_tool_output_does_not() {
        let mut d = doc(&[tool("cargo test -p space-core", "test result: ok. 51 passed")]);
        d.apply(&SessionEvent::AgentThought { text: "Maybe the cache is stale".into() }, |_| None);
        let paste = SessionEvent::UserMessage {
            text: "see this".into(),
            quote: Some("quoted words".into()),
            attachments: vec![],
            images: vec![],
            texts: vec![crate::session::TextRef { path: "p.txt".into(), mime: "text/plain".into(), chars: 5000 }],
            at_ms: None,
            id: None,
            steered: false,
        };
        d.apply(&paste, |_| Some("a long paste about Kubernetes".into()));
        let field = |q: &str| matches(&Query::new(q), "t", "p", &[&d]).map(|h| h.field);
        assert_eq!(field("cargo"), Some(Field::Tool));
        assert_eq!(field("auth.rs"), Some(Field::Tool));
        assert_eq!(field("stale cache"), Some(Field::Thinking));
        assert_eq!(field("kubernetes"), Some(Field::Message));
        assert_eq!(field("quoted"), Some(Field::Message));
        assert_eq!(field("passed"), None, "tool output isn't searched");
    }

    #[test]
    fn a_snippet_is_one_line_around_the_match() {
        let long = format!("{}needle in the haystack\nand more{}", "x ".repeat(60), " y".repeat(80));
        let d = doc(&[SessionEvent::AgentText { text: long }]);
        let snippet = matches(&Query::new("needle"), "t", "p", &[&d]).unwrap().snippet.unwrap();
        assert!(snippet.starts_with('…') && snippet.ends_with('…'), "{snippet}");
        assert!(snippet.contains("needle in the haystack and more"), "{snippet}");
        assert!(snippet.chars().count() <= 122);
        // Side chats count as the thread's.
        let side = doc(&[user("a side question")]);
        assert_eq!(matches(&Query::new("side"), "t", "p", &[&Doc::default(), &side]).map(|h| h.field), Some(Field::Message));
    }
}
