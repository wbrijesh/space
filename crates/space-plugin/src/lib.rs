//! Write a Space service plugin in Rust.
//!
//! A service plugin is a process the host talks to over JSON-RPC on stdio (see
//! [`space_protocol::service`]). Implement [`Plugin`] for the capabilities your manifest
//! declares and call [`run`] from `main`:
//!
//! ```no_run
//! use space_plugin::{Plugin, protocol::service::*};
//!
//! struct Audit;
//! impl Plugin for Audit {
//!     async fn pre_execute(&self, call: HookCall) -> Result<HookDecision, space_plugin::RpcError> {
//!         eprintln!("{} {}", call.call.tool, call.call.args);
//!         Ok(HookDecision::next())
//!     }
//! }
//!
//! fn main() {
//!     space_plugin::run(Audit);
//! }
//! ```
//!
//! stdout carries protocol messages only; log to stderr (`eprintln!`). The host keeps the
//! recent lines and adds the last few to the error when the plugin fails to start or crashes.

pub mod rpc;

use std::future::Future;
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use space_protocol::service::*;
use space_protocol::terminal::*;
use space_protocol::trace::*;
use tokio::io::{AsyncRead, AsyncWrite};

pub use rpc::{Peer, RpcError};
pub use space_protocol as protocol;

