//! Pinned threads and the sidebar's order. The inbox (threads not done) comes first: pinned
//! threads at the top, under "Pinned"; then every thread under its project ([`space_ui::format::project_of`] its folder), projects in
//! alphabetical order with home (`~`) last, the thread whose first message went last first within
//! each. A pinned thread is listed in both places. Nothing moves when you send, open a thread or
//! a day passes, so positions (and ⌘-numbers) stay put. A project's header collapses it,
//! remembered in settings; selecting a thread in a collapsed project expands it. Done threads
//! are listed apart, under Done, by when they were marked done, under date headers. Pinning is
//! saved with the thread (`ThreadMeta::pinned_ms`) and kept while it's done.

use std::path::{Path, PathBuf};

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
    /// The sidebar's rows above Done ([`sidebar_rows`]). A new thread with nothing sent isn't
    /// listed (it isn't saved, so it can't be pinned either), nor a done thread opened to read (it
    /// stays under Done).
    pub(crate) fn sidebar_rows(&self) -> Vec<SidebarRow> {
        let listed: Vec<Listed> = self
            .threads
            .iter()
            .filter(|t| !t.is_empty() && t.done_ms.is_none())
            .map(|t| Listed { key: t.key, pinned: t.pinned_ms.is_some(), started_ms: t.started_ms(), project: &t.project })
            .collect();
        sidebar_rows(&listed, &self.settings.settings.collapsed_projects, space_ui::format::dirs_home().as_deref())
    }

    /// The listed threads in the order ⌘⌥↓ steps through them: each once, as first shown,
    /// leaving out those in collapsed projects (unless pinned).
    pub(crate) fn listed_threads(&self) -> Vec<u64> {
        let mut keys = Vec::new();
        for row in self.sidebar_rows() {
            if let SidebarRow::Thread { key, .. } = row
                && !keys.contains(&key)
            {
                keys.push(key);
            }
        }
        keys
    }

    /// The sidebar row first showing the thread, if it's shown.
    pub(crate) fn row_of(&self, key: u64) -> Option<usize> {
        self.sidebar_rows().iter().position(|r| matches!(r, SidebarRow::Thread { key: k, .. } if *k == key))
    }

    /// Collapse the project in the sidebar, or expand it; remembered across launches.
    pub(crate) fn toggle_project(&mut self, project: &Path, cx: &mut Context<Self>) {
        self.settings.update(|s| {
            if let Some(ix) = s.collapsed_projects.iter().position(|p| p == project) {
                s.collapsed_projects.remove(ix);
            } else {
                s.collapsed_projects.push(project.to_path_buf());
            }
        });
        cx.notify();
    }

    /// Expand the thread's project if it's collapsed (it's being selected, so it shows).
    pub(crate) fn reveal_thread(&mut self, key: u64) {
        let Some(project) = self.thread(key).filter(|t| t.done_ms.is_none()).map(|t| t.project.clone()) else { return };
        if self.settings.settings.collapsed_projects.contains(&project) {
            self.settings.update(|s| s.collapsed_projects.retain(|p| *p != project));
        }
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

/// A listed thread, as [`sidebar_rows`] needs it.
pub(crate) struct Listed<'a> {
    pub key: u64,
    pub pinned: bool,
    pub started_ms: u64,
    pub project: &'a Path,
}

