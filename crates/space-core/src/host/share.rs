//! Shared threads (the `share` seam): the app's share button puts a thread online through the
//! `share` provider, which keeps the links. The host only passes the calls on.

use std::time::Duration;

use anyhow::{Result, anyhow};
use serde::Serialize;
use serde::de::DeserializeOwned;
use space_protocol::CAP_SHARE;
use space_protocol::service::{self as svc, SharePublish, SharePublished, ShareList, ThreadRef};

use super::Host;

/// Publishing uploads the thread (images too): it may take a while on a slow network.
const PUBLISH_TIMEOUT: Duration = Duration::from_secs(120);
const SHARE_TIMEOUT: Duration = Duration::from_secs(30);

impl Host {
    /// Whether a share provider is installed (on and approved): the app shows the share button.
    pub fn has_share(&self) -> bool {
        !self.inner.providers(CAP_SHARE).is_empty()
    }

    /// Put a thread online behind a link (or update what its link shows); or what the user must
    /// fix first.
    pub async fn share_publish(&self, request: SharePublish) -> Result<SharePublished> {
        self.share_call(svc::SHARE_PUBLISH, request, PUBLISH_TIMEOUT).await
    }

    /// Every shared thread's link, by thread id.
    pub async fn share_list(&self) -> Result<ShareList> {
        self.share_call(svc::SHARE_LIST, serde_json::json!({}), SHARE_TIMEOUT).await
    }

    /// Take a thread's link down.
    pub async fn share_unpublish(&self, thread_id: &str) -> Result<()> {
        let _: serde_json::Value = self.share_call(svc::SHARE_UNPUBLISH, ThreadRef { thread_id: thread_id.to_string() }, SHARE_TIMEOUT).await?;
        Ok(())
    }

    async fn share_call<P: Serialize + Send + Sync + 'static, R: DeserializeOwned + Send + 'static>(&self, method: &'static str, params: P, timeout: Duration) -> Result<R> {
        let plugin = self.inner.providers(CAP_SHARE).into_iter().next().ok_or_else(|| anyhow!("no share plugin is installed"))?;
        let inner = self.inner.clone();
        let (id, name) = (plugin.id().to_string(), plugin.manifest.name.clone());
        self.inner
            .rt
            .spawn(async move { inner.call_service(&id, method, &params, timeout).await })
            .await?
            .map_err(|e| anyhow!("{name} ({method}): {e}"))
    }
}
