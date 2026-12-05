//! Pinned threads and projects, and the sidebar's order ([`space_core::sidebar`]). The inbox
//! (threads not done) comes first: pinned threads at the top, under "Pinned"; then every thread
//! under its project ([`space_ui::format::project_of`] its folder): pinned projects first, in the
//! order they were pinned, then the rest alphabetically with home (`~`) last; within each, the
//! thread whose first message went last first. A pinned thread is listed in both places, a pinned
//! project once. Nothing moves when you send, open a thread or a day passes, so positions (and
//! ⌘-numbers) stay put. A project's header collapses it, remembered in settings; selecting a
//! thread in a collapsed project expands it. Done threads are listed apart, under Done, grouped
//! the same way (no Pinned section), the last done first in each project, with collapsed
//! projects of their own. Pinning a thread is saved with it (`ThreadMeta::pinned_ms`) and kept
//! while it's done; pinned and collapsed projects are in settings.

use std::path::{Path, PathBuf};

use gpui::*;
use space_core::sidebar::{Item, Layout, Row};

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
    /// The inbox's rows (above Done). A new thread with nothing sent isn't listed (it isn't
    /// saved, so it can't be pinned either), nor a done thread opened to read (it stays under Done).
    pub(crate) fn sidebar_rows(&self) -> Vec<SidebarRow> {
        let items: Vec<Item<u64>> = self
            .threads
            .iter()
            .filter(|t| !t.is_empty() && t.done_ms.is_none())
            .map(|t| Item { key: t.key, pinned: t.pinned_ms.is_some(), at_ms: t.started_ms(), project: &t.project })
            .collect();
        let s = &self.settings.settings;
        let home = space_ui::format::dirs_home();
        let layout = Layout { pinned_projects: &s.pinned_projects, collapsed: &s.collapsed_projects, home: home.as_deref(), pinned_section: true };
        space_core::sidebar::rows(&items, &layout)
    }

    /// The Done list's rows, by thread id: grouped as the inbox, the last done first in each
    /// project, without a Pinned section.
    pub(crate) fn done_rows(&self) -> Vec<Row<String>> {
        let cutoff = self.done_cutoff();
        let done: Vec<(&str, u64, PathBuf)> = self
            .done_threads
            .iter()
            .filter(|m| !cutoff.is_some_and(|c| crate::persist::expired(m, c)))
            .map(|m| (m.id.as_str(), m.done_ms.unwrap_or(0), self.project_of(Path::new(&m.project))))
            .collect();
        let items: Vec<Item<String>> = done.iter().map(|(id, at, project)| Item { key: id.to_string(), pinned: false, at_ms: *at, project }).collect();
        let s = &self.settings.settings;
        let home = space_ui::format::dirs_home();
        let layout = Layout { pinned_projects: &s.pinned_projects, collapsed: &s.collapsed_done_projects, home: home.as_deref(), pinned_section: false };
        space_core::sidebar::rows(&items, &layout)
    }

    /// The project folder `dir` is in ([`space_ui::format::project_of`]), worked out once per
    /// folder a launch (it looks at the disk).
    pub(crate) fn project_of(&self, dir: &Path) -> PathBuf {
        self.project_cache.borrow_mut().entry(dir.to_path_buf()).or_insert_with(|| space_ui::format::project_of(dir)).clone()
    }

    /// The inbox's threads in the order ⌘⌥↓ steps through them: each once, as first shown,
    /// leaving out those in collapsed projects (unless pinned).
    pub(crate) fn listed_threads(&self) -> Vec<u64> {
        space_core::sidebar::shown_keys(&self.sidebar_rows())
    }

    /// The inbox row first showing the thread, if it's shown.
    pub(crate) fn row_of(&self, key: u64) -> Option<usize> {
        self.sidebar_rows().iter().position(|r| matches!(r, SidebarRow::Thread { key: k, .. } if *k == key))
    }

    /// Collapse the inbox's project, or Done's (`done`), or expand it; remembered across launches.
    pub(crate) fn toggle_project(&mut self, project: &Path, done: bool, cx: &mut Context<Self>) {
        self.settings.update(|s| {
            let list = if done { &mut s.collapsed_done_projects } else { &mut s.collapsed_projects };
            if let Some(ix) = list.iter().position(|p| p == project) {
                list.remove(ix);
            } else {
                list.push(project.to_path_buf());
            }
        });
        cx.notify();
    }

    /// Pin the project (it goes after those pinned already, above the rest), or unpin it.
    pub(crate) fn toggle_pin_project(&mut self, project: &Path, cx: &mut Context<Self>) {
        self.settings.update(|s| {
            if let Some(ix) = s.pinned_projects.iter().position(|p| p == project) {
                s.pinned_projects.remove(ix);
            } else {
                s.pinned_projects.push(project.to_path_buf());
            }
        });
        cx.notify();
    }

    /// Expand the thread's project if it's collapsed (it's being selected, so it shows): in the
    /// inbox, or under Done for a done thread opened to read.
    pub(crate) fn reveal_thread(&mut self, key: u64) {
        let Some((project, done)) = self.thread(key).map(|t| (t.project.clone(), t.done_ms.is_some())) else { return };
        let s = &self.settings.settings;
        let collapsed = if done { &s.collapsed_done_projects } else { &s.collapsed_projects };
        if collapsed.contains(&project) {
            self.settings.update(|s| {
                let list = if done { &mut s.collapsed_done_projects } else { &mut s.collapsed_projects };
                list.retain(|p| *p != project);
            });
        }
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

/// A row of the inbox.
pub(crate) type SidebarRow = Row<u64>;
