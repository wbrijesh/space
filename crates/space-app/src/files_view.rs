//! The Files view, wired to the app: a tree per thread (in memory), listed as folders open, a
//! watcher on the shown thread's folder (while its pane shows a search, Files or a file) that
//! brings everything read from it up to date (see [`SpaceApp::folder_changed`]), the filter
//! field, and what clicks, keys and the row menu do.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::component::input::{Editor, EditorState, InputEvent, InputState, RangeDecoration, RangeDecorationStyle, TextDecoration};
use gpui::*;
use notify::Watcher as _;
use space_ui::components::file_tree::{FileRow, GitMark, RowAction, TreeHandlers, TreeKey, file_tree, filter_field, notice};
use space_ui::components::file_viewer::{FileHeader, ViewChoice, file_header, image_preview, loading, unpreviewable};
use space_ui::components::transcript::agent_message;
use space_ui::side_scroll;
use space_ui::theme::color;

use crate::app::SpaceApp;
use crate::diff::{self, Diff, Kind};
use crate::files::{self, Tree};

/// Changes are gathered this long before the tree catches up.
const SETTLE: Duration = Duration::from_millis(200);

/// The Files view's shared parts: the filter field, the list's scroll and focus, the shown
/// file's focus, and the watcher on the shown folder.
pub(crate) struct FilesView {
    pub(crate) filter: Entity<InputState>,
    pub(crate) scroll: UniformListScrollHandle,
    pub(crate) focus: FocusHandle,
    /// A shown file's (its editor takes it on a click), so ⌘W closes the file.
    pub(crate) file_focus: FocusHandle,
    watch: Option<Watch>,
    _sub: Subscription,
}

struct Watch {
    root: PathBuf,
    _watcher: notify::RecommendedWatcher,
    _task: Task<()>,
}

impl FilesView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<SpaceApp>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter files"));
        let sub = cx.subscribe_in(&filter, window, |this, input, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                this.set_files_filter(text, cx);
            }
        });
        Self { filter, scroll: UniformListScrollHandle::new(), focus: cx.focus_handle(), file_focus: cx.focus_handle(), watch: None, _sub: sub }
    }
}

impl SpaceApp {
    /// The shown thread's tree, made (and listed) the first time, and again when the thread's
    /// folder changed.
    pub(crate) fn files_tree_for(&mut self, key: u64, cx: &mut Context<Self>) -> Option<&mut Tree> {
        let cwd = self.thread(key)?.cwd.clone();
        let root = cwd.canonicalize().unwrap_or(cwd);
        if self.file_trees.get(&key).is_none_or(|t| t.root != root) {
            self.file_trees.insert(key, Tree::new(root.clone()));
            self.list_dir(key, root.clone(), cx);
            self.refresh_git(key, cx);
        }
        self.file_trees.get_mut(&key)
    }

