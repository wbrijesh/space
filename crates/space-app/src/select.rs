//! Selecting several threads in the sidebar, as in the Finder: ⌘-click adds a row to the selection
//! or takes it out, ⇧-click selects the rows from the last one clicked (in the order shown, within
//! the list shown: the inbox, the Done view or the search results), and a plain click goes back to
//! one thread. Esc clears it. The thread shown doesn't change while you select; it counts as
//! selected when you start.
//!
//! With several selected, a selected row's right-click menu and the shortcuts act on all of them and
//! say how many: Mark as Done (one notice, one Undo for all) and Pin in the inbox, Reopen and
//! Delete (one confirmation) in Done, and in search results whichever fits each. Rename stays one
//! thread. The selection is kept by thread id, so done threads work too; switching lists clears
//! it.

use gpui::*;

use crate::app::SpaceApp;

/// The selection: thread ids, in the order selected, and the row a ⇧-click selects from.
#[derive(Default)]
pub(crate) struct Marks {
    pub(crate) ids: Vec<String>,
    anchor: Option<String>,
}

impl SpaceApp {
    /// The thread ids of the list the sidebar shows, in its order (each once).
    fn shown_ids(&self) -> Vec<String> {
        if self.searching() {
            space_core::sidebar::shown_keys(&self.search_rows())
        } else if self.showing_done() {
            space_core::sidebar::shown_keys(&self.done_rows())
        } else {
            self.listed_threads().into_iter().filter_map(|k| self.thread(k).map(|t| t.id.clone())).collect()
        }
    }

    /// A click on row `id` with ⌘ or ⇧: change the selection, and say so (`true`). A plain
    /// click clears it (`false`: the click opens the thread as usual).
    pub(crate) fn click_row(&mut self, id: &str, e: &ClickEvent, cx: &mut Context<Self>) -> bool {
        let m = e.modifiers();
        if !(m.platform || m.shift) || m.alt || m.control {
            self.clear_marks(cx);
            return false;
        }
        let shown = self.shown_ids();
        let current = self.current().filter(|_| !self.show_settings).map(|t| t.id.clone()).filter(|c| shown.contains(c));
        if m.shift {
            let from = self.marks.anchor.clone().or(current).unwrap_or_else(|| id.to_string());
            let (a, b) = (shown.iter().position(|s| *s == from), shown.iter().position(|s| s == id));
            self.marks.ids = match (a, b) {
                (Some(a), Some(b)) => shown[a.min(b)..=a.max(b)].to_vec(),
                _ => vec![id.to_string()],
            };
            self.marks.anchor = Some(from);
        } else {
            // The thread shown is selected when selecting starts.
            if self.marks.ids.is_empty()
                && let Some(c) = current
            {
                self.marks.ids.push(c);
            }
            if let Some(ix) = self.marks.ids.iter().position(|s| s == id) {
                self.marks.ids.remove(ix);
            } else {
                self.marks.ids.push(id.to_string());
            }
            self.marks.anchor = Some(id.to_string());
        }
        cx.notify();
        true
    }

    /// Clear the selection (back to the one thread shown).
    pub(crate) fn clear_marks(&mut self, cx: &mut Context<Self>) {
        if !self.marks.ids.is_empty() || self.marks.anchor.is_some() {
            self.marks = Marks::default();
            cx.notify();
        }
    }

    /// Row `id` is selected (beside the thread shown).
    pub(crate) fn marked(&self, id: &str) -> bool {
        self.marks.ids.iter().any(|m| m == id)
    }

    /// What an action on row `id` acts on: the selection, if `id` is in it and it has several;
    /// else none (the row alone).
    fn many_for(&self, id: &str) -> Option<Vec<String>> {
        (self.marks.ids.len() > 1 && self.marked(id)).then(|| self.marks.ids.clone())
    }

    /// The selected inbox threads, by key, in the order shown.
    fn inbox_of(&self, ids: &[String]) -> Vec<u64> {
        self.listed_threads()
            .into_iter()
            .chain(self.threads.iter().filter(|t| t.done_ms.is_none()).map(|t| t.key))
            .filter(|k| self.thread(*k).is_some_and(|t| t.done_ms.is_none() && ids.contains(&t.id)))
            .fold(Vec::new(), |mut v, k| {
                if !v.contains(&k) {
                    v.push(k);
                }
                v
            })
    }

