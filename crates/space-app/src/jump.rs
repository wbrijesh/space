//! Jumping to threads from the keyboard.
//!
//! Holding ⌘ numbers the thread rows in view, from the top of what's shown (1, 2, … 10, 11 …:
//! scrolling renumbers them). Headers aren't numbered; a pinned thread, listed under Pinned and
//! under its project, has a number in each place. Typing a number while ⌘ is held picks a row, and letting go of ⌘
//! goes to it, so two digits work (⌘ held, 1, 2, release: row 12). That works at once, but the
//! numbers only show once ⌘ has been held for [`NUMBERS_AFTER`]: a quick ⌘ shortcut, or ⌘ and a
//! number you know, doesn't flash them. Rows the digits typed so far
//! no longer lead to fade. Any other ⌘ shortcut (⌘J, ⌘N…) hides the numbers at once, until ⌘
//! is pressed again. ⌘⌥↓ / ⌘⌥↑ step to the next or previous thread in the list.

use std::ops::Range;
use std::time::Duration;

use gpui::*;

use crate::app::SpaceApp;
use space_core::sidebar::Row;

use crate::pin::SidebarRow;

/// How long ⌘ alone is held before the sidebar shows the rows' numbers. Someone who knows the
/// number has typed it well before this; holding ⌘ this long means looking for them.
pub(crate) const NUMBERS_AFTER: Duration = Duration::from_millis(300);

/// ⌘ and a digit, nothing else: a thread number.
pub(crate) fn is_number_key(k: &Keystroke) -> bool {
    let m = &k.modifiers;
    m.platform && !m.alt && !m.control && !m.shift && k.key.len() == 1 && k.key.chars().all(|c| c.is_ascii_digit())
}

impl SpaceApp {
    /// Another ⌘ shortcut: hide the numbers and forget the digits until ⌘ is pressed again.
    pub(crate) fn cmd_shortcut(&mut self, cx: &mut Context<Self>) {
        if !self.cmd_other || !self.cmd_digits.is_empty() {
            self.cmd_other = true;
            self.cmd_digits.clear();
            cx.notify();
        }
    }


    /// The listed rows in view (as last laid out); all of them before the first layout. A row
    /// counts when its middle is in view.
    fn rows_in_view(&self, count: usize) -> Range<usize> {
        let view = self.sidebar_list.viewport_bounds();
        if view.size.height <= px(0.) {
            return 0..count;
        }
        let (top, bottom) = (view.top(), view.bottom());
        let shown = |ix: usize| self.sidebar_list.bounds_for_item(ix).is_some_and(|b| (top..=bottom).contains(&b.center().y));
        match (0..count).find(|ix| shown(*ix)) {
            Some(first) => first..(first..count).take_while(|ix| shown(*ix)).last().map_or(first, |l| l + 1),
            None => 0..0,
        }
    }