    /// List `dir` in the background into thread `key`'s tree. A folder holding only a folder
    /// lists that one too, so the chain shows as one row.
    fn list_dir(&mut self, key: u64, dir: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let target = dir.clone();
            let listed = cx.background_spawn(async move { files::list_dir(&target) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(tree) = this.file_trees.get_mut(&key) else { return };
                if !dir.starts_with(&tree.root) {
                    return;
                }
                match listed {
                    Ok(entries) => {
                        let next = match entries.as_slice() {
                            [only] if only.dir && !tree.children.contains_key(&only.path) => Some(only.path.clone()),
                            _ => None,
                        };
                        tree.errors.remove(&dir);
                        tree.children.insert(dir, entries);
                        if let Some(next) = next {
                            this.list_dir(key, next, cx);
                        }
                    }
                    Err(e) => {
                        tree.children.remove(&dir);
                        tree.errors.insert(dir, e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_git(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(root) = self.file_trees.get(&key).map(|t| t.root.clone()) else { return };
        cx.spawn(async move |this, cx| {
            let status = cx.background_spawn(async move { files::git_status(&root) }).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if let Some(tree) = this.file_trees.get_mut(&key)
                    && tree.git != status
                {
                    tree.git = status;
                    // A commit, a stage or a checkout changes what open files show as changed.
                    let open: Vec<PathBuf> = this.file_tabs.get(&key).map(|t| t.tabs.iter().map(|t| t.path.clone()).collect()).unwrap_or_default();
                    for path in open {
                        this.read_tab(key, path, cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Every file under thread `key`'s folder, for a search showing now: what's walked so far,
    /// and a walk started when that's missing or out of date (it shows when it's in).
    pub(crate) fn search_files(&mut self, key: u64, cx: &mut Context<Self>) -> Option<&[PathBuf]> {
        let tree = self.file_trees.get_mut(&key)?;
        if let Some(ticket) = tree.all.start() {
            let root = tree.root.clone();
            cx.spawn(async move |this, cx| {
                let all = cx.background_spawn(async move { files::all_files(&root) }).await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(tree) = this.file_trees.get_mut(&key) {
                        tree.all.walked(ticket, all);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.file_trees.get(&key)?.all.files()
    }

    fn set_files_filter(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(key) = self.selected else { return };
        let Some(tree) = self.files_tree_for(key, cx) else { return };
        tree.filter = text;
        self.files.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }

    /// Keep thread `key`'s folder watched while its pane shows something read from it (the new
    /// tab's search, Files, a file). One folder is watched at a time: the last one shown.
    pub(crate) fn watch_shown_files(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(root) = self.files_tree_for(key, cx).map(|t| t.root.clone()) else { return };
        self.watch_files(&root, cx);
    }

    /// Watch `root` (in place of the folder watched before).
    fn watch_files(&mut self, root: &Path, cx: &mut Context<Self>) {
        if self.files.watch.as_ref().is_some_and(|w| w.root == root) {
            return;
        }
        // `None`: changes were missed (the system dropped events), so everything is read again.
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Option<Vec<PathBuf>>>();
        let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let paths = match res {
                Ok(e) if e.need_rescan() => None,
                Ok(e) => Some(e.paths),
                Err(e) => {
                    tracing::warn!("files: watching: {e}");
                    None
                }
            };
            let _ = tx.unbounded_send(paths);
        });
        let mut watcher = match watcher {
            Ok(w) => w,
            Err(e) => return tracing::warn!("files: can't watch {}: {e}", root.display()),
        };
        if let Err(e) = watcher.watch(root, notify::RecursiveMode::Recursive) {
            return tracing::warn!("files: can't watch {}: {e}", root.display());
        }
        let ignore_rules = |root: &Path| {
            let mut b = ignore::gitignore::GitignoreBuilder::new(root);
            b.add(root.join(".gitignore"));
            b.build().ok()
        };
        // Changes under ignored folders (build output) don't touch the tree.
        let mut ignored = ignore_rules(root);
        let watched = root.to_path_buf();
        let task = cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                let mut changes = vec![first];
                cx.background_executor().timer(SETTLE).await;
                while let Ok(more) = rx.try_recv() {
                    changes.push(more);
                }
                let mut paths: Option<Vec<PathBuf>> = changes.into_iter().try_fold(Vec::new(), |mut all, c| {
                    all.extend(c?);
                    Some(all)
                });
                // New ignore rules change what's listed and searched anywhere.
                if paths.as_ref().is_some_and(|ps| ps.iter().any(|p| p.file_name().is_some_and(|n| n == ".gitignore" || n == ".ignore"))) {
                    ignored = ignore_rules(&watched);
                    paths = None;
                }
                let git_dir = watched.join(".git");
                let mut git = false;
                if let Some(ps) = &mut paths {
                    ps.retain(|p| {
                        if p.starts_with(&git_dir) {
                            // Staging, commits, checkouts.
                            git |= p.file_name().is_some_and(|n| n == "index" || n == "HEAD");
                            return false;
                        }
                        !ignored.as_ref().is_some_and(|i| i.matched_path_or_any_parents(p, false).is_ignore())
                    });
                    if ps.is_empty() && !git {
                        continue;
                    }
                }
                let root = watched.clone();
                let _ = this.update(cx, |this, cx| this.folder_changed(&root, paths.as_deref(), cx));
            }
        });
        self.files.watch = Some(Watch { root: root.to_path_buf(), _watcher: watcher, _task: task });
        // Nothing watched it while another folder showed.
        self.folder_changed(root, None, cx);
    }

    /// What's on disk under `root` changed (`paths`; `None`: anything, it wasn't watched): every
    /// thread's tree on it lists the changed folders again, searches walk again, git status is
    /// read again, and so are the open files that changed.
    fn folder_changed(&mut self, root: &Path, paths: Option<&[PathBuf]>, cx: &mut Context<Self>) {
        let keys: Vec<u64> = self.file_trees.iter().filter(|(_, t)| t.root == root).map(|(k, _)| *k).collect();
        for key in keys {
            let Some(tree) = self.file_trees.get_mut(&key) else { continue };
            let mut dirs: Vec<PathBuf> = match paths {
                Some(paths) => paths.iter().filter_map(|p| tree.listed_parent(p)).collect(),
                // A folder gone since is dropped when its parent lists again.
                None => tree.children.keys().filter(|d| d.is_dir()).cloned().collect(),
            };
            dirs.sort();
            dirs.dedup();
            // Only git's own files changing (a commit, a stage) adds or removes none.
            if paths.is_none_or(|p| !p.is_empty()) {
                tree.all.changed();
            }
            for dir in dirs {
                self.list_dir(key, dir, cx);
            }
            self.refresh_git(key, cx);
            let open: Vec<PathBuf> = self.file_tabs.get(&key).map(|t| t.tabs.iter().map(|t| t.path.clone()).collect()).unwrap_or_default();
            for path in open.into_iter().filter(|p| paths.is_none_or(|ps| ps.contains(p))) {
                self.read_tab(key, path, cx);
            }
        }
        cx.notify();
    }

    // ----- the view ------------------------------------------------------------------------

    /// The Files tab: the filter, then the tree. Its key context is `Files`.
    pub(crate) fn files_tree_content(&mut self, key: u64, cx: &mut Context<Self>) -> AnyElement {
        div().key_context("Files").flex_1().min_h_0().flex().flex_col().child(self.files_page(key, cx)).into_any_element()
    }

    /// A file's tab (key context `Files`).
    pub(crate) fn file_content(&mut self, key: u64, path: &Path, cx: &mut Context<Self>) -> AnyElement {
        div().key_context("Files").flex_1().min_h_0().flex().flex_col().child(self.file_tab_view(key, path, cx)).into_any_element()
    }

    /// The Files page: the filter, then the tree.
    fn files_page(&mut self, key: u64, cx: &mut Context<Self>) -> AnyElement {
        let field = div().flex_none().p_2().flex().child(filter_field(&self.files.filter));
        div().flex_1().min_h_0().flex().flex_col().child(field).child(self.tree_element(key, cx)).into_any_element()
    }

    /// The tree, or why there's none.
    fn tree_element(&mut self, key: u64, cx: &mut Context<Self>) -> AnyElement {
        // A notice holds the tree's focus too, so ⌘P and the like still reach the app.
        let focus = self.files.focus.clone();
        let notice = move |m: SharedString| div().flex_1().min_h_0().track_focus(&focus).child(notice(m));
        let Some(tree) = self.files_tree_for(key, cx) else { return notice("No folder.".into()).into_any_element() };
        if !tree.filter.trim().is_empty() {
            self.search_files(key, cx);
        }
        let Some(tree) = self.file_trees.get(&key) else { return notice("No folder.".into()).into_any_element() };
        let root = tree.root.clone();
        let rows = tree.rows();
        if let Some(e) = tree.errors.get(&root) {
            notice(format!("Can't list this folder: {e}").into()).into_any_element()
        } else if !tree.children.contains_key(&root) {
            notice("Listing…".into()).into_any_element()
        } else if !tree.filter.trim().is_empty() && tree.all.files().is_none() {
            notice("Searching…".into()).into_any_element()
        } else if rows.is_empty() {
            notice((if tree.filter.trim().is_empty() { "This folder is empty." } else { "No files match." }).into()).into_any_element()
        } else {
            let open_label = self.open_in_label().into();
            file_tree(Rc::new(rows), open_label, &self.files.scroll, &self.files.focus, self.tree_handlers(cx)).into_any_element()
        }
    }

    fn open_in_label(&self) -> String {
        format!("Open in {}", self.open_in_app().map_or("Finder", |a| a.known.name))
    }

    /// A file's tab: its header, then its preview.
    fn file_tab_view(&mut self, key: u64, path: &Path, cx: &mut Context<Self>) -> AnyElement {
        let Some((path, content, view, wrap)) = self.file_tabs.get(&key).and_then(|t| {
            let tab = t.tabs.iter().find(|t| t.path == path)?;
            Some((tab.path.clone(), tab.content.clone(), tab.shown_view(), tab.wrap))
        }) else {
            return notice("").into_any_element();
        };
        let root = self.file_trees.get(&key).map(|t| t.root.clone()).unwrap_or_default();
        let shown_path = path.strip_prefix(&root).unwrap_or(&path).display().to_string();
        let name = file_name(&path);
        let open_label: SharedString = self.open_in_label().into();
        let on_open = {
            let (this, path) = (cx.entity().downgrade(), path.clone());
            Rc::new(move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.open_file(&path, cx));
            }) as Rc<dyn Fn(&mut Window, &mut App)>
        };
        let this = cx.entity().downgrade();
        let views = match &content {
            TabContent::Text { markdown, diff, .. } => {
                let mut v: Vec<(&str, TabView)> = Vec::new();
                if *markdown {
                    v.push(("Preview", TabView::Preview));
                }
                if diff.is_some() {
                    v.extend([("Changes", TabView::Changes), ("Full file", TabView::File)]);
                } else if *markdown {
                    v.push(("Source", TabView::File));
                }
                v.into_iter()
                    .map(|(label, choice)| {
                        let (this, path) = (this.clone(), path.clone());
                        ViewChoice {
                            label: label.into(),
                            on: view == choice,
                            pick: Rc::new(move |_, cx| {
                                let _ = this.update(cx, |this, cx| this.set_tab_view(key, &path, choice, cx));
                            }),
                        }
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        let changes = match &content {
            TabContent::Text { diff: Some(d), .. } => Some((d.added, d.removed)),
            _ => None,
        };
        let is_text = matches!(content, TabContent::Text { .. });
        let on_wrap = {
            let (this, path) = (this.clone(), path.clone());
            Rc::new(move |on: bool, w: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.set_tab_wrap(key, &path, on, w, cx));
            }) as Rc<dyn Fn(bool, &mut Window, &mut App)>
        };
        let header = file_header(FileHeader {
            path: shown_path.into(),
            changes,
            views,
            wrap: (is_text && view != TabView::Preview).then_some((wrap, on_wrap)),
            open_label: open_label.clone(),
            on_open: on_open.clone(),
        });
        let code = |editor: &Entity<EditorState>| {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .child(Editor::new(editor).readonly(true).appearance(false).bordered(false).h_full())
                .child(side_scroll::mark(side_scroll::editor_room(editor)))
                .into_any_element()
        };
        let preview = match content {
            TabContent::Loading => loading().into_any_element(),
            TabContent::Image(size) => image_preview(&path, size).into_any_element(),
            TabContent::Text { source, .. } if view == TabView::Preview => div()
                .id("markdown-preview")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .px_5()
                .py_4()
                .child(agent_message(SharedString::from(format!("file-md-{}", path.display())), &source))
                .into_any_element(),
            TabContent::Text { diff: Some(d), .. } if view == TabView::Changes => code(&d.changes),
            TabContent::Text { diff: Some(d), .. } => code(&d.full),
            TabContent::Text { editor, .. } => code(&editor),
            TabContent::Unpreviewable(why) => unpreviewable(&name, why, open_label, on_open, None).into_any_element(),
            TabContent::Failed(why) => {
                let retry = {
                    let (this, path) = (this.clone(), path.clone());
                    Rc::new(move |_: &mut Window, cx: &mut App| {
                        let _ = this.update(cx, |this, cx| this.read_tab(key, path.clone(), cx));
                    }) as Rc<dyn Fn(&mut Window, &mut App)>
                };
                unpreviewable(&name, why, open_label, on_open, Some(retry)).into_any_element()
            }
        };
        div()
            .id("file-view")
            .track_focus(&self.files.file_focus)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(div().flex_1().min_h_0().flex().child(preview))
            .into_any_element()
    }

    // ----- tabs ----------------------------------------------------------------------------

    /// Show `path` in a tab of thread `key`'s pane: its tab if it's open, else a new one.
    pub(crate) fn show_file(&mut self, key: u64, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.file_tabs.entry(key).or_default();
        let fresh = match tabs.tabs.iter().find(|t| t.path == path) {
            Some(tab) => matches!(tab.content, TabContent::Loading),
            None => {
                tabs.tabs.push(FileTab { path: path.to_path_buf(), content: TabContent::Loading, view: None, wrap: false });
                true
            }
        };
        if let Some(tree) = self.file_trees.get_mut(&key) {
            tree.selected = Some(path.to_path_buf());
        }
        let recent = self.recent_files.entry(key).or_default();
        recent.retain(|p| p != path);
        recent.insert(0, path.to_path_buf());
        recent.truncate(RECENT_MAX);
        if fresh {
            self.read_tab(key, path.to_path_buf(), cx);
        }
        self.show_pane_tab(key, crate::pane::PaneTab::File(path.to_path_buf()), window, cx);
    }

    /// A file's tab closed: forget what it read.
    pub(crate) fn forget_file(&mut self, key: u64, path: &Path) {
        if let Some(tabs) = self.file_tabs.get_mut(&key) {
            tabs.tabs.retain(|t| t.path != path);
        }
    }

    fn set_tab_view(&mut self, key: u64, path: &Path, view: TabView, cx: &mut Context<Self>) {
        if let Some(tab) = self.file_tabs.get_mut(&key).and_then(|t| t.tabs.iter_mut().find(|t| t.path == path)) {
            tab.view = Some(view);
        }
        cx.notify();
    }

    fn set_tab_wrap(&mut self, key: u64, path: &Path, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.file_tabs.get_mut(&key).and_then(|t| t.tabs.iter_mut().find(|t| t.path == path)) else { return };
        tab.wrap = on;
        if let TabContent::Text { editor, diff, .. } = &tab.content {
            let editors = [Some(editor), diff.as_ref().map(|d| &d.changes), diff.as_ref().map(|d| &d.full)];
            for editor in editors.into_iter().flatten() {
                editor.update(cx, |e, cx| e.set_soft_wrap(on, window, cx));
            }
        }
        cx.notify();
    }

    fn read_tab(&mut self, key: u64, path: PathBuf, cx: &mut Context<Self>) {
        let handle = self.window_handle;
        let mark = self.file_trees.get(&key).and_then(|t| t.git.files.get(&path).copied());
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let (read, diffs) = cx
                .background_spawn(async move {
                    let read = files::read_preview(&p);
                    let diffs = match (&read, mark) {
                        (files::Preview::Text(new), Some(mark)) => {
                            let old = match mark {
                                GitMark::Added | GitMark::Untracked => String::new(),
                                _ => diff::head_text(&p).unwrap_or_default(),
                            };
                            let changes = diff::diff(&old, new, Some(diff::CONTEXT));
                            (changes.added + changes.removed > 0).then(|| (changes, diff::diff(&old, new, None)))
                        }
                        _ => None,
                    };
                    (read, diffs)
                })
                .await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.show_preview(key, &path, read, diffs, window, cx));
            });
        })
        .detach();
    }

    fn show_preview(&mut self, key: u64, path: &Path, read: files::Preview, diffs: Option<(Diff, Diff)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.file_tabs.get_mut(&key).and_then(|t| t.tabs.iter_mut().find(|t| t.path == path)) else { return };
        let (language, wrap) = (editor_language(path), tab.wrap);
        tab.content = match read {
            files::Preview::Text(text) => {
                let markdown = is_markdown(path);
                let source = SharedString::from(text.clone());
                let diff = diffs.map(|(changes, full)| {
                    // Read again: the same editors, so their scroll stays, unless the diff changed.
                    if let TabContent::Text { diff: Some(d), .. } = &tab.content
                        && d.rows == (changes.rows.clone(), full.rows.clone())
                    {
                        return d.clone();
                    }
                    DiffEditors {
                        added: changes.added,
                        removed: changes.removed,
                        rows: (changes.rows.clone(), full.rows.clone()),
                        changes: diff_editor(&changes, &language, wrap, window, cx),
                        full: diff_editor(&full, &language, wrap, window, cx),
                    }
                });
                let editor = match &tab.content {
                    // Read again: the same editor, so its scroll and selection stay.
                    TabContent::Text { editor, .. } => {
                        let editor = editor.clone();
                        editor.update(cx, |e, cx| {
                            if e.value() != source {
                                e.set_value(source.clone(), window, cx);
                            }
                        });
                        editor
                    }
                    _ => code_editor(source.clone(), &language, wrap, window, cx),
                };
                TabContent::Text { editor, markdown, source, diff }
            }
            files::Preview::Image(size) => TabContent::Image(size),
            files::Preview::Binary => TabContent::Unpreviewable("Binary file".into()),
            files::Preview::TooLarge(_) => TabContent::Unpreviewable("Too large to show".into()),
            files::Preview::Failed(why) => TabContent::Failed(why),
        };
        cx.notify();
    }

    // ----- the tree's clicks, keys and menu ---------------------------------------------------

    fn tree_handlers(&self, cx: &mut Context<Self>) -> TreeHandlers {
        let this = cx.entity().downgrade();
        let (t1, t2, t3) = (this.clone(), this.clone(), this);
        TreeHandlers {
            on_click: Rc::new(move |ix, w, cx| {
                let _ = t1.update(cx, |this, cx| this.click_file_row(ix, w, cx));
            }),
            on_action: Rc::new(move |ix, action, w, cx| {
                let _ = t2.update(cx, |this, cx| this.file_row_action(ix, action, w, cx));
            }),
            on_key: Rc::new(move |k, w, cx| {
                let _ = t3.update(cx, |this, cx| this.file_tree_key(k, w, cx));
            }),
        }
    }

    fn shown_rows(&self) -> Option<(u64, Vec<FileRow>)> {
        let key = self.selected?;
        Some((key, self.file_trees.get(&key)?.rows()))
    }

    fn select_file_row(&mut self, key: u64, row: &FileRow, ix: usize) {
        if let Some(tree) = self.file_trees.get_mut(&key) {
            tree.selected = Some(row.path.clone());
        }
        self.files.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
    }

    /// Open or close a folder (listing it the first time).
    fn set_folder_open(&mut self, key: u64, dir: &Path, open: bool, cx: &mut Context<Self>) {
        let Some(tree) = self.file_trees.get_mut(&key) else { return };
        if open {
            tree.expanded.insert(dir.to_path_buf());
            if !tree.children.contains_key(dir) {
                self.list_dir(key, dir.to_path_buf(), cx);
            }
        } else {
            tree.expanded.remove(dir);
        }
        cx.notify();
    }

    /// A folder opens or closes; a file shows in a tab.
    fn click_file_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, rows)) = self.shown_rows() else { return };
        let Some(row) = rows.get(ix).cloned() else { return };
        self.select_file_row(key, &row, ix);
        window.focus(&self.files.focus, cx);
        if row.dir {
            // A filter shows every folder open.
            if self.file_trees.get(&key).is_some_and(|t| t.filter.trim().is_empty()) {
                self.set_folder_open(key, &row.path, !row.expanded, cx);
            }
        } else {
            self.show_file(key, &row.path, window, cx);
        }
        cx.notify();
    }

    fn file_tree_key(&mut self, k: TreeKey, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, rows)) = self.shown_rows() else { return };
        if rows.is_empty() {
            return;
        }
        let at = rows.iter().position(|r| r.selected);
        let filtering = self.file_trees.get(&key).is_some_and(|t| !t.filter.trim().is_empty());
        let go = |this: &mut Self, ix: usize| {
            let ix = ix.min(rows.len() - 1);
            this.select_file_row(key, &rows[ix], ix);
        };
        match (k, at) {
            (TreeKey::Down, None) | (TreeKey::Up, None) => go(self, 0),
            (TreeKey::Down, Some(i)) => go(self, i + 1),
            (TreeKey::Up, Some(i)) => go(self, i.saturating_sub(1)),
            (TreeKey::Right, Some(i)) if rows[i].dir => {
                if !rows[i].expanded && !filtering {
                    self.set_folder_open(key, &rows[i].path, true, cx);
                } else if rows.get(i + 1).is_some_and(|r| r.depth > rows[i].depth) {
                    go(self, i + 1);
                }
            }
            (TreeKey::Left, Some(i)) => {
                if rows[i].dir && rows[i].expanded && !filtering {
                    self.set_folder_open(key, &rows[i].path, false, cx);
                } else if let Some(parent) = rows[..i].iter().rposition(|r| r.depth + 1 == rows[i].depth) {
                    go(self, parent);
                }
            }
            (TreeKey::Enter, Some(i)) => return self.click_file_row(i, window, cx),
            _ => {}
        }
        cx.notify();
    }

    fn file_row_action(&mut self, ix: usize, action: RowAction, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, rows)) = self.shown_rows() else { return };
        let Some(row) = rows.get(ix) else { return };
        let path = row.path.clone();
        match action {
            RowAction::Open if row.dir => {}
            RowAction::Open => self.show_file(key, &path, window, cx),
            RowAction::OpenIn => self.open_file(&path, cx),
            RowAction::Reveal => {
                cx.background_spawn(async move {
                    let _ = std::process::Command::new("/usr/bin/open").arg("-R").arg(&path).status();
                })
                .detach();
            }
            RowAction::CopyPath => cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string())),
            RowAction::CopyRelativePath => {
                let root = self.file_trees.get(&key).map(|t| t.root.clone()).unwrap_or_default();
                let rel = path.strip_prefix(&root).unwrap_or(&path);
                cx.write_to_clipboard(ClipboardItem::new_string(rel.display().to_string()));
            }
        }
    }
}