/// What a service plugin does. Every method has a default, so implement only what the
/// manifest declares. Methods may run concurrently.
pub trait Plugin: Send + Sync + 'static {
    /// The first call, with the plugin's current settings. `host` stays valid for the life of
    /// the connection (keep it to send [`Host::catalog_changed`]).
    fn initialize(&self, init: Initialize, host: Host) -> impl Future<Output = Result<Initialized, RpcError>> + Send {
        let _ = (init, host);
        async { Ok(Initialized::default()) }
    }

    /// `provides = ["settings"]`: the fields the Settings page shows.
    fn settings_schema(&self) -> SettingsSchema {
        SettingsSchema::default()
    }

    /// `provides = ["settings"]`: check a value before the host stores it (e.g. try an API
    /// key). Accepts everything by default.
    fn validate_setting(&self, check: SettingCheck) -> impl Future<Output = Result<SettingVerdict, RpcError>> + Send {
        let _ = check;
        async { Ok(SettingVerdict::ok()) }
    }

    /// The user changed a setting; `changed.values` holds every setting's current value.
    fn settings_changed(&self, changed: SettingsChanged) {
        let _ = changed;
    }

    /// The user pressed "Retry now" on one of the plugin's blockers.
    fn retry(&self) {}

    /// `provides = ["catalog:<name>"]`: the named catalog's entries.
    fn catalog(&self, name: &str) -> Result<Catalog, RpcError> {
        Err(RpcError::method_not_found(&format!("{CATALOG_GET} {name}")))
    }

    /// `provides = ["context"]`: hidden sections for the next prompt.
    fn context(&self, request: ContextRequest) -> impl Future<Output = Result<ContextSections, RpcError>> + Send {
        let _ = request;
        async { Ok(ContextSections::default()) }
    }

    /// `provides = ["sandbox"]`: the argv to spawn instead (unchanged by default).
    fn confine(&self, request: ConfineRequest) -> impl Future<Output = Result<Confined, RpcError>> + Send {
        async move { Ok(Confined { argv: request.argv }) }
    }

    /// An event the manifest `observes`. Events come one at a time, in order; the next waits
    /// until this returns, so a slow one only delays (and can make the host drop) the plugin's
    /// own events.
    fn observe(&self, event: Observed) -> impl Future<Output = ()> + Send {
        let _ = event;
        async {}
    }

    /// `provides = ["session-store"]`: every saved thread, newest first.
    fn store_list(&self) -> impl Future<Output = Result<StoredThreads, RpcError>> + Send {
        async { Err(RpcError::method_not_found(STORE_LIST)) }
    }

    /// `provides = ["session-store"]`: a thread's summary and events.
    fn store_load(&self, thread: ThreadRef) -> impl Future<Output = Result<StoredThread, RpcError>> + Send {
        let _ = thread;
        async { Err(RpcError::method_not_found(STORE_LOAD)) }
    }

    /// `provides = ["session-store"]`: append events to a thread and replace its summary.
    fn store_write(&self, write: StoreWrite) -> impl Future<Output = Result<(), RpcError>> + Send {
        let _ = write;
        async { Err(RpcError::method_not_found(STORE_WRITE)) }
    }

    /// `provides = ["session-store"]`: delete a thread and its agent's files.
    fn store_delete(&self, thread: ThreadRef) -> impl Future<Output = Result<(), RpcError>> + Send {
        let _ = thread;
        async { Err(RpcError::method_not_found(STORE_DELETE)) }
    }

    /// `provides = ["session-store"]`: the folder the thread's attached images are kept in.
    fn store_attachments_dir(&self, thread: ThreadRef) -> impl Future<Output = Result<AttachmentsDir, RpcError>> + Send {
        let _ = thread;
        async { Err(RpcError::method_not_found(STORE_ATTACHMENTS_DIR)) }
    }

    /// `provides = ["session-title"]`: a title for the thread that starts with this message.
    fn title(&self, request: TitleRequest) -> impl Future<Output = Result<Title, RpcError>> + Send {
        let _ = request;
        async { Err(RpcError::method_not_found(TITLE_GENERATE)) }
    }

    /// `provides = ["share"]`: put the thread online behind a link (or update what its link
    /// shows), or say what the user must fix first.
    fn share_publish(&self, request: SharePublish) -> impl Future<Output = Result<SharePublished, RpcError>> + Send {
        let _ = request;
        async { Err(RpcError::method_not_found(SHARE_PUBLISH)) }
    }

    /// `provides = ["share"]`: every shared thread's link.
    fn share_list(&self) -> impl Future<Output = Result<ShareList, RpcError>> + Send {
        async { Err(RpcError::method_not_found(SHARE_LIST)) }
    }

    /// `provides = ["share"]`: take a thread's link down (done if it isn't shared).
    fn share_unpublish(&self, thread: ThreadRef) -> impl Future<Output = Result<(), RpcError>> + Send {
        let _ = thread;
        async { Err(RpcError::method_not_found(SHARE_UNPUBLISH)) }
    }

    /// `observes = ["trace"]` (with `read:trace`): a batch of what went to and came from the
    /// model. Batches come one at a time, in order, and none is dropped.
    fn trace_record(&self, record: TraceRecord) -> impl Future<Output = Result<(), RpcError>> + Send {
        let _ = record;
        async { Ok(()) }
    }

    /// `provides = ["trajectory"]`: a page of a thread's trajectory.
    fn trajectory_read(&self, read: TrajectoryRead) -> impl Future<Output = Result<TrajectoryPage, RpcError>> + Send {
        let _ = read;
        async { Err(RpcError::method_not_found(TRAJECTORY_READ)) }
    }

    /// `provides = ["trajectory"]`: everything the inspector shows for a row or a request.
    fn trajectory_detail(&self, request: TrajectoryDetailRequest) -> impl Future<Output = Result<TrajectoryDetail, RpcError>> + Send {
        let _ = request;
        async { Err(RpcError::method_not_found(TRAJECTORY_DETAIL)) }
    }

    /// `provides = ["trajectory"]`: a thread's totals.
    fn trajectory_stats(&self, thread: ThreadRef) -> impl Future<Output = Result<TrajectoryStats, RpcError>> + Send {
        let _ = thread;
        async { Err(RpcError::method_not_found(TRAJECTORY_STATS)) }
    }

    /// `provides = ["terminal"]`: start a shell.
    fn terminal_open(&self, open: TerminalOpen) -> impl Future<Output = Result<TerminalOpened, RpcError>> + Send {
        let _ = open;
        async { Err(RpcError::method_not_found(TERMINAL_OPEN)) }
    }

    /// `provides = ["terminal"]`: keys or a paste for a terminal. Called in order, on the
    /// connection's reader: return quickly (hand the bytes to a writer).
    fn terminal_input(&self, input: TerminalInput) {
        let _ = input;
    }

    /// `provides = ["terminal"]`: the terminal's view changed size.
    fn terminal_resize(&self, resize: TerminalResize) {
        let _ = resize;
    }

    /// `provides = ["terminal"]`: the output kept so far, to draw a terminal from scratch.
    fn terminal_attach(&self, terminal: TerminalRef) -> impl Future<Output = Result<TerminalReplay, RpcError>> + Send {
        let _ = terminal;
        async { Err(RpcError::method_not_found(TERMINAL_ATTACH)) }
    }

    /// `provides = ["terminal"]`: the terminals it runs.
    fn terminal_list(&self) -> impl Future<Output = Result<TerminalList, RpcError>> + Send {
        async { Err(RpcError::method_not_found(TERMINAL_LIST)) }
    }

    /// `provides = ["terminal"]`: stop a terminal's shell and everything it started.
    fn terminal_close(&self, terminal: TerminalRef) -> impl Future<Output = Result<(), RpcError>> + Send {
        let _ = terminal;
        async { Err(RpcError::method_not_found(TERMINAL_CLOSE)) }
    }

    /// Hook `tools/pre-execute`: a verdict on the pending tool call.
    fn pre_execute(&self, call: HookCall) -> impl Future<Output = Result<HookDecision, RpcError>> + Send {
        let _ = call;
        async { Ok(HookDecision::next()) }
    }
}

