//! Pinned threads and the sidebar's order: pinned threads at the top, then the rest under date
//! headers by when you last sent a message in each (writing in a thread from last month moves it
//! under Today). Within a section, and among the pinned, the thread whose first message went last
//! comes first; sending never moves a thread within its section, so ⌘-numbers stay put
//! ([`space_ui::format::open_order`]). Done threads are listed apart, under Done, by when they
//! were marked done, under the same headers. Pinning is saved with the thread
//! (`ThreadMeta::pinned_ms`) and kept while it's done.

use gpui::*;
use space_core::protocol::service::ThreadMeta;

use crate::app::{SpaceApp, now_ms};

/// How long the Done list stays expanded when left alone.
pub const DONE_COLLAPSE: std::time::Duration = std::time::Duration::from_secs(120);
/// Overrides [`DONE_COLLAPSE`], in seconds (tests, scenarios).
pub const DONE_COLLAPSE_ENV: &str = "SPACE_DONE_COLLAPSE_SECS";

fn done_collapse_after() -> std::time::Duration {
    std::env::var(DONE_COLLAPSE_ENV)
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .filter(|s| *s > 0.)
        .map_or(DONE_COLLAPSE, std::time::Duration::from_secs_f64)
}

impl SpaceApp {
    /// The listed threads in sidebar order ([`space_ui::format::open_order`]). A new thread with
    /// nothing sent isn't listed (it isn't saved, so it can't be pinned either), nor a done thread
    /// opened to read (it stays under Done).
    pub(crate) fn listed_threads(&self) -> Vec<u64> {
        let mut listed: Vec<_> = self.threads.iter().filter(|t| !t.is_empty() && t.done_ms.is_none()).collect();
        let (now, offset) = (now_ms(), space_ui::format::local_offset_secs());
        listed.sort_by_key(|t| space_ui::format::open_order(t.pinned_ms.is_some(), t.started_ms(), t.last_used_ms(), now, offset));
        listed.into_iter().map(|t| t.key).collect()
    }

    /// The Done list: done threads, last done first, each with the header of the section it
    /// starts ("Today", "Previous 7 Days", "October", "2025").
    pub(crate) fn done_sections(&self) -> Vec<(&ThreadMeta, Option<String>)> {
        let cutoff = self.done_cutoff();
        let mut done: Vec<_> = self.done_threads.iter().filter(|m| !cutoff.is_some_and(|c| crate::persist::expired(m, c))).collect();
        done.sort_by_key(|m| std::cmp::Reverse(m.done_ms));
        let now = now_ms();
        date_headers(done, |m| m.done_ms.unwrap_or(now))
    }

    /// Show or hide the Done list (collapsed at launch).
    pub(crate) fn toggle_done_list(&mut self, cx: &mut Context<Self>) {
        if self.done_open {
            self.done_open = false;
            cx.notify();
        } else {
            self.open_done_list(cx);
        }
    }

    /// Expand the Done list. It collapses again once left alone for [`DONE_COLLAPSE`]: no done
    /// thread open to read and the pointer not on it (the time counts from when that began).
    pub(crate) fn open_done_list(&mut self, cx: &mut Context<Self>) {
        self.done_open = true;
        self.done_idle_since = std::time::Instant::now();
        cx.notify();
        if std::mem::replace(&mut self.done_watch, true) {
            return;
        }
        let limit = done_collapse_after();
        let every = crate::idle::check_every(limit);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(every).await;
                let go_on = this
                    .update(cx, |this, cx| {
                        if !this.done_open {
                            this.done_watch = false;
                            return false;
                        }
                        // The pointer counts only while the list is drawn (it isn't with the sidebar
                        // closed or showing Settings, so it can't say when the pointer leaves).
                        let hovered = this.done_hovered && this.sidebar_open && !this.show_settings;
                        if hovered || this.reading_done().is_some() {
                            this.done_idle_since = std::time::Instant::now();
                        } else if this.done_idle_since.elapsed() >= limit {
                            this.done_open = false;
                            this.done_watch = false;
                            cx.notify();
                            return false;
                        }
                        true
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }

    /// The pointer came onto the Done list or left it.
    pub(crate) fn done_hover(&mut self, on: bool) {
        if self.done_hovered != on {
            self.done_hovered = on;
            self.done_idle_since = std::time::Instant::now();
        }
    }

    /// Render again at the next local midnight (and every one after), so a "Today" header becomes
    /// "Yesterday" without a restart.
    pub(crate) fn watch_midnight(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let offset = space_ui::format::local_offset_secs() as i64;
                let now = now_ms() as i64;
                let day_ms = 86_400_000;
                let local = now + offset * 1000;
                // A second past midnight, so the new day has certainly begun.
                let wait = (day_ms - local.rem_euclid(day_ms)) + 1000;
                cx.background_executor().timer(std::time::Duration::from_millis(wait as u64)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// `TogglePinThread`: pin or unpin the selected thread.
    pub(crate) fn toggle_pin_current(&mut self, cx: &mut Context<Self>) {
        if self.show_settings {
            return;
        }
        if let Some(key) = self.selected {
            self.toggle_pin(key, cx);
        }
    }

    /// Pin the thread, or unpin it, and save that the way a rename is saved. A thread with
    /// nothing sent isn't saved, so it isn't pinned.
    pub(crate) fn toggle_pin(&mut self, key: u64, cx: &mut Context<Self>) {
        // A done thread opened to read isn't pinned until it's reopened.
        let Some(thread) = self.thread_mut(key).filter(|t| !t.is_empty() && t.done_ms.is_none()) else { return };
        let pinned = thread.pinned_ms.is_none().then(now_ms);
        thread.pinned_ms = pinned;
        if !self.saving_threads() {
            cx.notify();
            return;
        }
        let thread = self.thread_mut(key).expect("thread exists");
        if thread.unloaded || thread.loading {
            // Its events haven't been read: write the summary it was saved with, pinned.
            let Some(meta) = thread.meta.as_mut() else { return };
            meta.pinned_ms = pinned;
            meta.updated_ms = meta.updated_ms.max(now_ms());
            let meta = meta.clone();
            self.host.save_thread_meta(meta);
        } else {
            self.save_thread(key, cx);
        }
        cx.notify();
    }
}

/// Each item (newest first) with the date header of the section it starts, if it starts one:
/// sections as [`space_ui::format::date_section`], from the time `at` gives. A list that's all
/// one section has no header: it would only repeat what every row shares.
pub(crate) fn date_headers<T>(items: impl IntoIterator<Item = T>, at: impl Fn(&T) -> u64) -> Vec<(T, Option<String>)> {
    space_ui::format::date_headers(items, at, now_ms(), space_ui::format::local_offset_secs())
}

#[cfg(test)]
mod tests {
    use super::{date_headers, now_ms};

    #[test]
    fn one_section_has_no_header() {
        let now = now_ms();
        let day = 86_400_000;
        let headers = |times: &[u64]| date_headers(times.iter().copied(), |t| *t).into_iter().map(|(_, h)| h).collect::<Vec<_>>();
        assert_eq!(headers(&[now, now]), vec![None, None]);
        assert_eq!(headers(&[now, now, now - 3 * day]), vec![Some("Today".into()), None, Some("Previous 7 Days".into())]);
        assert!(headers(&[]).is_empty());
    }
}