    /// ⌘ alone went down (`true`) or isn't held any more: the numbers show after
    /// [`NUMBERS_AFTER`] if it's still held then, and go at once.
    pub(crate) fn cmd_alone_changed(&mut self, alone: bool, cx: &mut Context<Self>) {
        self.cmd_numbers = false;
        if !alone {
            return;
        }
        self.cmd_press += 1;
        let press = self.cmd_press;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NUMBERS_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                if this.cmd_press == press && this.cmd_alone {
                    this.cmd_numbers = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Which of the sidebar's rows are threads, what ⌘-numbers count: the search results'
    /// while searching, the Done view's while it's shown, else the inbox's (headers aren't).
    fn numbered(&self) -> Vec<bool> {
        if self.searching() {
            self.search_rows().iter().map(|r| matches!(r, Row::Thread { .. })).collect()
        } else if self.showing_done() {
            self.done_rows().iter().map(|r| matches!(r, Row::Thread { .. })).collect()
        } else {
            self.sidebar_rows().iter().map(|r| matches!(r, SidebarRow::Thread { .. })).collect()
        }
    }

    /// While ⌘ alone has been held a while (and the sidebar is open): each sidebar row's number,
    /// if it has one, and whether the digits typed so far lead to it.
    /// `rows`: which of the sidebar's rows (as worked out for this render) are threads.
    pub(crate) fn row_shortcuts_for(&self, rows: Vec<bool>) -> Vec<Option<(SharedString, bool)>> {
        if !self.cmd_numbers || self.cmd_other || !self.sidebar_open {
            return vec![None; rows.len()];
        }
        let numbered = numbered_rows(&rows, self.rows_in_view(rows.len()));
        (0..rows.len())
            .map(|ix| {
                numbered.iter().position(|r| *r == ix).map(|n| {
                    let number = (n + 1).to_string();
                    let matches = number.starts_with(&self.cmd_digits);
                    (number.into(), matches)
                })
            })
            .collect()
    }

    /// A key went down with ⌘ held: a digit adds to the number (two at most: a third starts
    /// over); anything else is a shortcut, which forgets it. `true`: the digit was taken.
    pub(crate) fn cmd_key(&mut self, keystroke: &Keystroke, cx: &mut Context<Self>) -> bool {
        if is_number_key(keystroke) && !self.cmd_other && self.sidebar_open && self.numbered().contains(&true) {
            if self.cmd_digits.len() >= 2 {
                self.cmd_digits.clear();
            }
            self.cmd_digits.push_str(&keystroke.key);
            cx.notify();
            return true;
        }
        if !self.cmd_digits.is_empty() {
            self.cmd_digits.clear();
            cx.notify();
        }
        false
    }

    /// ⌘ was let go: go to the row whose number was typed (if any).
    pub(crate) fn cmd_released(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let digits = std::mem::take(&mut self.cmd_digits);
        let Ok(n) = digits.parse::<usize>() else { return };
        let rows = self.numbered();
        let Some(ix) = n.checked_sub(1).and_then(|n| numbered_rows(&rows, self.rows_in_view(rows.len())).get(n).copied()) else { return };
        if self.searching() {
            if let Some(Row::Thread { key, .. }) = self.search_rows().get(ix) {
                let id = key.clone();
                self.open_search_result(&id, window, cx);
            }
        } else if self.showing_done() {
            if let Some(Row::Thread { key, .. }) = self.done_rows().get(ix) {
                let id = key.clone();
                self.view_done_thread(&id, window, cx);
            }
        } else if let Some(SidebarRow::Thread { key, .. }) = self.sidebar_rows().get(ix) {
            let key = *key;
            self.select_thread(key, window, cx);
        }
    }

    /// ⌘⌥↓ (`delta` 1) / ⌘⌥↑ (-1): the next or previous thread in the list the sidebar shows:
    /// the inbox's (each once, as first listed; not those in collapsed projects), the Done
    /// view's (opened to read), or the search results. From a thread not in it, ↓ goes to the
    /// first.
    pub(crate) fn step_thread(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let step = |ids: &[String], at: Option<String>| {
            let at = at.and_then(|a| ids.iter().position(|i| *i == a));
            match at {
                Some(ix) => ix.checked_add_signed(delta).filter(|n| *n < ids.len()),
                None if delta > 0 => (!ids.is_empty()).then_some(0),
                None => None,
            }
            .map(|n| ids[n].clone())
        };
        if self.searching() || self.showing_done() {
            let searching = self.searching();
            let rows = if searching { self.search_rows() } else { self.done_rows() };
            let ids = space_core::sidebar::shown_keys(&rows);
            let Some(id) = step(&ids, self.current().map(|t| t.id.clone())) else { return };
            if searching {
                self.open_search_result(&id, window, cx);
            } else {
                self.view_done_thread(&id, window, cx);
            }
            if let Some(row) = rows.iter().position(|r| matches!(r, Row::Thread { key, .. } if *key == id)) {
                self.sidebar_list.scroll_to_reveal_item(row);
            }
            return;
        }
        let listed = self.listed_threads();
        let at = self.selected.filter(|_| !self.show_settings).and_then(|k| listed.iter().position(|l| *l == k));
        let next = match at {
            Some(ix) => ix.checked_add_signed(delta).filter(|n| *n < listed.len()),
            None if delta > 0 => (!listed.is_empty()).then_some(0),
            None => None,
        };
        let Some(key) = next.map(|n| listed[n]) else { return };
        self.select_thread(key, window, cx);
        if let Some(row) = self.row_of(key) {
            self.sidebar_list.scroll_to_reveal_item(row);
        }
    }
}

/// The thread rows among `view` (row indices), top to bottom: what ⌘-numbers count.
fn numbered_rows(threads: &[bool], view: Range<usize>) -> Vec<usize> {
    view.filter(|ix| threads.get(*ix).copied().unwrap_or(false)).collect()
}