/// The plugin's handle on the host.
#[derive(Clone)]
pub struct Host {
    peer: Peer,
}

impl Host {
    /// Tell the host a catalog's entries changed; it fetches them again.
    pub fn catalog_changed(&self, name: &str) {
        self.peer.notify(CATALOG_CHANGED, CatalogName { name: name.to_string() });
    }

    /// Tell the host the plugin's hooks can decide again (after answering `unavailable`); it
    /// runs the calls it held through the chain again.
    pub fn hooks_ready(&self) {
        self.peer.notify(HOOKS_READY, serde_json::json!({}));
    }

    /// `provides = ["trajectory"]`: tell the host a thread's trajectory changed (the app's
    /// Trajectory tab reads it again).
    pub fn trajectory_changed(&self, thread_id: &str, version: u64) {
        self.peer.notify(TRAJECTORY_CHANGED, TrajectoryChanged { thread_id: thread_id.to_string(), version });
    }

    /// `provides = ["terminal"]`: a terminal's output, numbered from 1 in order.
    pub fn terminal_output(&self, terminal_id: &str, seq: u64, data: Vec<u8>) {
        self.peer.notify(TERMINAL_OUTPUT, TerminalOutput { terminal_id: terminal_id.to_string(), seq, data: Bytes(data) });
    }

    /// `provides = ["terminal"]`: the program in front of a terminal changed.
    pub fn terminal_title(&self, terminal_id: &str, title: &str) {
        self.peer.notify(TERMINAL_TITLE, TerminalTitle { terminal_id: terminal_id.to_string(), title: title.to_string() });
    }

    /// `provides = ["terminal"]`: a terminal's shell ended.
    pub fn terminal_exited(&self, terminal_id: &str, exit_code: Option<i32>) {
        self.peer.notify(TERMINAL_EXITED, TerminalExited { terminal_id: terminal_id.to_string(), exit_code });
    }

    /// Call a host service (one the manifest lists in `uses`; others fail with
    /// [`RpcError::NOT_PERMITTED`]).
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.peer.request(method, params, None).await
    }
}

/// Serve `plugin` on `reader`/`writer` until `reader` closes.
pub async fn serve<P, R, W>(plugin: P, reader: R, writer: W)
where
    P: Plugin,
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let plugin = Arc::new(plugin);
    let host: Arc<OnceLock<Host>> = Arc::new(OnceLock::new());
    let on_request: rpc::RequestHandler = {
        let (plugin, host) = (plugin.clone(), host.clone());
        Arc::new(move |method: String, params: Value| {
            let (plugin, host) = (plugin.clone(), host.clone());
            Box::pin(async move { handle(&*plugin, &host, &method, params).await })
        })
    };
    let on_notification: rpc::NotificationHandler = {
        let plugin = plugin.clone();
        Arc::new(move |method: String, params: Value| match method.as_str() {
            SETTINGS_CHANGED => match rpc::params::<SettingsChanged>(params) {
                Ok(changed) => plugin.settings_changed(changed),
                Err(e) => eprintln!("space-plugin: bad {SETTINGS_CHANGED}: {e}"),
            },
            PLUGIN_RETRY => plugin.retry(),
            TERMINAL_INPUT => match rpc::params::<TerminalInput>(params) {
                Ok(input) => plugin.terminal_input(input),
                Err(e) => eprintln!("space-plugin: bad {TERMINAL_INPUT}: {e}"),
            },
            TERMINAL_RESIZE => match rpc::params::<TerminalResize>(params) {
                Ok(resize) => plugin.terminal_resize(resize),
                Err(e) => eprintln!("space-plugin: bad {TERMINAL_RESIZE}: {e}"),
            },
            _ => {}
        })
    };
    let (peer, done) = rpc::Peer::spawn(reader, writer, on_request, on_notification);
    let _ = host.set(Host { peer });
    let _ = done.await;
}

