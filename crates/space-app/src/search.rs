//! Thread search (⇧⌘F, or 🔍 in the title bar). It takes the sidebar's place over its threads
//! (Settings stay at its foot) and toggles back the same way. What's searched, and how, is
//! `space_core::search`; the server does it (`host.search_threads`), as you type. The threads that
//! match are grouped by project as the sidebar is (pinned projects first, then A to Z), the inbox's
//! newest started first in each, then done ones (with Include Done, kept in settings). ↑/↓ move
//! through them, Enter (or a click) opens one with its find bar showing the query, and the
//! search stays shown to try the next. Esc in an empty field closes it. Whether it's shown, and
//! its query, come back at the next launch (`drafts.json`); the results are searched afresh.

use gpui::component::input::{InputEvent, InputState};
use gpui::*;
use space_core::search::ThreadHit;
use space_core::sidebar::{Item, Layout, Row};

use crate::app::SpaceApp;

/// How long typing pauses before it's searched.
const DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(150);

pub(crate) struct Search {
    pub(crate) open: bool,
    pub(crate) input: Entity<InputState>,
    /// The results, and the query and Include Done they're for.
    pub(crate) hits: Vec<ThreadHit>,
    pub(crate) searched: Option<(String, bool)>,
    /// A search is on its way.
    pub(crate) busy: bool,
    generation: u64,
    /// The result ↑/↓ point at (Enter opens it), by thread id.
    pub(crate) cursor: Option<String>,
    _sub: Subscription,
}