    /// The selected done threads, by id.
    fn done_of(&self, ids: &[String]) -> Vec<String> {
        ids.iter().filter(|id| self.done_threads.iter().any(|m| m.id == **id)).cloned().collect()
    }

    /// How many threads row `id`'s menu acts on: in the inbox (`done` false) or done.
    pub(crate) fn menu_count(&self, id: &str, done: bool) -> usize {
        match self.many_for(id) {
            Some(ids) if done => self.done_of(&ids).len().max(1),
            Some(ids) => self.inbox_of(&ids).len().max(1),
            None => 1,
        }
    }

    /// Whether every inbox thread row `key`'s Pin acts on is pinned (its menu says Unpin).
    pub(crate) fn menu_pinned(&self, key: u64) -> bool {
        let Some(id) = self.thread(key).map(|t| t.id.clone()) else { return false };
        match self.many_for(&id) {
            Some(ids) => self.inbox_of(&ids).iter().all(|k| self.thread(*k).is_some_and(|t| t.pinned_ms.is_some())),
            None => self.thread(key).is_some_and(|t| t.pinned_ms.is_some()),
        }
    }

    /// A row's Mark as Done (its button or menu): the selection's inbox threads if it's in it,
    /// else the thread.
    pub(crate) fn row_done(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let many = self.thread(key).and_then(|t| self.many_for(&t.id.clone()));
        match many {
            Some(ids) => {
                let keys = self.inbox_of(&ids);
                self.mark_done_many(keys, window, cx);
            }
            None => self.mark_done(key, window, cx),
        }
    }

    /// A row's Pin or Unpin: the selection's inbox threads (all pinned, unless every one is
    /// already, then all unpinned), else the thread.
    pub(crate) fn row_pin(&mut self, key: u64, cx: &mut Context<Self>) {
        let many = self.thread(key).and_then(|t| self.many_for(&t.id.clone()));
        match many {
            Some(ids) => {
                let keys = self.inbox_of(&ids);
                self.pin_many(keys, cx);
            }
            None => self.toggle_pin(key, cx),
        }
    }

    /// A done row's Reopen: the selection's done threads, else the thread.
    pub(crate) fn row_reopen(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.many_for(id) {
            Some(ids) => {
                let done = self.done_of(&ids);
                self.reopen_many(done, window, cx);
            }
            None => self.reopen_thread(id, window, cx),
        }
    }

