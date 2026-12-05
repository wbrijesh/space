//! How a list of threads is laid out by project, the same on the Mac and the phone, for the inbox
//! and for Done. Pinned threads (the inbox's) lead under "Pinned" and are listed again under their
//! project. Then the projects: pinned ones first, in the order they were pinned, then the rest
//! alphabetically (case aside) with home (`~`) last. Within a project the newest first, by the
//! time each item gives (the inbox: when its first message went; Done: when it was done). A
//! collapsed project shows its header only.

use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::format;

/// A thread to lay out.
#[derive(Debug, Clone)]
pub struct Item<'a, K> {
    pub key: K,
    pub pinned: bool,
    /// Newest first within its project.
    pub at_ms: u64,
    /// Its project ([`format::project_of`] its folder).
    pub project: &'a Path,
}

/// What the layout follows besides the items.
#[derive(Debug, Clone, Copy, Default)]
pub struct Layout<'a> {
    /// In the order they were pinned.
    pub pinned_projects: &'a [PathBuf],
    pub collapsed: &'a [PathBuf],
    pub home: Option<&'a Path>,
    /// Pinned threads lead under "Pinned" (the inbox; Done has no Pinned section).
    pub pinned_section: bool,
}

#[derive(Debug, Clone, PartialEq, Hash)]
pub enum Row<K> {
    /// "Pinned", over the pinned threads.
    PinnedHeader,
    Project(Header<K>),
    /// `in_pinned`: its copy under Pinned (a pinned thread is also under its project).
    Thread { key: K, pinned: bool, in_pinned: bool },
}

/// A project's header.
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct Header<K> {
    pub root: PathBuf,
    /// The folder's name (`~` for home).
    pub name: String,
    /// The folder it's in, when another project listed has the same name.
    pub parent: Option<String>,
    pub collapsed: bool,
    pub pinned: bool,
    /// Its threads, as listed under it (hidden while collapsed).
    pub keys: Vec<K>,
}

/// The rows for `items` (see the module docs).
pub fn rows<K: Clone + Ord>(items: &[Item<K>], layout: &Layout) -> Vec<Row<K>> {
    let mut newest: Vec<&Item<K>> = items.iter().collect();
    newest.sort_by(|a, b| (Reverse(a.at_ms), Reverse(&a.key)).cmp(&(Reverse(b.at_ms), Reverse(&b.key))));
    let mut rows = Vec::new();
    if layout.pinned_section && newest.iter().any(|t| t.pinned) {
        rows.push(Row::PinnedHeader);
        rows.extend(newest.iter().filter(|t| t.pinned).map(|t| Row::Thread { key: t.key.clone(), pinned: true, in_pinned: true }));
    }
    // Each project's threads, newest first, in one pass. Paths are compared as bytes (they all
    // come from `format::project_of`): `Path`'s own equality parses components, and this runs
    // on every render of a sidebar that may hold thousands of threads.
    let mut projects: Vec<&Path> = Vec::new();
    let mut threads_of: HashMap<&std::ffi::OsStr, Vec<&Item<K>>> = HashMap::new();
    for t in &newest {
        threads_of
            .entry(t.project.as_os_str())
            .or_insert_with(|| {
                projects.push(t.project);
                Vec::new()
            })
            .push(t);
    }
    let is_home = |p: &Path| layout.home.is_some_and(|h| h.as_os_str() == p.as_os_str());
    let name = |p: &Path| if is_home(p) { "~".to_string() } else { format::dir_name(p) };
    let pin_rank = |p: &Path| layout.pinned_projects.iter().position(|q| q.as_os_str() == p.as_os_str()).unwrap_or(usize::MAX);
    let names: HashMap<&std::ffi::OsStr, String> = projects.iter().map(|p| (p.as_os_str(), name(p))).collect();
    // How many projects (home aside) go by each name: those that share one show their parent.
    let mut named: HashMap<&str, usize> = HashMap::new();
    for p in projects.iter().filter(|p| !is_home(p)) {
        *named.entry(names[p.as_os_str()].as_str()).or_default() += 1;
    }
    projects.sort_by_cached_key(|p| (pin_rank(p), is_home(p), names[p.as_os_str()].to_lowercase(), p.to_path_buf()));
    for project in &projects {
        let label = names[project.as_os_str()].clone();
        let shared = !is_home(project) && named.get(label.as_str()).is_some_and(|n| *n > 1);
        let parent = shared.then(|| project.parent().map(format::dir_name)).flatten();
        let mine = &threads_of[project.as_os_str()];
        let collapsed = layout.collapsed.iter().any(|c| c.as_os_str() == project.as_os_str());
        rows.push(Row::Project(Header {
            root: project.to_path_buf(),
            name: label,
            parent,
            collapsed,
            pinned: pin_rank(project) != usize::MAX,
            keys: mine.iter().map(|t| t.key.clone()).collect(),
        }));
        if !collapsed {
            rows.extend(mine.iter().map(|t| Row::Thread { key: t.key.clone(), pinned: t.pinned, in_pinned: false }));
        }
    }
    rows
}