impl SpaceApp {
    /// ⇧⌘F or 🔍: show thread search, or go back to the threads.
    pub(crate) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.as_ref().is_some_and(|s| s.open) && !self.show_settings {
            self.close_search(window, cx);
        } else {
            self.open_search(None, window, cx);
        }
    }

    /// Show thread search (with `query` in its field, if given) and put the cursor in it.
    pub(crate) fn open_search(&mut self, query: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_settings {
            self.close_settings(window, cx);
        }
        if !self.sidebar_open {
            self.toggle_sidebar(cx);
        }
        if self.search.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search threads"));
            let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Change => this.search_soon(cx),
                InputEvent::PressEnter { .. } => this.open_search_cursor(window, cx),
                _ => {}
            });
            self.search = Some(Search { open: false, input, hits: Vec::new(), searched: None, busy: false, generation: 0, cursor: None, _sub: sub });
        }
        self.done_view = false;
        self.clear_marks(cx);
        let Some(search) = self.search.as_mut() else { return };
        search.open = true;
        if let Some(q) = query {
            search.input.update(cx, |s, cx| s.set_value(q, window, cx));
        }
        search.input.update(cx, |s, cx| {
            s.focus(window, cx);
            s.select_all(window, cx);
        });
        self.search_soon(cx);
        cx.notify();
    }

    /// Back to the threads (the query is kept for next time); the composer gets the focus.
    pub(crate) fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_marks(cx);
        let Some(search) = self.search.as_mut().filter(|s| s.open) else { return };
        search.open = false;
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// Esc in the field: clear it, or close search when it's empty.
    pub(crate) fn escape_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(search) = self.search.as_ref() else { return };
        if search.input.read(cx).value().is_empty() {
            self.close_search(window, cx);
        } else {
            search.input.update(cx, |s, cx| s.set_value("", window, cx));
            self.search_soon(cx);
        }
    }

    pub(crate) fn searching(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.open) && !self.show_settings
    }

    /// Search done threads too, or not (kept in settings), and search again.
    pub(crate) fn set_search_done(&mut self, done: bool, cx: &mut Context<Self>) {
        self.settings.update(|s| s.search_done = done);
        self.search_soon(cx);
        cx.notify();
    }

    /// Search for what's in the field once typing pauses (at once when it's cleared).
    fn search_soon(&mut self, cx: &mut Context<Self>) {
        let done = self.settings.settings.search_done;
        let Some(search) = self.search.as_mut() else { return };
        let query = search.input.read(cx).value().to_string();
        if search.searched.as_ref().is_some_and(|(q, d)| *q == query && *d == done) {
            return;
        }
        search.generation += 1;
        let generation = search.generation;
        if query.trim().is_empty() {
            search.hits.clear();
            search.searched = Some((query, done));
            search.busy = false;
            search.cursor = None;
            cx.notify();
            return;
        }
        search.busy = true;
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let current = this.update(cx, |this, _| this.search.as_ref().is_some_and(|s| s.generation == generation)).unwrap_or(false);
            if !current {
                return;
            }
            let hits = host.search_threads(&query, done).await;
            let _ = this.update(cx, |this, cx| {
                let Some(search) = this.search.as_mut().filter(|s| s.generation == generation) else { return };
                search.busy = false;
                match hits {
                    Ok(hits) => search.hits = hits,
                    Err(e) => {
                        tracing::warn!("searching threads: {e:#}");
                        search.hits.clear();
                    }
                }
                search.searched = Some((query, done));
                // The cursor stays on its thread if that still matches.
                if search.cursor.as_ref().is_some_and(|c| !search.hits.iter().any(|h| h.thread_id == *c)) {
                    search.cursor = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The results' rows, by thread id: grouped as the sidebar, always expanded, the inbox's
    /// threads before done ones in each project.
    pub(crate) fn search_rows(&self) -> Vec<Row<String>> {
        let Some(search) = self.search.as_ref() else { return Vec::new() };
        // An inbox thread sorts above every done one: its time with the top bit set.
        const INBOX: u64 = 1 << 63;
        let found: Vec<(String, u64, std::path::PathBuf)> = search
            .hits
            .iter()
            .filter_map(|h| {
                if let Some(t) = self.threads.iter().find(|t| t.id == h.thread_id && t.done_ms.is_none()) {
                    return Some((h.thread_id.clone(), INBOX | t.started_ms(), t.project.clone()));
                }
                let m = self.done_threads.iter().find(|m| m.id == h.thread_id)?;
                Some((h.thread_id.clone(), m.created_ms & !INBOX, self.project_of(std::path::Path::new(&m.project))))
            })
            .collect();
        let items: Vec<Item<String>> = found.iter().map(|(id, at, project)| Item { key: id.clone(), pinned: false, at_ms: *at, project }).collect();
        let home = space_ui::format::dirs_home();
        let layout = Layout { pinned_projects: &self.settings.settings.pinned_projects, collapsed: &[], home: home.as_deref(), pinned_section: false };
        space_core::sidebar::rows(&items, &layout)
    }

    /// What a result shows: its title, whether it's done, and the line it matched in.
    pub(crate) fn search_result(&self, id: &str) -> Option<(String, bool, Option<String>)> {
        let hit = self.search.as_ref()?.hits.iter().find(|h| h.thread_id == id)?;
        let snippet = hit.hit.snippet.clone();
        if let Some(t) = self.threads.iter().find(|t| t.id == id && t.done_ms.is_none()) {
            return Some((t.title(), false, snippet));
        }
        let m = self.done_threads.iter().find(|m| m.id == id)?;
        Some((m.title.clone(), true, snippet))
    }

    /// ↑ (-1) / ↓ (1): move the cursor through the results.
    pub(crate) fn move_search_cursor(&mut self, delta: isize, cx: &mut Context<Self>) {
        let ids = space_core::sidebar::shown_keys(&self.search_rows());
        let Some(search) = self.search.as_mut() else { return };
        if ids.is_empty() {
            return;
        }
        let at = search.cursor.as_ref().and_then(|c| ids.iter().position(|i| i == c));
        let next = match at {
            Some(ix) => ix.saturating_add_signed(delta).min(ids.len() - 1),
            None if delta > 0 => 0,
            None => ids.len() - 1,
        };
        search.cursor = Some(ids[next].clone());
        if let Some(row) = self.search_rows().iter().position(|r| matches!(r, Row::Thread { key, .. } if *key == ids[next])) {
            self.sidebar_list.scroll_to_reveal_item(row);
        }
        cx.notify();
    }

    /// Enter: open the result the cursor is on (the first if it's on none).
    fn open_search_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cursor = self.search.as_ref().and_then(|s| s.cursor.clone());
        let id = cursor.or_else(|| space_core::sidebar::shown_keys(&self.search_rows()).into_iter().next());
        if let Some(id) = id {
            self.open_search_result(&id, window, cx);
        }
    }

    /// Open result `id` (a done one to read) with its find bar showing what was searched: the
    /// query if it's one word, else its longest word (find looks for one piece of text).
    pub(crate) fn open_search_result(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.threads.iter().find(|t| t.id == id && t.done_ms.is_none()).map(|t| t.key) {
            self.select_thread(key, window, cx);
        } else {
            self.view_done_thread(id, window, cx);
        }
        let query = self.search.as_ref().map(|s| s.input.read(cx).value().to_string()).unwrap_or_default();
        if let Some(s) = self.search.as_mut() {
            s.cursor = Some(id.to_string());
        }
        let word = query.split_whitespace().max_by_key(|w| w.chars().count()).unwrap_or_default().to_string();
        if word.is_empty() {
            return;
        }
        self.open_find(window, cx);
        if let Some(find) = self.find.as_ref() {
            find.input.update(cx, |s, cx| {
                s.set_value(word, window, cx);
                s.select_all(window, cx);
            });
        }
        cx.notify();
    }

    /// What `drafts.json` keeps of the search: its query while it's shown.
    pub(crate) fn search_to_keep(&self, cx: &App) -> Option<String> {
        self.search.as_ref().filter(|s| s.open).map(|s| s.input.read(cx).value().to_string())
    }
}