    /// A done row's Delete…: the selection's done threads (one confirmation), else the thread.
    pub(crate) fn row_delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.many_for(&id) {
            Some(ids) => {
                let done = self.done_of(&ids);
                self.delete_many(done, window, cx);
            }
            None => self.delete_done(id, window, cx),
        }
    }

    /// ⇧⌘W with several selected: the inbox ones are marked done and the done ones reopened.
    /// `false`: nothing is selected (it acts on the thread shown).
    pub(crate) fn marks_done_or_reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.marks.ids.len() < 2 {
            return false;
        }
        let ids = self.marks.ids.clone();
        let (inbox, done) = (self.inbox_of(&ids), self.done_of(&ids));
        if !inbox.is_empty() {
            self.mark_done_many(inbox, window, cx);
        }
        if !done.is_empty() {
            self.reopen_many(done, window, cx);
        }
        true
    }

    /// ⇧⌘P with several selected. `false`: nothing is selected.
    pub(crate) fn marks_pin(&mut self, cx: &mut Context<Self>) -> bool {
        if self.marks.ids.len() < 2 {
            return false;
        }
        let keys = self.inbox_of(&self.marks.ids.clone());
        self.pin_many(keys, cx);
        true
    }

    /// ⌘⌫ with several selected: the done ones are deleted (one confirmation). `false`: nothing
    /// is selected.
    pub(crate) fn marks_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.marks.ids.len() < 2 {
            return false;
        }
        let done = self.done_of(&self.marks.ids.clone());
        if !done.is_empty() {
            self.delete_many(done, window, cx);
        }
        true
    }

    /// Mark `keys` done together: one notice, one Undo. The thread shown, if it's among them,
    /// gives way first to the row below them (else above, as `next_after`).
    fn mark_done_many(&mut self, keys: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let keys: Vec<u64> = keys.into_iter().filter(|k| self.thread(*k).is_some_and(|t| t.done_ms.is_none())).collect();
        self.clear_marks(cx);
        match keys.as_slice() {
            [] => return,
            [one] => return self.mark_done(*one, window, cx),
            _ => {}
        }
        if !self.saving_threads() {
            let answer = window.prompt(PromptLevel::Warning, &format!("Mark {} threads as done?", keys.len()), Some("Can't be reopened"), &["Mark as Done", "Cancel"], cx);
            cx.spawn_in(window, async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update_in(cx, |this, window, cx| this.finish_many(&keys, window, cx));
                }
            })
            .detach();
            return;
        }
        let running = keys.iter().filter(|k| self.thread(**k).is_some_and(|t| t.state.running)).count();
        let ids: Vec<String> = keys.iter().filter_map(|k| self.thread(*k).filter(|t| !t.is_empty()).map(|t| t.id.clone())).collect();
        self.finish_many(&keys, window, cx);
        let stopped = (running > 0).then_some(if running == 1 { "A turn was stopped." } else { "Their turns were stopped." });
        self.done_notice(ids, format!("{} threads", keys.len()), stopped, cx);
    }

    /// Take `keys` off the sidebar, done: what's shown moves off them first.
    fn finish_many(&mut self, keys: &[u64], window: &mut Window, cx: &mut Context<Self>) {
        if let Some(shown) = self.selected.filter(|s| keys.contains(s)) {
            let shown_list = space_core::sidebar::shown_keys(&self.sidebar_rows());
            let at = shown_list.iter().position(|k| *k == shown);
            let below = at.and_then(|ix| shown_list[ix + 1..].iter().find(|k| !keys.contains(k)));
            let above = at.and_then(|ix| shown_list[..ix].iter().rev().find(|k| !keys.contains(k)));
            let next = below.or(above).copied().or_else(|| shown_list.iter().find(|k| !keys.contains(k)).copied());
            match next {
                Some(next) => self.select_inner(next, false, window, cx),
                None => self.new_thread(None, window, cx),
            }
        }
        for key in keys {
            self.finish_thread(*key, window, cx);
        }
    }

    /// Pin every one of `keys`, or unpin them all when every one is pinned already.
    fn pin_many(&mut self, keys: Vec<u64>, cx: &mut Context<Self>) {
        self.clear_marks(cx);
        let all = keys.iter().all(|k| self.thread(*k).is_some_and(|t| t.pinned_ms.is_some()));
        for key in keys {
            if self.thread(key).is_some_and(|t| t.pinned_ms.is_some() == all) {
                self.toggle_pin(key, cx);
            }
        }
    }

    /// Reopen the done threads `ids`.
    fn reopen_many(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_marks(cx);
        for id in ids {
            self.reopen_thread(&id, window, cx);
        }
    }

    /// Delete the done threads `ids` for good, once you confirm.
    fn delete_many(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        match ids.as_slice() {
            [] => return,
            [one] => return self.delete_done(one.clone(), window, cx),
            _ => {}
        }
        let answer = window.prompt(PromptLevel::Warning, &format!("Delete {} threads?", ids.len()), Some("This can't be undone."), &["Delete", "Cancel"], cx);
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.clear_marks(cx);
                    for id in &ids {
                        this.delete_done_now(id, window, cx);
                    }
                });
            }
        })
        .detach();
    }
}

#[cfg(feature = "dev")]
impl SpaceApp {
    /// Devscripts' `pick`: a click on the shown row titled `title`, with `modifiers` held.
    pub(crate) fn script_pick(&mut self, title: &str, modifiers: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let title_of = |id: &str| {
            self.threads.iter().find(|t| t.id == id).map(|t| t.title()).or_else(|| self.done_threads.iter().find(|m| m.id == id).map(|m| m.title.clone()))
        };
        let Some(id) = self.shown_ids().into_iter().find(|id| title_of(id).as_deref() == Some(title)) else {
            eprintln!("script: pick: no row `{title}`");
            return;
        };
        let up = MouseUpEvent { button: MouseButton::Left, position: Point::default(), modifiers, click_count: 1 };
        let down = MouseDownEvent { button: MouseButton::Left, position: Point::default(), modifiers, click_count: 1, first_mouse: false };
        let e = ClickEvent::Mouse(MouseClickEvent { down, up });
        if self.click_row(&id, &e, cx) {
            return;
        }
        if self.searching() {
            self.open_search_result(&id, window, cx);
        } else if let Some(key) = self.threads.iter().find(|t| t.id == id && t.done_ms.is_none()).map(|t| t.key) {
            self.select_thread(key, window, cx);
        } else {
            self.view_done_thread(&id, window, cx);
        }
    }
}