async fn handle<P: Plugin>(plugin: &P, host: &OnceLock<Host>, method: &str, params: Value) -> Result<Value, RpcError> {
    match method {
        INITIALIZE => {
            let init: Initialize = rpc::params(params)?;
            let host = host.get().cloned().ok_or_else(|| RpcError::internal("not connected"))?;
            let initialized = plugin.initialize(init, host).await?;
            rpc::result(Initialized { protocol_version: Some(PROTOCOL_VERSION), ..initialized })
        }
        SETTINGS_SCHEMA => rpc::result(plugin.settings_schema()),
        SETTINGS_VALIDATE => rpc::result(plugin.validate_setting(rpc::params(params)?).await?),
        CATALOG_GET => rpc::result(plugin.catalog(&rpc::params::<CatalogName>(params)?.name)?),
        CONTEXT_GET => rpc::result(plugin.context(rpc::params(params)?).await?),
        SANDBOX_CONFINE => rpc::result(plugin.confine(rpc::params(params)?).await?),
        HOOK_PRE_EXECUTE => rpc::result(plugin.pre_execute(rpc::params(params)?).await?),
        STORE_LIST => rpc::result(plugin.store_list().await?),
        STORE_LOAD => rpc::result(plugin.store_load(rpc::params(params)?).await?),
        STORE_WRITE => rpc::result(plugin.store_write(rpc::params(params)?).await?),
        STORE_DELETE => rpc::result(plugin.store_delete(rpc::params(params)?).await?),
        STORE_ATTACHMENTS_DIR => rpc::result(plugin.store_attachments_dir(rpc::params(params)?).await?),
        TITLE_GENERATE => rpc::result(plugin.title(rpc::params(params)?).await?),
        SHARE_PUBLISH => rpc::result(plugin.share_publish(rpc::params(params)?).await?),
        SHARE_LIST => rpc::result(plugin.share_list().await?),
        SHARE_UNPUBLISH => rpc::result(plugin.share_unpublish(rpc::params(params)?).await?),
        TRACE_RECORD => rpc::result(plugin.trace_record(rpc::params(params)?).await?),
        TRAJECTORY_READ => rpc::result(plugin.trajectory_read(rpc::params(params)?).await?),
        TRAJECTORY_DETAIL => rpc::result(plugin.trajectory_detail(rpc::params(params)?).await?),
        TRAJECTORY_STATS => rpc::result(plugin.trajectory_stats(rpc::params(params)?).await?),
        TERMINAL_OPEN => rpc::result(plugin.terminal_open(rpc::params(params)?).await?),
        TERMINAL_ATTACH => rpc::result(plugin.terminal_attach(rpc::params(params)?).await?),
        TERMINAL_LIST => rpc::result(plugin.terminal_list().await?),
        TERMINAL_CLOSE => rpc::result(plugin.terminal_close(rpc::params(params)?).await?),
        EVENTS_OBSERVE => {
            plugin.observe(rpc::params(params)?).await;
            rpc::result(())
        }
        _ => Err(RpcError::method_not_found(method)),
    }
}

/// Serve `plugin` on stdin/stdout until the host closes stdin, then exit.
pub fn run<P: Plugin>(plugin: P) {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");
    runtime.block_on(serve(plugin, tokio::io::stdin(), tokio::io::stdout()));
}

/// Test helpers: run a plugin in-process and talk to it as the host would.
pub mod testing {
    use super::*;