/// The threads shown, each once, in the order first shown: what stepping through them visits.
pub fn shown_keys<K: Clone + PartialEq>(rows: &[Row<K>]) -> Vec<K> {
    let mut keys: Vec<K> = Vec::new();
    for row in rows {
        if let Row::Thread { key, .. } = row
            && !keys.contains(key)
        {
            keys.push(key.clone());
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Header, Item, Layout, Row, rows};

    fn item(key: u64, pinned: bool, at_ms: u64, project: &Path) -> Item<'_, u64> {
        Item { key, pinned, at_ms, project }
    }

    fn header(rows: &[Row<u64>], name: &str) -> Header<u64> {
        rows.iter()
            .find_map(|r| match r {
                Row::Project(p) if p.name == name => Some(p.clone()),
                _ => None,
            })
            .expect("project listed")
    }

    fn shape(rows: &[Row<u64>]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                Row::PinnedHeader => "Pinned".into(),
                Row::Project(p) => format!("# {}{}", p.name, if p.pinned { " (pinned)" } else { "" }),
                Row::Thread { key, pinned, in_pinned } => format!("{key}{}{}", if *pinned { "p" } else { "" }, if *in_pinned { "^" } else { "" }),
            })
            .collect()
    }

    #[test]
    fn threads_are_grouped_by_project_in_alphabetical_order_with_home_last() {
        let home = PathBuf::from("/Users/me");
        let (space, api, notes) = (home.join("code/space"), home.join("code/Api"), home.join("notes"));
        let items = [
            item(1, false, 100, &space),
            item(2, false, 300, &home),
            item(3, true, 200, &space),
            item(4, false, 400, &api),
            item(5, false, 250, &space),
            item(6, false, 50, &notes),
        ];
        let layout = Layout { home: Some(&home), pinned_section: true, ..Default::default() };
        let rows = rows(&items, &layout);
        // Pinned on top and again under its project; projects A to Z, case aside, `~` last; each
        // project's threads newest first.
        assert_eq!(shape(&rows), ["Pinned", "3p^", "# Api", "4", "# notes", "6", "# space", "5", "3p", "1", "# ~", "2"]);
        assert_eq!(header(&rows, "space").keys, [5, 3, 1]);
        // Done has no Pinned section.
        let done = super::rows(&items, &Layout { pinned_section: false, ..layout });
        assert_eq!(shape(&done)[..2], ["# Api", "4"]);
    }

    #[test]
    fn pinned_projects_lead_in_the_order_they_were_pinned() {
        let home = PathBuf::from("/Users/me");
        let (a, b, c) = (PathBuf::from("/x/a"), PathBuf::from("/x/b"), PathBuf::from("/x/c"));
        let items = [item(1, false, 1, &a), item(2, false, 2, &b), item(3, false, 3, &c), item(4, false, 4, &home)];
        let pinned = [home.clone(), c.clone()];
        let layout = Layout { pinned_projects: &pinned, home: Some(&home), pinned_section: true, ..Default::default() };
        // Listed once each, the pinned first (home too, though it's otherwise last).
        assert_eq!(shape(&rows(&items, &layout)), ["# ~ (pinned)", "4", "# c (pinned)", "3", "# a", "1", "# b", "2"]);
    }

    #[test]
    fn a_collapsed_project_shows_only_its_header() {
        let (a, b) = (PathBuf::from("/x/a"), PathBuf::from("/x/b"));
        let items = [item(1, true, 100, &a), item(2, false, 200, &a), item(3, false, 300, &b)];
        let collapsed = [a.clone()];
        let rows = rows(&items, &Layout { collapsed: &collapsed, pinned_section: true, ..Default::default() });
        // The pinned thread still shows under Pinned.
        assert_eq!(super::shown_keys(&rows), [1, 3]);
        let a = header(&rows, "a");
        assert!(a.collapsed);
        assert_eq!(a.keys, [2, 1]);
        assert!(super::rows::<u64>(&[], &Layout::default()).is_empty());
    }

    #[test]
    fn projects_with_the_same_name_show_the_folder_they_are_in() {
        let (work, play, other) = (PathBuf::from("/w/work/api"), PathBuf::from("/w/play/api"), PathBuf::from("/w/web"));
        let items = [item(1, false, 1, &work), item(2, false, 2, &play), item(3, false, 3, &other)];
        let parents: Vec<(String, Option<String>)> = rows(&items, &Layout::default())
            .iter()
            .filter_map(|r| if let Row::Project(p) = r { Some((p.name.clone(), p.parent.clone())) } else { None })
            .collect();
        assert_eq!(parents, [("api".into(), Some("play".into())), ("api".into(), Some("work".into())), ("web".into(), None)]);
    }
}