// ----- tabs' state -------------------------------------------------------------------------

/// A thread's open files: what each tab read (in memory; the pane orders the tabs).
#[derive(Default)]
pub(crate) struct FileTabs {
    pub(crate) tabs: Vec<FileTab>,
}

/// Recently opened files the launcher lists, per thread.
const RECENT_MAX: usize = 8;

pub(crate) struct FileTab {
    pub(crate) path: PathBuf,
    pub(crate) content: TabContent,
    /// The view picked; `None`: the file's default (see `shown_view`).
    pub(crate) view: Option<TabView>,
    pub(crate) wrap: bool,
}

/// How a text file shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabView {
    /// Markdown, rendered.
    Preview,
    /// A changed file's changes, with a few lines around each.
    Changes,
    /// The whole file (a changed one with its changes in place).
    File,
}

impl FileTab {
    /// The view shown: the one picked if the file has it, else Changes for a changed file,
    /// Preview for Markdown, or the file.
    pub(crate) fn shown_view(&self) -> TabView {
        let TabContent::Text { markdown, diff, .. } = &self.content else { return TabView::File };
        let has = |v: TabView| match v {
            TabView::Preview => *markdown,
            TabView::Changes => diff.is_some(),
            TabView::File => true,
        };
        match self.view.filter(|v| has(*v)) {
            Some(v) => v,
            None if diff.is_some() => TabView::Changes,
            None if *markdown => TabView::Preview,
            None => TabView::File,
        }
    }
}

