//! `space-share`: shares a thread by link. The thread goes up as a secret GitHub gist through
//! the GitHub CLI, signed in as you ([`gh`]), in the form the viewer reads ([`content`]); the
//! link opens it in the viewer (`web/share`). Sharing again updates the same gist, so the link
//! stays; Stop Sharing, or deleting the thread, deletes it. Links are kept in [`shares`].

mod content;
mod gh;
mod shares;

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use space_plugin::protocol::service::*;
use space_plugin::{Host, Plugin, RpcError};
use tokio::sync::Mutex;

use gh::ApiError;
use shares::{Record, Shares};

/// Where links open: the viewer, which reads `#<owner>/<gist id>` in the browser.
const VIEWER: &str = "https://space.brijesh.dev/t";

struct SharePlugin {
    /// One call at a time: publishing a thread twice at once mustn't make two gists.
    shares: Mutex<Shares>,
    viewer: String,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or_default()
}

fn problem(problem: ShareProblem) -> SharePublished {
    SharePublished { share: None, problem: Some(problem) }
}

impl SharePlugin {
    fn link(&self, owner: &str, gist_id: &str) -> String {
        format!("{}#{owner}/{gist_id}", self.viewer)
    }

    async fn publish(&self, request: SharePublish) -> Result<SharePublished, RpcError> {
        let mut shares = self.shares.lock().await;
        let Some(gh) = gh::find() else { return Ok(problem(gh::not_installed())) };
        match gh::check(&gh).await {
            Ok(Ok(_)) => {}
            Ok(Err(p)) => return Ok(problem(p)),
            Err(e) => return Err(RpcError::internal(e)),
        }
        let now = now_ms();
        let home = std::env::var("HOME").ok();
        let files = content::files(&request, home.as_deref(), now).map_err(|_| RpcError::internal("This thread is too long to share"))?;
        let before = shares.by_thread.get(&request.thread_id).cloned();
        let uploaded = match &before {
            Some(record) => match gh::update(&gh, &record.gist_id, &content::body(&request.title, &files, &record.files)).await {
                // Deleted on GitHub (or made by another account): a new gist, a new link.
                Err(ApiError::NotFound) => gh::create(&gh, &content::body(&request.title, &files, &[])).await,
                done => done,
            },
            None => gh::create(&gh, &content::body(&request.title, &files, &[])).await,
        };
        let gist = match uploaded {
            Ok(gist) => gist,
            Err(ApiError::Problem(p)) => return Ok(problem(p)),
            Err(ApiError::NotFound) => return Err(RpcError::internal("GitHub answered: Not Found (HTTP 404)")),
            Err(ApiError::Other(e)) => return Err(RpcError::internal(e)),
        };
        let url = self.link(&gist.owner, &gist.id);
        let record = Record { gist_id: gist.id, owner: gist.owner, url: url.clone(), published_ms: now, files: files.keys().cloned().collect() };
        shares.by_thread.insert(request.thread_id, record);
        // The link works either way; only remembering it failed (Stop Sharing won't know it).
        if let Err(e) = shares.save() {
            eprintln!("share: {e}");
        }
        Ok(SharePublished { share: Some(Share { url, published_ms: now }), problem: None })
    }

    async fn unpublish(&self, thread_id: &str) -> Result<(), RpcError> {
        let mut shares = self.shares.lock().await;
        let Some(record) = shares.by_thread.get(thread_id).cloned() else { return Ok(()) };
        let gh = gh::find().ok_or_else(|| RpcError::internal("Install the GitHub CLI to stop sharing"))?;
        match gh::delete(&gh, &record.gist_id).await {
            Ok(()) => {}
            Err(ApiError::Problem(_)) => return Err(RpcError::internal("Sign in to GitHub (gh auth login) to stop sharing")),
            Err(ApiError::NotFound) => {}
            Err(ApiError::Other(e)) => return Err(RpcError::internal(e)),
        }
        shares.by_thread.remove(thread_id);
        shares.save().map_err(RpcError::internal)
    }
}

impl Plugin for SharePlugin {
    async fn initialize(&self, init: Initialize, _host: Host) -> Result<Initialized, RpcError> {
        let path = init.space_dir.map(|d| PathBuf::from(d).join("share").join("shares.json"));
        *self.shares.lock().await = Shares::load(path);
        Ok(Initialized::default())
    }

    async fn share_publish(&self, request: SharePublish) -> Result<SharePublished, RpcError> {
        self.publish(request).await
    }

    async fn share_list(&self) -> Result<ShareList, RpcError> {
        let shares = self.shares.lock().await;
        let shares = shares.by_thread.iter().map(|(id, r)| (id.clone(), Share { url: r.url.clone(), published_ms: r.published_ms })).collect();
        Ok(ShareList { shares })
    }

    async fn share_unpublish(&self, thread: ThreadRef) -> Result<(), RpcError> {
        self.unpublish(&thread.thread_id).await
    }

    /// A deleted thread's link goes with it.
    async fn observe(&self, event: Observed) {
        if let Observed::ThreadDeleted { thread_id } = event
            && let Err(e) = self.unpublish(&thread_id).await
        {
            eprintln!("share: taking down deleted thread {thread_id}'s link: {}", e.message);
        }
    }
}

fn main() {
    let viewer = std::env::var("SPACE_SHARE_VIEWER").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| VIEWER.to_string());
    space_plugin::run(SharePlugin { shares: Mutex::new(Shares::load(None)), viewer });
}
