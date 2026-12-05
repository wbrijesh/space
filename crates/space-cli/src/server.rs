//! The Space server, as `space` talks to it: the shared server's socket in Space's folder
//! (`space_core::remote`'s `cli.*` requests), started under its keeper if it isn't running, as
//! the app starts it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use futures::FutureExt as _;
use serde::Serialize;
use serde::de::DeserializeOwned;
use space_core::remote;
use space_plugin::rpc::{Peer, RpcError};

/// Space's folder, as the app finds it: `SPACE_SERVER_DIR` (a test server), else beside the
/// settings file (`SPACE_SETTINGS`), else `~/.space`.
pub fn space_dir(home: &Path) -> PathBuf {
    let env = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    env("SPACE_SERVER_DIR")
        .or_else(|| env("SPACE_SETTINGS").and_then(|s| s.parent().map(Path::to_path_buf)))
        .unwrap_or_else(|| home.join(".space"))
}

pub struct Server {
    peer: Peer,
}

impl Server {
    /// The running server, or `None` when there's none.
    pub async fn running(space_dir: &Path) -> Option<Server> {
        let stream = tokio::net::UnixStream::connect(remote::socket_path(space_dir)).await.ok()?;
        let (read, write) = stream.into_split();
        let ignore = Arc::new(|method: String, _| async move { Err(RpcError::method_not_found(&method)) }.boxed());
        let (peer, _task) = Peer::spawn(read, write, ignore, Arc::new(|_, _| {}));
        Some(Server { peer })
    }

    /// The server, started if it isn't running (its keeper first, as the app does).
    pub async fn start(space_dir: &Path, home: &Path) -> Result<Server> {
        if let Some(server) = Server::running(space_dir).await {
            return Ok(server);
        }
        // Beside this executable: the app's Contents/Helpers, or target/<profile>.
        let exe = std::env::current_exe().context("finding space-cli")?;
        let helpers = exe.parent().context("finding Space's helpers")?;
        let (keeper, server) = (helpers.join("space-keeper"), helpers.join("space-server"));
        if !keeper.is_file() || !server.is_file() {
            anyhow::bail!("Space isn't running, and there's no Space server beside {} to start", exe.display());
        }
        let keeper_socket = space_keeper::daemon::socket_path(space_dir);
        let logs = space_dir.join("logs");
        if tokio::net::UnixStream::connect(&keeper_socket).await.is_err() {
            let args = ["--space-dir".into(), space_dir.display().to_string(), "--project".into(), home.display().to_string(), "--no-folder".into()];
            let command = space_keeper::ServerCommand { program: server, args: args.to_vec() };
            space_keeper::client::start(&keeper, &keeper_socket, &logs.join("keeper.log"), Some(&command)).await?;
        }
        for _ in 0..300 {
            if let Some(server) = Server::running(space_dir).await {
                return Ok(server);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        anyhow::bail!("the Space server didn't start; see {}", logs.join("server.log").display())
    }

    pub async fn call<R: DeserializeOwned>(&self, method: &str, params: impl Serialize) -> Result<R> {
        let params = serde_json::to_value(params)?;
        let value = self.peer.request(method, params, None).await.map_err(|e| anyhow!("{}", e.message))?;
        serde_json::from_value(value).map_err(|e| anyhow!("unreadable answer to {method}: {e}"))
    }

    /// Ask the server to quit (Quit Server): the app, its agents and terminals go with it. The
    /// connection ending before an answer means it did.
    pub async fn quit(&self) -> Result<()> {
        match self.peer.request("server.quit", serde_json::json!([]), Some(Duration::from_secs(10))).await {
            Ok(_) => Ok(()),
            Err(_) if self.peer.is_closed() => Ok(()),
            Err(e) => Err(anyhow!("{}", e.message)),
        }
    }
}
