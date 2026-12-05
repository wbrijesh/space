//! The `session-store` seam: saved threads. The app decides what a thread is and when to save
//! it; the store keeps each thread's summary and its events, and the folder its agent may keep
//! the session's own files in.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use serde::Serialize;
use serde::de::DeserializeOwned;
use space_protocol::CAP_SESSION_STORE;
use space_protocol::service::{self as svc, ThreadMeta};

use super::{Host, HostInner};
use crate::session::SessionEvent;

/// Loading a long thread reads a large file.
const STORE_TIMEOUT: Duration = Duration::from_secs(20);

/// One thread's save at quit ([`Host::save_threads_blocking`]).
pub struct ThreadSave {
    pub id: String,
    pub meta: ThreadMeta,
    /// The event number of the first of `events`.
    pub first: u64,
    pub events: Vec<SessionEvent>,
}

impl Host {
    /// Whether a session store is installed (on and approved).
    pub fn has_session_store(&self) -> bool {
        !self.inner.providers(CAP_SESSION_STORE).is_empty()
    }

    /// Every saved thread, newest first.
    pub async fn list_threads(&self) -> Result<Vec<ThreadMeta>> {
        let list: svc::StoredThreads = self.store_call(svc::STORE_LIST, serde_json::json!({})).await?;
        Ok(list.threads)
    }

    /// A saved thread's summary, its events (events this Space can't read are left out) and
    /// how many events the store has (the `first` of the next write).
    pub async fn load_thread(&self, thread_id: &str) -> Result<(ThreadMeta, Vec<SessionEvent>, u64)> {
        let stored: svc::StoredThread = self.store_call(svc::STORE_LOAD, thread_ref(thread_id)).await?;
        let count = stored.events.len() as u64;
        let events = stored
            .events
            .into_iter()
            .filter_map(|e| serde_json::from_value(e).map_err(|err| tracing::warn!("skipping a saved event of {thread_id}: {err}")).ok())
            .collect();
        Ok((stored.meta, events, count))
    }

    /// Append `events` to a thread, the first being its event number `first` (events the store
    /// already has are skipped), and, with `meta`, replace its summary.
    pub async fn save_thread(&self, thread_id: &str, meta: Option<ThreadMeta>, first: u64, events: &[SessionEvent]) -> Result<()> {
        let events = events.iter().map(serde_json::to_value).collect::<Result<_, _>>()?;
        let write = svc::StoreWrite { thread_id: thread_id.to_string(), meta, events, first };
        let _: serde_json::Value = self.store_call(svc::STORE_WRITE, write).await?;
        Ok(())
    }

    /// Save threads, then delete threads, while Space quits (from a thread outside the
    /// runtime), waiting at most `timeout` in all. Call before [`Host::shutdown`], which stops
    /// the store.
    pub fn save_threads_blocking(&self, saves: Vec<ThreadSave>, deletes: Vec<String>, timeout: Duration) {
        if saves.is_empty() && deletes.is_empty() {
            return;
        }
        let host = self.clone();
        let saved = self.inner.rt.block_on(tokio::time::timeout(timeout, async move {
            for save in saves {
                if let Err(e) = host.save_thread(&save.id, Some(save.meta), save.first, &save.events).await {
                    tracing::warn!("saving thread {}: {e:#}", save.id);
                }
            }
            for id in deletes {
                if let Err(e) = host.delete_thread(&id).await {
                    tracing::warn!("deleting thread {id}: {e:#}");
                }
            }
        }));
        if saved.is_err() {
            tracing::warn!("quitting before every thread was saved");
        }
    }

    /// Delete a saved thread; plugins that observe `thread/deleted` drop what they keep of it,
    /// and the agent what it keeps of the thread's sessions (`_space/sessions/delete`).
    pub async fn delete_thread(&self, thread_id: &str) -> Result<()> {
        self.forget_saves(thread_id);
        // Read before it goes: the sessions the thread ran in.
        let sessions = match self.load_thread(thread_id).await {
            Ok((meta, events, _)) => thread_sessions(&meta, &events),
            Err(e) => {
                tracing::debug!("reading thread {thread_id} before deleting it: {e:#}");
                Vec::new()
            }
        };
        self.inner.observe(svc::Observed::ThreadDeleted { thread_id: thread_id.to_string() });
        let _: serde_json::Value = self.store_call(svc::STORE_DELETE, thread_ref(thread_id)).await?;
        self.delete_agent_sessions(sessions);
        Ok(())
    }

    /// Ask the agents to delete what they keep of `sessions` (what [`Host::delete_thread`] does
    /// with the thread's): every running agent that can, else the next one that starts.
    pub fn delete_agent_sessions(&self, sessions: Vec<space_protocol::SessionAt>) {
        self.inner.delete_agent_sessions(sessions);
    }

