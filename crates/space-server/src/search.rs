//! Searching saved threads (`host.search_threads`, and phones' `search`), by
//! [`space_core::search`]. Each thread's text is read from the store the first time a search
//! needs it, then kept current from its session events as they pass, and read again when its
//! summary was saved after it was read (a rename, a turn written by another server); writes
//! waiting are flushed first, so a thread just used is found as it is. Nothing is
//! kept on disk: the first search after a start reads every thread (tens of milliseconds for
//! hundreds of threads).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use space_core::protocol::service::ThreadMeta;
use space_core::search::{Doc, Query, ThreadHit, matches};
use space_core::{Host, SessionEvent, format};

/// How long a search waits for what's waiting to be written.
const FLUSH: std::time::Duration = std::time::Duration::from_millis(500);

#[derive(Default)]
pub(crate) struct Index {
    /// Each thread's text, and when it was read (Unix ms).
    docs: Mutex<HashMap<String, (u64, Doc)>>,
    /// Each folder's project.
    projects: Mutex<HashMap<PathBuf, PathBuf>>,
}

/// A long paste's text, from its file.
fn read_text(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

impl Index {
    /// A session event of thread `thread`: its text, if read already, has it too.
    pub fn event(&self, thread: &str, event: &SessionEvent) {
        if let Some((_, doc)) = self.docs.lock().unwrap().get_mut(thread) {
            doc.apply(event, read_text);
        }
    }

    /// The thread was deleted.
    pub fn forget(&self, thread: &str) {
        self.docs.lock().unwrap().remove(thread);
    }

    /// The saved threads matching `query` (done ones too with `done`), in no order.
    pub async fn search(&self, host: &Host, query: &str, done: bool) -> anyhow::Result<Vec<ThreadHit>> {
        let query = Query::new(query);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        // What's waiting to be written goes first, so a thread just used is searched as it is.
        host.flush_saves(FLUSH).await;
        let metas = host.list_threads().await?;
        for m in &metas {
            let fresh = self.docs.lock().unwrap().get(&m.id).is_some_and(|(read, _)| *read >= m.updated_ms);
            if fresh {
                continue;
            }
            let read = crate::mobile::now_ms();
            match host.load_thread(&m.id).await {
                Ok((_, events, _)) => {
                    let doc = tokio::task::spawn_blocking(move || Doc::from_events(&events, read_text)).await?;
                    self.docs.lock().unwrap().insert(m.id.clone(), (read, doc));
                }
                Err(e) => tracing::warn!("search: reading thread {}: {e:#}", m.id),
            }
        }
        let docs = self.docs.lock().unwrap();
        let mut hits = Vec::new();
        for m in metas.iter().filter(|m| m.side_of.is_none() && (done || m.done_ms.is_none())) {
            let own = docs.get(&m.id).map(|(_, d)| d);
            let sides = metas.iter().filter(|s| s.side_of.as_deref() == Some(m.id.as_str())).filter_map(|s| docs.get(&s.id).map(|(_, d)| d));
            let texts: Vec<&Doc> = own.into_iter().chain(sides).collect();
            if let Some(hit) = matches(&query, &m.title, &self.project_name(m), &texts) {
                hits.push(ThreadHit { thread_id: m.id.clone(), hit });
            }
        }
        Ok(hits)
    }

    /// The name of the thread's project (`~` for home).
    fn project_name(&self, meta: &ThreadMeta) -> String {
        let dir = Path::new(&meta.project);
        let project = self.projects.lock().unwrap().entry(dir.to_path_buf()).or_insert_with(|| format::project_of(dir)).clone();
        if format::dirs_home().as_deref() == Some(project.as_path()) { "~".into() } else { format::dir_name(&project) }
    }
}