#[derive(Clone)]
pub(crate) enum TabContent {
    Loading,
    /// Text in a read-only editor; Markdown can also show rendered, and a changed file its diff.
    Text { editor: Entity<EditorState>, markdown: bool, source: SharedString, diff: Option<DiffEditors> },
    Image(Option<(u64, u64)>),
    Unpreviewable(String),
    Failed(String),
}

/// A changed file's diff against HEAD, in two read-only editors: the changes only, and the
/// whole file.
#[derive(Clone)]
pub(crate) struct DiffEditors {
    added: usize,
    removed: usize,
    /// What they show, to keep them when a read finds the same diff.
    rows: (Vec<diff::Row>, Vec<diff::Row>),
    changes: Entity<EditorState>,
    full: Entity<EditorState>,
}

/// A read-only code editor: line numbers, syntax colors, search, no fold column.
fn code_editor(text: SharedString, language: &str, wrap: bool, window: &mut Window, cx: &mut Context<SpaceApp>) -> Entity<EditorState> {
    let language = language.to_string();
    cx.new(|cx| {
        let mut e = EditorState::new(window, cx)
            .language(language)
            .line_number(true)
            // No fold column: the line numbers stay narrow.
            .folding(false)
            .soft_wrap(wrap)
            .searchable(true)
            .default_value(text);
        e.set_readonly(true, cx);
        e
    })
}