    /// The folder the thread's attached images are kept in: the store's, else (no store, or it
    /// keeps none) a temporary one.
    pub async fn thread_attachments_dir(&self, thread_id: &str) -> PathBuf {
        let temp = || std::env::temp_dir().join("space-attachments").join(thread_id);
        if !self.has_session_store() {
            return temp();
        }
        match self.store_call::<_, svc::AttachmentsDir>(svc::STORE_ATTACHMENTS_DIR, thread_ref(thread_id)).await {
            Ok(d) => PathBuf::from(d.dir),
            Err(e) => {
                tracing::debug!("{e:#}");
                temp()
            }
        }
    }

    async fn store_call<P: Serialize + Send + Sync + 'static, R: DeserializeOwned + Send + 'static>(&self, method: &'static str, params: P) -> Result<R> {
        let inner = self.inner.clone();
        self.inner.rt.spawn(async move { inner.store_call(method, &params).await }).await?
    }
}

/// The agent sessions a thread ran in: its current one, and each one it went back from (a rewind
/// goes on in a copy). One that couldn't be continued ([`SessionEvent::NewSession`]) isn't
/// named anywhere, and is left.
fn thread_sessions(meta: &ThreadMeta, events: &[SessionEvent]) -> Vec<space_protocol::SessionAt> {
    let mut ids: Vec<&str> = meta.session_id.as_deref().into_iter().collect();
    for e in events {
        if let SessionEvent::Rewound { session_id, .. } = e
            && !ids.contains(&session_id.as_str())
        {
            ids.push(session_id);
        }
    }
    ids.into_iter().map(|id| space_protocol::SessionAt { session_id: id.to_string(), cwd: meta.project.clone() }).collect()
}

impl HostInner {
    /// Ask every running agent that can to delete what it keeps of `sessions` (each skips those
    /// it doesn't know). With none running, they wait for the next agent that starts, with the
    /// ones waiting already (called with none to send those).
    pub(super) fn delete_agent_sessions(self: &Arc<Self>, sessions: Vec<space_protocol::SessionAt>) {
        let agents: Vec<_> = self.agents.lock().unwrap().values().filter_map(std::sync::Weak::upgrade).filter(|a| a.is_running() && a.delete_sessions).collect();
        let mut waiting = self.session_deletes.lock().unwrap();
        waiting.extend(sessions);
        if agents.is_empty() || waiting.is_empty() {
            return;
        }
        let sessions = std::mem::take(&mut *waiting);
        drop(waiting);
        for agent in agents {
            let request = space_protocol::DeleteSessions { sessions: sessions.clone() };
            self.rt.spawn(async move {
                match agent.delete_sessions(request).await {
                    Ok(r) => tracing::info!("`{}` deleted what it kept of {} sessions", agent.plugin_id, r.deleted),
                    Err(e) => tracing::warn!("asking `{}` to delete sessions: {e:#}", agent.plugin_id),
                }
            });
        }
    }

    async fn store_call<P: Serialize, R: DeserializeOwned>(self: &Arc<Self>, method: &str, params: &P) -> Result<R> {
        let plugin = self.providers(CAP_SESSION_STORE).into_iter().next().ok_or_else(|| anyhow!("no session store is installed"))?;
        self.call_service(plugin.id(), method, params, STORE_TIMEOUT)
            .await
            .map_err(|e| anyhow!("{} ({method}): {e}", plugin.manifest.name))
    }
}

fn thread_ref(thread_id: &str) -> svc::ThreadRef {
    svc::ThreadRef { thread_id: thread_id.to_string() }
}

#[cfg(test)]
mod tests {
    use space_protocol::service::ThreadMeta;

    use crate::session::SessionEvent;

    #[test]
    fn a_threads_sessions_are_its_own_and_those_it_went_back_from() {
        let meta = ThreadMeta { project: "/work".into(), session_id: Some("s3".into()), ..Default::default() };
        let rewound = |s: &str| SessionEvent::Rewound { message_id: "m".into(), session_id: s.into() };
        let events = [rewound("s1"), SessionEvent::TurnStarted, rewound("s2"), rewound("s1")];
        let ids: Vec<_> = super::thread_sessions(&meta, &events).into_iter().map(|s| (s.session_id, s.cwd)).collect();
        assert_eq!(ids, [("s3", "/work"), ("s1", "/work"), ("s2", "/work")].map(|(a, b)| (a.to_string(), b.to_string())));
        assert!(super::thread_sessions(&ThreadMeta::default(), &[]).is_empty());
    }
}