    /// Serve `plugin` over an in-memory pipe; returns the host's end. `notifications` gets every
    /// notification the plugin sends.
    pub fn connect<P: Plugin>(plugin: P, notifications: rpc::NotificationHandler) -> Peer {
        let (host_side, plugin_side) = tokio::io::duplex(1 << 20);
        let (pr, pw) = tokio::io::split(plugin_side);
        tokio::spawn(serve(plugin, pr, pw));
        let (hr, hw) = tokio::io::split(host_side);
        let no_requests: rpc::RequestHandler =
            Arc::new(|m: String, _| Box::pin(async move { Err(RpcError::method_not_found(&m)) }));
        rpc::Peer::spawn(hr, hw, no_requests, notifications).0
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Demo {
        settings: Mutex<SettingValues>,
        host: OnceLock<Host>,
    }

    impl Plugin for Demo {
        async fn initialize(&self, init: Initialize, host: Host) -> Result<Initialized, RpcError> {
            *self.settings.lock().unwrap() = init.settings;
            let _ = self.host.set(host);
            Ok(Initialized { name: Some("demo".into()), ..Default::default() })
        }
        fn settings_changed(&self, changed: SettingsChanged) {
            *self.settings.lock().unwrap() = changed.values;
            if let Some(h) = self.host.get() {
                h.catalog_changed("modes");
            }
        }
        fn catalog(&self, name: &str) -> Result<Catalog, RpcError> {
            let ready = self.settings.lock().unwrap().contains_key("key");
            Ok(Catalog { entries: vec![CatalogEntry { id: name.into(), name: "M".into(), ready, ..Default::default() }] })
        }
        async fn pre_execute(&self, call: HookCall) -> Result<HookDecision, RpcError> {
            Ok(if call.call.tool == "rm" { HookDecision::deny("no") } else { HookDecision::next() })
        }
    }

    #[tokio::test]
    async fn serves_the_protocol() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        let host = testing::connect(Demo::default(), Arc::new(move |m, p| s.lock().unwrap().push((m, p))));
        let init: Initialized =
            host.call(INITIALIZE, &Initialize { protocol_version: PROTOCOL_VERSION, ..Default::default() }, None).await.unwrap();
        assert_eq!(init.name.as_deref(), Some("demo"));
        assert_eq!(init.protocol_version, Some(PROTOCOL_VERSION));
        let cat: Catalog = host.call(CATALOG_GET, &CatalogName { name: "modes".into() }, None).await.unwrap();
        assert!(!cat.entries[0].ready);

        host.notify(SETTINGS_CHANGED, SettingsChanged { values: [("key".into(), "v".into())].into(), ..Default::default() });
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        assert_eq!(seen.lock().unwrap()[0].0, CATALOG_CHANGED);
        let cat: Catalog = host.call(CATALOG_GET, &CatalogName { name: "modes".into() }, None).await.unwrap();
        assert!(cat.entries[0].ready);

        let call = |tool: &str| HookCall {
            call: ToolCallFacts { tool: tool.into(), ..Default::default() },
            ..Default::default()
        };
        let d: HookDecision = host.call(HOOK_PRE_EXECUTE, &call("rm"), None).await.unwrap();
        assert_eq!(d.decision, HookVerdict::Deny);
        let d: HookDecision = host.call(HOOK_PRE_EXECUTE, &call("ls"), None).await.unwrap();
        assert_eq!(d.decision, HookVerdict::Next);
        // Defaults: confine passes the argv through; unknown methods fail.
        let c: Confined = host
            .call(SANDBOX_CONFINE, &ConfineRequest { argv: vec!["ls".into()], ..Default::default() }, None)
            .await
            .unwrap();
        assert_eq!(c.argv, ["ls"]);
        assert_eq!(host.request("nope", Value::Null, None).await.unwrap_err().code, RpcError::METHOD_NOT_FOUND);
        // Settings are accepted by default.
        let v: SettingVerdict = host
            .call(SETTINGS_VALIDATE, &SettingCheck { key: "key".into(), value: "v".into() }, None)
            .await
            .unwrap();
        assert_eq!(v, SettingVerdict::ok());
    }
}