/// A diff in a read-only editor: its rows as lines, the old and new numbers in the gutter,
/// added lines green and removed ones red (their changed words brighter), and the unchanged
/// lines left out as a quiet row.
pub(crate) fn diff_editor(d: &Diff, language: &str, wrap: bool, window: &mut Window, cx: &mut Context<SpaceApp>) -> Entity<EditorState> {
    let text: SharedString = d.rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>().join("\n").into();
    let width = d.rows.iter().filter_map(|r| r.old.max(r.new)).max().unwrap_or(1).to_string().len();
    let number = |n: Option<usize>| n.map_or_else(String::new, |n| n.to_string());
    let labels: Vec<SharedString> = d.rows.iter().map(|r| format!("{:>width$} {:>width$}", number(r.old), number(r.new)).into()).collect();
    let (green, red) = (color::green(), color::red());
    let mut backgrounds = HashMap::new();
    let (mut words, mut quiet) = (Vec::new(), Vec::new());
    // Opaque, so it replaces syntax colors (decorations blend over them).
    let muted = color::surface().blend(color::text_3());
    let mut at = 0;
    for (line, r) in d.rows.iter().enumerate() {
        let tint = match r.kind {
            Kind::Added => Some(green),
            Kind::Removed => Some(red),
            Kind::Skipped => {
                backgrounds.insert(line, color::surface());
                quiet.push(TextDecoration::new(at..at + r.text.len(), HighlightStyle { color: Some(muted), ..Default::default() }));
                None
            }
            Kind::Same => None,
        };
        if let Some(tint) = tint {
            backgrounds.insert(line, tint.opacity(0.12));
            words.extend(r.words.iter().map(|w| RangeDecoration::new(at + w.start..at + w.end).with_style(RangeDecorationStyle::Fill).with_color(tint.opacity(0.30))));
        }
        at += r.text.len() + 1;
    }
    let editor = code_editor(text, language, wrap, window, cx);
    editor.update(cx, |e, cx| {
        e.set_line_labels(Some(labels), cx);
        e.create_line_decorations_collection(std::rc::Rc::new(RowBackgrounds(backgrounds)), cx);
        if !words.is_empty() {
            e.create_range_decorations_collection(words, cx);
        }
        if !quiet.is_empty() {
            e.create_decorations_collection(quiet, cx);
        }
    });
    editor
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn is_markdown(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_lowercase().as_str(), "md" | "mdx" | "markdown"))
}

/// The editor's language for a file: its extension (the highlighter knows those), or a name
/// for the well-known files without one.
pub(crate) fn editor_language(path: &Path) -> String {
    let name = file_name(path).to_lowercase();
    match name.as_str() {
        "makefile" | "gnumakefile" => "make".into(),
        "dockerfile" => "dockerfile".into(),
        "justfile" => "make".into(),
        _ => path.extension().and_then(|e| e.to_str()).map_or_else(|| "text".into(), str::to_lowercase),
    }
}

/// A diff's row colors (added, removed, the quiet skipped rows), as bands across the row and its
/// gutter.
struct RowBackgrounds(HashMap<usize, Hsla>);

impl gpui::component::input::LineDecorationProvider for RowBackgrounds {
    fn line_decorations(&self, rows: std::ops::Range<usize>, _: &App) -> Vec<gpui::component::input::LineDecoration> {
        rows.filter_map(|row| self.0.get(&row).map(|bg| gpui::component::input::LineDecoration::new(row).with_background(*bg))).collect()
    }
}