/// A row of the sidebar above Done. Headers are rows of their own; ⌘-numbers count only threads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SidebarRow {
    /// "Pinned", over the pinned threads.
    PinnedHeader,
    Project(ProjectHeader),
    /// `in_pinned`: its copy under Pinned (a pinned thread is also under its project).
    Thread { key: u64, pinned: bool, in_pinned: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProjectHeader {
    pub root: PathBuf,
    /// The folder's name (`~` for home).
    pub name: String,
    /// The folder it's in, when another project has the same name.
    pub parent: Option<String>,
    pub collapsed: bool,
    /// Its threads, as listed under it (hidden while collapsed).
    pub keys: Vec<u64>,
}

/// The sidebar's rows: the pinned threads under "Pinned" (none: no header), then each project
/// under its header, alphabetically (case aside; home last), its threads newest started first
/// unless it's collapsed.
pub(crate) fn sidebar_rows(listed: &[Listed], collapsed: &[PathBuf], home: Option<&Path>) -> Vec<SidebarRow> {
    let mut newest: Vec<&Listed> = listed.iter().collect();
    newest.sort_by_key(|t| (std::cmp::Reverse(t.started_ms), std::cmp::Reverse(t.key)));
    let mut rows = Vec::new();
    let pinned: Vec<_> = newest.iter().filter(|t| t.pinned).collect();
    if !pinned.is_empty() {
        rows.push(SidebarRow::PinnedHeader);
        rows.extend(pinned.iter().map(|t| SidebarRow::Thread { key: t.key, pinned: true, in_pinned: true }));
    }
    let mut projects: Vec<&Path> = Vec::new();
    for t in &newest {
        if !projects.contains(&t.project) {
            projects.push(t.project);
        }
    }
    let name = |p: &Path| if Some(p) == home { "~".to_string() } else { space_ui::format::dir_name(p) };
    projects.sort_by_cached_key(|p| (Some(*p) == home, name(p).to_lowercase(), p.to_path_buf()));
    for project in projects {
        let label = name(project);
        let shared = Some(project) != home && projects_named(listed, &label, project, home, &name);
        let parent = shared.then(|| project.parent().map(space_ui::format::dir_name)).flatten();
        let keys: Vec<u64> = newest.iter().filter(|t| t.project == project).map(|t| t.key).collect();
        let is_collapsed = collapsed.iter().any(|c| c == project);
        rows.push(SidebarRow::Project(ProjectHeader { root: project.to_path_buf(), name: label, parent, collapsed: is_collapsed, keys: keys.clone() }));
        if !is_collapsed {
            rows.extend(newest.iter().filter(|t| t.project == project).map(|t| SidebarRow::Thread { key: t.key, pinned: t.pinned, in_pinned: false }));
        }
    }
    rows
}

/// Another listed project is called `label` too.
fn projects_named(listed: &[Listed], label: &str, project: &Path, home: Option<&Path>, name: &impl Fn(&Path) -> String) -> bool {
    listed.iter().any(|t| t.project != project && Some(t.project) != home && name(t.project) == label)
}

/// Each item (newest first) with the date header of the section it starts, if it starts one:
/// sections as [`space_ui::format::date_section`], from the time `at` gives. A list that's all
/// one section has no header: it would only repeat what every row shares.
pub(crate) fn date_headers<T>(items: impl IntoIterator<Item = T>, at: impl Fn(&T) -> u64) -> Vec<(T, Option<String>)> {
    space_ui::format::date_headers(items, at, now_ms(), space_ui::format::local_offset_secs())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Listed, ProjectHeader, SidebarRow, date_headers, now_ms, sidebar_rows};

    fn thread(key: u64, pinned: bool, started_ms: u64, project: &Path) -> Listed<'_> {
        Listed { key, pinned, started_ms, project }
    }

    fn header(rows: &[SidebarRow], name: &str) -> ProjectHeader {
        rows.iter()
            .find_map(|r| match r {
                SidebarRow::Project(p) if p.name == name => Some(p.clone()),
                _ => None,
            })
            .expect("project listed")
    }

    #[test]
    fn threads_are_grouped_by_project_in_alphabetical_order_with_home_last() {
        let home = PathBuf::from("/Users/me");
        let (space, api, notes) = (home.join("code/space"), home.join("code/Api"), home.join("notes"));
        let listed = [
            thread(1, false, 100, &space),
            thread(2, false, 300, &home),
            thread(3, true, 200, &space),
            thread(4, false, 400, &api),
            thread(5, false, 250, &space),
            thread(6, false, 50, &notes),
        ];
        let rows = sidebar_rows(&listed, &[], Some(&home));
        let shape: Vec<String> = rows
            .iter()
            .map(|r| match r {
                SidebarRow::PinnedHeader => "Pinned".into(),
                SidebarRow::Project(p) => format!("# {}", p.name),
                SidebarRow::Thread { key, pinned, in_pinned } => format!("{key}{}{}", if *pinned { "p" } else { "" }, if *in_pinned { "^" } else { "" }),
            })
            .collect();
        // Pinned on top and again under its project; projects A to Z, case aside, `~` last; each
        // project's threads newest started first.
        assert_eq!(shape, ["Pinned", "3p^", "# Api", "4", "# notes", "6", "# space", "5", "3p", "1", "# ~", "2"]);
        assert_eq!(header(&rows, "space").keys, [5, 3, 1]);
    }

    #[test]
    fn a_collapsed_project_shows_only_its_header() {
        let (a, b) = (PathBuf::from("/x/a"), PathBuf::from("/x/b"));
        let listed = [thread(1, true, 100, &a), thread(2, false, 200, &a), thread(3, false, 300, &b)];
        let rows = sidebar_rows(&listed, std::slice::from_ref(&a), None);
        let threads: Vec<u64> = rows.iter().filter_map(|r| if let SidebarRow::Thread { key, .. } = r { Some(*key) } else { None }).collect();
        // The pinned thread still shows under Pinned.
        assert_eq!(threads, [1, 3]);
        let a = header(&rows, "a");
        assert!(a.collapsed);
        assert_eq!(a.keys, [2, 1]);
        assert!(sidebar_rows(&[], &[], None).is_empty());
    }

    #[test]
    fn projects_with_the_same_name_show_the_folder_they_are_in() {
        let (work, play, other) = (PathBuf::from("/w/work/api"), PathBuf::from("/w/play/api"), PathBuf::from("/w/web"));
        let listed = [thread(1, false, 1, &work), thread(2, false, 2, &play), thread(3, false, 3, &other)];
        let rows = sidebar_rows(&listed, &[], None);
        let parents: Vec<(String, Option<String>)> =
            rows.iter().filter_map(|r| if let SidebarRow::Project(p) = r { Some((p.name.clone(), p.parent.clone())) } else { None }).collect();
        assert_eq!(
            parents,
            [("api".into(), Some("play".into())), ("api".into(), Some("work".into())), ("web".into(), None)]
        );
    }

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
