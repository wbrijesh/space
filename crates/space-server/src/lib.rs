//! The Space server: the host ([`space_core::Host`]) with its agents, sessions and saved threads,
//! serving the app over [`space_core::remote`]. It outlives the app: quitting the app leaves its
//! agents working and its threads being saved, and the next app picks everything up.
//!
//! [`Server`] keeps what the app's calls made (agents by plugin, sessions by id) so a later app
//! can find them, and passes each app the host's events: a thread's session events only once that
//! app opened the thread, so it reads the thread whole and then follows it, every event once.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use futures::FutureExt as _;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use space_core::remote::{self, AgentInfo, FolderThread, HostState, LiveSession, OpenRequest, Queued, ServerStatus, TerminalData, ThreadStatus, Welcome};
use space_core::{AgentHandle, EventReceiver, Host, HostEvent, Session};
use space_plugin::rpc::{self, Peer, RpcError};
use tokio::io::{AsyncRead, AsyncWrite};

#[cfg(target_os = "macos")]
pub mod awake;
pub mod keeper_host;
pub mod mobile;
mod search;
pub mod updates;
#[cfg(target_os = "macos")]
pub mod menubar;

/// How long a quitting server waits for its last writes.
pub const FLUSH_TIMEOUT: Duration = Duration::from_secs(3);
/// How long `space` waits for Space to take what it asked to open (opening Space first, when
/// it isn't).
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(30);

/// The host and what apps made on it.
pub struct Server {
    host: Host,
    agents: Mutex<HashMap<String, AgentHandle>>,
    sessions: Mutex<HashMap<String, Entry>>,
    conns: Mutex<Vec<Arc<Conn>>>,
    /// Where open sessions are written, for the next server to take over (keeper mode).
    sessions_file: Option<PathBuf>,
    /// What `server.quit` does (stop the keeper and everything with it); `None`: nothing.
    on_quit: Option<Box<dyn Fn() + Send + Sync>>,
    pid: u32,
    /// Where the app's plugin choices are kept, so a server started without an app (after a
    /// crash or an update) starts the same plugins.
    config_file: Option<PathBuf>,
    config: Mutex<SavedConfig>,
    /// A new build on its way or ready ([`updates`]).
    update: Mutex<Option<remote::Update>>,
    /// Messages waiting for each session's turn to end.
    queues: Mutex<HashMap<String, Vec<Queued>>>,
    /// What `server.apply_update` (and a phone's `applyUpdate`) does.
    on_apply: OnceLock<Box<dyn Fn(Apply) + Send + Sync>>,
    /// Space on your phone (a server that keeps a Space folder).
    pub(crate) mobile: OnceLock<Arc<mobile::Hub>>,
    /// One agent start at a time (an app's and a phone's at once would make two).
    agent_start: tokio::sync::Mutex<()>,
    started: Instant,
    /// What the `space` command asked to open, waiting for an app to take it, each with who to
    /// tell once one has.
    opens: Mutex<Vec<(OpenRequest, tokio::sync::oneshot::Sender<()>)>>,
    /// Saved threads' text, for searching them.
    search: search::Index,
}

/// The plugin choices an app last gave ([`Server::config_file`]).
#[derive(Debug, Clone, Default, Serialize, serde::Deserialize)]
pub struct SavedConfig {
    pub disabled: Vec<String>,
    pub text_settings: std::collections::BTreeMap<String, space_protocol::service::SettingValues>,
    /// What a new thread's session is switched to (Settings' default model and effort), for
    /// threads started without the app (on a phone).
    #[serde(default)]
    pub thread_defaults: Option<space_protocol::ConfigureSession>,
    /// Stay Awake is on (the menu bar item's switch).
    #[serde(default, alias = "keep_awake")]
    pub stay_awake: bool,
    /// Even With Lid Closed is on (it applies while Stay Awake is).
    #[serde(default)]
    pub lid_closed: bool,
}

struct Entry {
    session: Session,
    plugin_id: String,
    thread_id: Option<String>,
    cwd: PathBuf,
}

/// One connected app.
struct Conn {
    peer: OnceLock<Peer>,
    /// Threads whose session events this app gets.
    opened: Mutex<HashSet<String>>,
    /// Threads being opened: their events start with the host's marker.
    opening: Mutex<HashSet<String>>,
    last_state: Mutex<Option<HostState>>,
    /// The app's build, as it said hello.
    version: Mutex<Option<String>>,
    /// The session this app is frontmost on.
    watching: Mutex<Option<String>>,
    /// Said hello: an app. Without it, the `space` command: no events, state or notices.
    hello: AtomicBool,
    /// The app has listed its threads and takes what `space` opens ([`remote::APP_TAKE_OPENS`]).
    takes_opens: AtomicBool,
}

impl Conn {
    fn notify(&self, method: &str, params: impl Serialize) {
        if let Some(peer) = self.peer.get() {
            peer.notify(method, params);
        }
    }

    fn wants(&self, thread: Option<&str>) -> bool {
        thread.is_none_or(|t| self.opened.lock().unwrap().contains(t))
    }
}

/// A session as written for the next server ([`Server::sessions_file`]).
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct SavedSession {
    pub session_id: String,
    pub plugin_id: String,
    pub thread_id: Option<String>,
    pub cwd: PathBuf,
    pub mode: String,
    #[serde(default)]
    pub queued: Vec<Queued>,
}

/// Switching to the new build, as asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Apply {
    /// An Agent update: once no thread is working (while waiting, `false` restarts at once).
    pub when_idle: bool,
    /// A phone asked: the new server has to be reachable from a phone again, or Space goes back.
    pub from_phone: bool,
}

/// How a server is set up.
#[derive(Default)]
pub struct Options {
    /// Write open sessions here (and read them back when taking over).
    pub sessions_file: Option<PathBuf>,
    pub on_quit: Option<Box<dyn Fn() + Send + Sync>>,
    /// This server's process id to report (0: it runs inside the app).
    pub pid: u32,
    /// Keep the app's plugin choices here ([`Server::apply_saved_config`]).
    pub config_file: Option<PathBuf>,
}

impl Server {
    /// Serve `host`, whose events arrive on `events`. Must be called inside a tokio runtime.
    pub fn start(host: Host, events: EventReceiver, options: Options) -> Arc<Server> {
        let server = Arc::new(Server {
            host: host.clone(),
            agents: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            conns: Mutex::new(Vec::new()),
            sessions_file: options.sessions_file,
            on_quit: options.on_quit,
            pid: options.pid,
            config: Mutex::new(options.config_file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()),
            config_file: options.config_file,
            update: Mutex::new(None),
            on_apply: OnceLock::new(),
            queues: Mutex::new(HashMap::new()),
            mobile: OnceLock::new(),
            agent_start: tokio::sync::Mutex::new(()),
            started: Instant::now(),
            opens: Mutex::new(Vec::new()),
            search: search::Index::default(),
        });
        if let Some(dir) = host.space_dir() {
            let _ = server.mobile.set(mobile::Hub::start(&server, dir));
        }
        {
            let weak = Arc::downgrade(&server);
            host.set_terminal_sink(Arc::new(move |id, seq, data| {
                if let Some(server) = weak.upgrade() {
                    let out = TerminalData { id: id.to_string(), seq, data: space_protocol::terminal::Bytes(data.to_vec()) };
                    for conn in server.conns() {
                        conn.notify(remote::TERMINAL_DATA, &out);
                    }
                }
                // The app decides whether to draw again.
                false
            }));
        }
        tokio::spawn(server.clone().pump(events));
        server
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Space on your phone, for a server that keeps a Space folder.
    pub fn mobile(&self) -> Option<&Arc<mobile::Hub>> {
        self.mobile.get()
    }

    /// Give the host the plugin choices the last app made, and start the service plugins.
    pub async fn apply_saved_config(&self) {
        let config = self.config.lock().unwrap().clone();
        self.host.set_disabled(config.disabled.iter().cloned());
        for (id, values) in config.text_settings {
            self.host.set_text_settings(&id, values);
        }
        self.host.start_services().await;
    }

    /// Stay Awake, as last set.
    pub fn stay_awake(&self) -> bool {
        self.config.lock().unwrap().stay_awake
    }

    pub fn set_stay_awake(&self, on: bool) {
        self.save_config(|c| c.stay_awake = on);
    }

    /// Even With Lid Closed, as last set (it applies while Stay Awake is on).
    pub fn lid_closed(&self) -> bool {
        self.config.lock().unwrap().lid_closed
    }

    pub fn set_lid_closed(&self, on: bool) {
        self.save_config(|c| c.lid_closed = on);
    }

    fn save_config(&self, change: impl FnOnce(&mut SavedConfig)) {
        let mut config = self.config.lock().unwrap();
        change(&mut config);
        let Some(file) = &self.config_file else { return };
        let tmp = file.with_extension("tmp");
        let written = serde_json::to_vec_pretty(&*config).map_err(anyhow::Error::from).and_then(|b| Ok(std::fs::write(&tmp, b)?)).and_then(|()| Ok(std::fs::rename(&tmp, file)?));
        if let Err(e) = written {
            tracing::warn!("keeping the plugin choices: {e:#}");
        }
    }

    /// Take over what an earlier server left running: the agents its keeper holds, and the
    /// sessions it wrote down. Their running turns end as they would have.
    pub async fn adopt(&self, pipes: Vec<space_keeper::AgentPipe>) {
        let saved: Vec<SavedSession> = self
            .sessions_file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).map_err(|e| tracing::warn!("reading the open sessions: {e}")).ok())
            .unwrap_or_default();
        // Known before the agents speak: a turn that ended meanwhile is saved with its thread.
        for s in &saved {
            self.host.expect_session(&s.session_id, &s.plugin_id, s.cwd.clone(), s.thread_id.as_deref());
        }
        for pipe in pipes {
            let name = pipe.name.clone();
            match self.host.adopt_agent(pipe).await {
                Ok(agent) => {
                    let plugin_id = agent.plugin_id().to_string();
                    let mut agents = self.agents.lock().unwrap();
                    if let Some(older) = agents.insert(plugin_id.clone(), agent) {
                        // Two of one agent: keep the later one.
                        older.stop();
                    }
                    tracing::info!("took over `{name}`");
                }
                Err(e) => tracing::warn!("couldn't take over `{name}`: {e:#}"),
            }
        }
        let agents = self.agents.lock().unwrap().clone();
        for s in saved {
            let Some(agent) = agents.get(&s.plugin_id) else { continue };
            let session = agent.adopt_session(&s.session_id, &s.cwd, s.thread_id.as_deref());
            session.set_permission_mode(s.mode.clone());
            if !s.queued.is_empty() {
                self.queues.lock().unwrap().insert(s.session_id.clone(), s.queued.clone());
            }
            let entry = Entry { session, plugin_id: s.plugin_id, thread_id: s.thread_id, cwd: s.cwd };
            self.sessions.lock().unwrap().insert(s.session_id, entry);
        }
        self.write_sessions();
    }

    /// Serve one app on `reader`/`writer` until it disconnects.
    pub async fn serve<R, W>(self: Arc<Self>, reader: R, writer: W)
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let conn = Arc::new(Conn {
            peer: OnceLock::new(),
            opened: Mutex::new(HashSet::new()),
            opening: Mutex::new(HashSet::new()),
            last_state: Mutex::new(None),
            version: Mutex::new(None),
            watching: Mutex::new(None),
            hello: AtomicBool::new(false),
            takes_opens: AtomicBool::new(false),
        });
        let handler: rpc::RequestHandler = {
            let (server, conn) = (self.clone(), conn.clone());
            Arc::new(move |method, params| {
                let (server, conn) = (server.clone(), conn.clone());
                async move {
                    let result = server.handle(&conn, &method, params).await;
                    if method != "server.hello" && conn.hello.load(Ordering::SeqCst) {
                        server.push_state(&conn);
                    }
                    result
                }
                .boxed()
            })
        };
        let notes: rpc::NotificationHandler = {
            let (server, conn) = (self.clone(), conn.clone());
            Arc::new(move |method, params| {
                server.handle_note(&conn, &method, params);
                if conn.hello.load(Ordering::SeqCst) {
                    server.push_state(&conn);
                }
            })
        };
        let (peer, task) = Peer::spawn(reader, writer, handler, notes);
        let _ = conn.peer.set(peer);
        self.conns.lock().unwrap().push(conn.clone());
        let _ = task.await;
        self.conns.lock().unwrap().retain(|c| !Arc::ptr_eq(c, &conn));
        if conn.hello.load(Ordering::SeqCst) {
            self.update_watching();
            tracing::info!("an app disconnected");
        }
    }

    /// Accept apps on `socket` until `stop` resolves.
    pub async fn listen(self: Arc<Self>, socket: &Path) -> Result<()> {
        if socket.exists() {
            if tokio::net::UnixStream::connect(socket).await.is_ok() {
                anyhow::bail!("a server is already running on {}", socket.display());
            }
            std::fs::remove_file(socket)?;
        }
        let listener = tokio::net::UnixListener::bind(socket).with_context(|| format!("binding {}", socket.display()))?;
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;
        loop {
            let (stream, _) = listener.accept().await?;
            let (read, write) = stream.into_split();
            tokio::spawn(self.clone().serve(read, write));
        }
    }

    /// The connected apps (not the `space` command's connections).
    fn conns(&self) -> Vec<Arc<Conn>> {
        self.conns.lock().unwrap().iter().filter(|c| c.hello.load(Ordering::SeqCst)).cloned().collect()
    }

    async fn pump(self: Arc<Self>, mut events: EventReceiver) {
        while let Some(event) = events.recv().await {
            let conns = self.conns();
            match &event {
                HostEvent::ThreadOpened { thread_id } => {
                    for conn in &conns {
                        if conn.opening.lock().unwrap().remove(thread_id) {
                            conn.opened.lock().unwrap().insert(thread_id.clone());
                        }
                    }
                    if let Some(hub) = self.mobile.get() {
                        hub.thread_opened(thread_id);
                    }
                    continue;
                }
                HostEvent::Session { session_id, event: inner } => {
                    // A turn that ended normally: the next waiting message goes.
                    if let space_core::SessionEvent::TurnEnded { stop_reason, .. } = inner
                        && stop_reason != "cancelled"
                        && stop_reason != "error"
                    {
                        self.send_next(session_id);
                    }
                    let thread = self.host.session_thread(session_id);
                    if let Some(t) = thread.as_deref() {
                        self.search.event(t, inner);
                    }
                    for conn in conns.iter().filter(|c| c.wants(thread.as_deref())) {
                        conn.notify(remote::EVENT, &event);
                    }
                    if let Some(hub) = self.mobile.get() {
                        hub.session_event(session_id, thread.as_deref(), inner);
                    }
                    continue;
                }
                _ => {}
            }
            for conn in &conns {
                conn.notify(remote::EVENT, &event);
            }
            if matches!(event, HostEvent::PluginStatus { .. } | HostEvent::Catalog { .. } | HostEvent::PluginSettings { .. }) {
                for conn in &conns {
                    self.push_state(conn);
                }
            }
        }
    }

    /// Quit Server: tell the apps, finish writing, then stop the keeper and everything with it.
    pub async fn quit(&self) {
        end_shells(self.host.space_dir());
        for conn in self.conns() {
            conn.notify(remote::QUITTING, ());
        }
        self.host.flush_saves(FLUSH_TIMEOUT).await;
        match &self.on_quit {
            Some(quit) => quit(),
            None => self.host.shutdown(),
        }
    }

    /// Show an update (or none) to the apps.
    pub fn set_update(&self, update: Option<remote::Update>) {
        *self.update.lock().unwrap() = update;
        for conn in self.conns() {
            self.push_state(&conn);
        }
        if let Some(hub) = self.mobile.get() {
            hub.update_changed();
        }
    }

    /// The new build, as the apps are shown it.
    pub fn update(&self) -> Option<remote::Update> {
        self.update.lock().unwrap().clone()
    }

    /// What `server.apply_update` does.
    pub fn on_apply(&self, apply: impl Fn(Apply) + Send + Sync + 'static) {
        let _ = self.on_apply.set(Box::new(apply));
    }

    /// Switch to the new build (an app's update notice, or a phone).
    pub fn apply_update(&self, apply: Apply) {
        if let Some(f) = self.on_apply.get() {
            f(apply);
        }
    }

    /// How many apps are connected.
    pub fn app_count(&self) -> usize {
        self.conns().len()
    }

    /// The builds of the connected apps.
    pub fn app_versions(&self) -> Vec<String> {
        self.conns().iter().filter_map(|c| c.version.lock().unwrap().clone()).collect()
    }

    /// Tell every app to start again from `exe` (an update).
    pub fn relaunch_apps(&self, exe: &Path) {
        for conn in self.conns() {
            conn.notify(remote::RELAUNCH, exe);
        }
    }

    /// Stop every agent (an update replaces them); their sessions end.
    pub fn stop_agents(&self) {
        for (_, agent) in self.agents.lock().unwrap().drain() {
            agent.stop();
        }
        self.sessions.lock().unwrap().clear();
        self.write_sessions();
    }

    /// How many sessions have a turn running.
    pub fn working(&self) -> usize {
        self.live_sessions().iter().filter(|s| s.running).count()
    }

    /// What quitting would stop ("2 threads working and 3 terminals"); `None`: nothing.
    pub async fn stops(&self) -> Option<String> {
        let working = self.working();
        let terminals = self.host.terminal_list().await.map(|t| t.len()).unwrap_or(0);
        let threads = plural(working, "thread", "threads");
        let terms = plural(terminals, "terminal", "terminals");
        match (working, terminals) {
            (0, 0) => None,
            (_, 0) => Some(format!("{threads} working")),
            (0, _) => Some(terms),
            _ => Some(format!("{threads} working and {terms}")),
        }
    }

    // ----- the `space` command ----------------------------------------------------------------

    /// Show `request` in Space: in the app that takes what `space` opens, at once; else once one
    /// does (Space is opened if no app is). Errors if none takes it within [`OPEN_TIMEOUT`].
    async fn open(&self, request: OpenRequest) -> Result<()> {
        let apps = self.conns();
        if let Some(app) = apps.iter().rev().find(|c| c.takes_opens.load(Ordering::SeqCst)) {
            app.notify(remote::APP_OPEN, &request);
            return Ok(());
        }
        let (done, taken) = tokio::sync::oneshot::channel();
        self.opens.lock().unwrap().push((request, done));
        // An app that's starting takes it once it has listed its threads.
        if apps.is_empty() {
            match self.host.space_dir() {
                Some(dir) => open_app(dir),
                None => anyhow::bail!("Space isn't open, and this server can't open it"),
            }
        }
        match tokio::time::timeout(OPEN_TIMEOUT, taken).await {
            Ok(Ok(())) => Ok(()),
            _ => {
                // Not taken: it isn't left to surprise you later.
                self.opens.lock().unwrap().retain(|(_, done)| !done.is_closed());
                anyhow::bail!("Space didn't open it (an older build of Space doesn't take requests from `space`: relaunch it)")
            }
        }
    }

    /// The saved threads working in folder `dir`: the inbox's by when you last used them, then
    /// the done ones.
    async fn folder_threads(&self, dir: &Path) -> Result<Vec<FolderThread>> {
        let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let metas = self.host.list_threads().await?;
        let mut threads: Vec<FolderThread> = metas
            .into_iter()
            .filter(|m| m.side_of.is_none() && same_folder(Path::new(&m.project), &dir))
            .map(|m| FolderThread {
                running: self.thread_sessions(&m.id).iter().any(|s| s.is_running()),
                last_used_ms: m.last_sent_ms.unwrap_or(m.created_ms),
                done: m.done_ms.is_some(),
                pinned: m.pinned_ms.is_some(),
                title: m.title,
                id: m.id,
            })
            .collect();
        threads.sort_by_key(|t| (t.done, std::cmp::Reverse(t.last_used_ms)));
        Ok(threads)
    }

    /// What `space status` shows.
    async fn status(&self) -> ServerStatus {
        let build = space_core::build_info::current();
        let titles: HashMap<String, String> = self.host.list_threads().await.unwrap_or_default().into_iter().map(|m| (m.id, m.title)).collect();
        let hub = self.mobile.get();
        let threads = self
            .live_sessions()
            .into_iter()
            .map(|s| {
                let needs_you = hub.is_some_and(|h| h.waiting_in(&s.session_id));
                let title = s.thread_id.as_ref().and_then(|t| titles.get(t)).cloned().unwrap_or_else(|| "New thread".into());
                ThreadStatus { title, dir: s.cwd, running: s.running, needs_you, queued: s.queued.len() }
            })
            .filter(|t| t.running || t.needs_you || t.queued > 0)
            .collect();
        let phones = hub.map(|h| h.state()).filter(|m| m.enabled).map(|m| (m.devices.len(), m.devices.iter().filter(|d| d.connected).count()));
        ServerStatus {
            version: build.version.clone(),
            release: build.is_release(),
            pid: self.pid,
            up_secs: self.started.elapsed().as_secs(),
            app_open: !self.conns().is_empty(),
            threads,
            terminals: self.host.terminal_list().await.map(|t| t.len()).unwrap_or(0),
            update: self.update().map(|u| update_line(&u, build.is_release())),
            phones,
            stops: self.stops().await,
        }
    }

    /// What an app reads without asking.
    pub fn state(&self) -> HostState {
        let host = &self.host;
        let plugins = host.plugins();
        let mut state = HostState {
            update: self.update.lock().unwrap().clone(),
            has_session_store: host.has_session_store(),
            has_terminal: host.has_terminal(),
            has_trajectory: host.has_trajectory(),
            has_share: host.has_share(),
            terminal_plugin: host.terminal_plugin(),
            project_dir: host.project_dir().to_path_buf(),
            mobile: self.mobile.get().map(|m| m.state()).unwrap_or_default(),
            ..Default::default()
        };
        for p in &plugins {
            let id = p.id().to_string();
            if let Some(status) = host.status(&id) {
                state.statuses.insert(id.clone(), status);
            }
            if host.is_disabled(&id) {
                state.disabled.push(id.clone());
            }
            state.approvals.insert(id.clone(), host.approval(&id));
            let settings = host.plugin_settings(&id);
            if !settings.is_empty() {
                state.plugin_settings.insert(id.clone(), settings);
            }
            for name in p.manifest.provides.iter().filter_map(|c| c.strip_prefix("catalog:")) {
                state.catalogs.insert(name.to_string(), host.catalog(name));
            }
        }
        state.plugins = plugins;
        state
    }

    fn push_state(&self, conn: &Conn) {
        let state = self.state();
        let mut last = conn.last_state.lock().unwrap();
        if last.as_ref() != Some(&state) {
            conn.notify(remote::STATE, &state);
            *last = Some(state);
        }
    }

    /// Send session `id`'s oldest waiting message, unless a turn runs there.
    fn send_next(&self, id: &str) {
        let Ok(session) = self.session(id) else { return };
        if session.is_running() {
            return;
        }
        let next = {
            let mut queues = self.queues.lock().unwrap();
            let Some(queue) = queues.get_mut(id).filter(|q| !q.is_empty()) else { return };
            queue.remove(0)
        };
        self.write_sessions();
        self.queue_changed(id);
        tokio::spawn(async move {
            // A failure ends the turn with the error, which the thread shows.
            let _ = session.prompt_with(next.input).await;
        });
    }

    // ----- shared by apps and phones ----------------------------------------------------------

    /// Every app gets the state again (if it changed for it).
    pub(crate) fn push_state_all(&self) {
        for conn in self.conns() {
            self.push_state(&conn);
        }
    }

    /// A new build is ready to switch to.
    pub(crate) fn update_ready(&self) -> bool {
        self.update.lock().unwrap().as_ref().is_some_and(|u| u.stage == remote::UpdateStage::Ready)
    }

    /// Tell the host which sessions someone is looking at: each app's frontmost one, and the
    /// threads open on phones.
    pub(crate) fn update_watching(&self) {
        let mut watched: HashSet<String> = self.conns().iter().filter_map(|c| c.watching.lock().unwrap().clone()).collect();
        if let Some(hub) = self.mobile.get() {
            let threads = hub.watched_threads();
            let sessions = self.sessions.lock().unwrap();
            watched.extend(sessions.iter().filter(|(_, e)| e.thread_id.as_ref().is_some_and(|t| threads.contains(t))).map(|(id, _)| id.clone()));
        }
        self.host.set_watching_all(watched);
    }

    /// Agent `plugin_id` has work: a turn running, a message waiting, a question for you, or a
    /// phone that used it lately.
    fn agent_busy(&self, plugin_id: &str) -> bool {
        let queues = self.queues.lock().unwrap();
        let hub = self.mobile.get();
        let sessions = self.sessions.lock().unwrap();
        hub.is_some_and(|h| h.phone_active())
            || sessions.iter().filter(|(_, e)| e.plugin_id == plugin_id).any(|(id, e)| {
                e.session.is_running() || queues.get(id).is_some_and(|q| !q.is_empty()) || hub.is_some_and(|h| h.waiting_in(id))
            })
    }

    /// Agent `plugin_id`, started if it isn't running.
    async fn running_agent(&self, plugin_id: &str) -> Result<AgentHandle> {
        let _one = self.agent_start.lock().await;
        if let Some(agent) = self.agents.lock().unwrap().get(plugin_id).filter(|a| a.is_running()).cloned() {
            return Ok(agent);
        }
        let agent = self.host.start_agent(plugin_id).await?;
        self.agents.lock().unwrap().insert(plugin_id.to_string(), agent.clone());
        Ok(agent)
    }

    /// The agent threads run on: the first agent plugin that isn't turned off.
    fn agent_plugin(&self) -> Option<String> {
        self.host.plugins().into_iter().find(|p| p.manifest.is_agent() && !self.host.is_disabled(p.id())).map(|p| p.id().to_string())
    }

    /// The saved threads matching `query` (done ones too with `done`), in no order.
    pub(crate) async fn search_threads(&self, query: &str, done: bool) -> anyhow::Result<Vec<space_core::search::ThreadHit>> {
        self.search.search(&self.host, query, done).await
    }

    /// Thread `thread`'s sessions that can take a message now.
    pub(crate) fn thread_sessions(&self, thread: &str) -> Vec<Session> {
        let sessions = self.sessions.lock().unwrap();
        let mut found: Vec<&Entry> = sessions.values().filter(|e| e.thread_id.as_deref() == Some(thread) && e.session.agent().is_running()).collect();
        found.sort_by(|a, b| a.session.id().cmp(b.session.id()));
        found.into_iter().map(|e| e.session.clone()).collect()
    }

    /// Messages waiting in thread `thread`'s sessions, oldest first.
    pub(crate) fn queued_for(&self, thread: &str) -> Vec<Queued> {
        let ids: Vec<String> = self.thread_sessions(thread).iter().map(|s| s.id().to_string()).collect();
        let queues = self.queues.lock().unwrap();
        ids.iter().flat_map(|id| queues.get(id).cloned().unwrap_or_default()).collect()
    }

    /// A message waits for session `id`'s turn to end (it goes now if the turn just ended).
    pub(crate) fn enqueue(&self, id: &str, queued: Queued) {
        self.queues.lock().unwrap().entry(id.to_string()).or_default().push(queued);
        self.write_sessions();
        self.queue_changed(id);
        self.send_next(id);
    }

    pub(crate) fn unqueue(&self, id: &str, message: &str) {
        if let Some(queue) = self.queues.lock().unwrap().get_mut(id) {
            queue.retain(|q| q.id != message);
        }
        self.write_sessions();
        self.queue_changed(id);
    }

    /// Take every message waiting for session `id`.
    pub(crate) fn take_queue(&self, id: &str) -> Vec<Queued> {
        let taken = self.queues.lock().unwrap().remove(id).unwrap_or_default();
        self.write_sessions();
        self.queue_changed(id);
        taken
    }

    /// Session `id`'s queue changed: the apps following its thread and the phones get it.
    fn queue_changed(&self, id: &str) {
        let queued = self.queues.lock().unwrap().get(id).cloned().unwrap_or_default();
        let thread = self.host.session_thread(id);
        for conn in self.conns().iter().filter(|c| c.wants(thread.as_deref())) {
            conn.notify(remote::QUEUE_CHANGED, (id, &queued));
        }
        if let (Some(hub), Some(thread)) = (self.mobile.get(), thread) {
            hub.thread_changed(&thread);
        }
    }

    /// A thread's summary changed on a phone: the apps get it.
    pub(crate) fn tell_apps_meta(&self, meta: &space_protocol::service::ThreadMeta) {
        for conn in self.conns() {
            conn.notify(remote::THREAD_META, meta);
        }
    }

    /// A session for thread `meta` to send a message in: its saved conversation loaded again (or
    /// a new one, with a divider, when that can't be), switched to the model it was on, or for a
    /// thread's first message (`fresh`) to Settings' defaults. The apps following the thread get
    /// it too.
    pub(crate) async fn session_for_thread(&self, meta: &space_protocol::service::ThreadMeta, shown: Option<&space_core::SessionState>, fresh: bool) -> Result<Session> {
        let plugin_id = self.agent_plugin().ok_or_else(|| anyhow!("no agent is installed"))?;
        let agent = self.running_agent(&plugin_id).await?;
        let cwd = PathBuf::from(&meta.project);
        let thread = Some(meta.id.as_str());
        let loaded = match &meta.session_id {
            Some(id) if agent.can_load_session() && self.host.has_session_store() => {
                match agent.load_session(id, &cwd, thread).await {
                    Ok(s) => Some(s),
                    Err(e) => {
                        tracing::warn!("loading thread {}'s session for a phone failed: {e:#}", meta.id);
                        None
                    }
                }
            }
            _ => None,
        };
        let new_conversation = loaded.is_none() && !fresh;
        let session = match loaded {
            Some(s) => s,
            None => agent.new_session_in(&cwd, thread).await?,
        };
        if let Some(state) = shown.filter(|s| !s.items.is_empty()) {
            session.seed_history(&state.items);
        }
        if let Some(mode) = &meta.mode {
            session.set_permission_mode(mode.clone());
        }
        let request = if fresh {
            self.config.lock().unwrap().thread_defaults.clone()
        } else {
            let status = shown.map(|s| s.status.clone()).unwrap_or_default();
            let model = status.model.or_else(|| meta.model.clone());
            (model.is_some() || status.thinking_level.is_some())
                .then(|| space_protocol::ConfigureSession { provider: status.provider, model, thinking_level: status.thinking_level, ..Default::default() })
        };
        if let Some(request) = request {
            configure_or_keep(&session, request).await;
        }
        let live = LiveSession {
            session_id: session.id().to_string(),
            plugin_id: plugin_id.clone(),
            thread_id: Some(meta.id.clone()),
            cwd: cwd.clone(),
            running: session.is_running(),
            mode: session.permission_mode(),
            queued: Vec::new(),
        };
        self.sessions.lock().unwrap().insert(live.session_id.clone(), Entry { session: session.clone(), plugin_id, thread_id: Some(meta.id.clone()), cwd });
        self.write_sessions();
        if new_conversation {
            // The thread goes on in a new conversation: what came before isn't in it.
            self.host.record_event(&meta.id, &space_core::SessionEvent::NewSession);
            if let Some(hub) = self.mobile.get() {
                hub.session_event(&live.session_id, Some(&meta.id), &space_core::SessionEvent::NewSession);
            }
        }
        let info = Self::agent_info(&agent);
        for conn in self.conns() {
            conn.notify(remote::SESSION_OPENED, (&live, &info, new_conversation));
        }
        self.update_watching();
        Ok(session)
    }

    fn live_sessions(&self) -> Vec<LiveSession> {
        let queues = self.queues.lock().unwrap().clone();
        let sessions = self.sessions.lock().unwrap();
        let mut live: Vec<_> = sessions
            .values()
            .filter(|e| e.session.agent().is_running())
            .map(|e| LiveSession {
                session_id: e.session.id().to_string(),
                plugin_id: e.plugin_id.clone(),
                thread_id: e.thread_id.clone(),
                cwd: e.cwd.clone(),
                running: e.session.is_running(),
                mode: e.session.permission_mode(),
                queued: queues.get(e.session.id()).cloned().unwrap_or_default(),
            })
            .collect();
        live.sort_by(|a, b| a.session_id.cmp(&b.session_id));
        live
    }

    fn write_sessions(&self) {
        let Some(file) = &self.sessions_file else { return };
        let saved: Vec<SavedSession> = self
            .live_sessions()
            .into_iter()
            .map(|s| SavedSession { session_id: s.session_id, plugin_id: s.plugin_id, thread_id: s.thread_id, cwd: s.cwd, mode: s.mode, queued: s.queued })
            .collect();
        let tmp = file.with_extension("tmp");
        let written = serde_json::to_vec_pretty(&saved).map_err(anyhow::Error::from).and_then(|b| Ok(std::fs::write(&tmp, b)?)).and_then(|()| Ok(std::fs::rename(&tmp, file)?));
        if let Err(e) = written {
            tracing::warn!("writing the open sessions: {e:#}");
        }
    }

    fn add_session(&self, conn: &Conn, session: Session, plugin_id: &str, thread_id: Option<String>, cwd: PathBuf) -> LiveSession {
        if let Some(t) = &thread_id {
            conn.opened.lock().unwrap().insert(t.clone());
        }
        let live = LiveSession {
            session_id: session.id().to_string(),
            plugin_id: plugin_id.to_string(),
            thread_id: thread_id.clone(),
            cwd: cwd.clone(),
            running: session.is_running(),
            mode: session.permission_mode(),
            queued: Vec::new(),
        };
        self.sessions.lock().unwrap().insert(live.session_id.clone(), Entry { session, plugin_id: plugin_id.to_string(), thread_id, cwd });
        self.write_sessions();
        live
    }

    fn session(&self, id: &str) -> Result<Session, RpcError> {
        self.sessions.lock().unwrap().get(id).map(|e| e.session.clone()).ok_or_else(|| RpcError::invalid_params(format!("no session {id}")))
    }

    fn agent(&self, plugin_id: &str) -> Result<AgentHandle, RpcError> {
        self.agents.lock().unwrap().get(plugin_id).cloned().ok_or_else(|| RpcError::invalid_params(format!("agent `{plugin_id}` isn't running")))
    }

    fn agent_info(agent: &AgentHandle) -> AgentInfo {
        AgentInfo {
            plugin_id: agent.plugin_id().to_string(),
            agent_name: agent.agent_name().map(str::to_string),
            can_load_session: agent.can_load_session(),
            accepts_images: agent.accepts_images(),
            accepts_embedded_text: agent.accepts_embedded_text(),
            can_steer: agent.can_steer(),
            can_rewind: agent.can_rewind(),
        }
    }

    fn welcome(&self) -> Welcome {
        let agents = self.agents.lock().unwrap().values().filter(|a| a.is_running()).map(Self::agent_info).collect();
        Welcome {
            protocol: remote::SERVER_PROTOCOL,
            pid: self.pid,
            version: space_core::build_info::current().version.clone(),
            state: self.state(),
            agents,
            sessions: self.live_sessions(),
        }
    }

    /// A call that needs no answer, handled at once and in order with the app's other calls
    /// (a setting before the services start, keys in the order typed).
    fn handle_note(&self, conn: &Conn, method: &str, params: Value) {
        let host = &self.host;
        match method {
            "host.discover" => {
                host.discover();
            }
            "host.set_disabled" => {
                let Ok((ids,)) = args::<(Vec<String>,)>(params) else { return };
                self.save_config(|c| c.disabled = ids.clone());
                host.set_disabled(ids);
            }
            "host.set_text_settings" => {
                let Ok((plugin_id, values)) = args::<(String, space_protocol::service::SettingValues)>(params) else { return };
                self.save_config(|c| {
                    c.text_settings.insert(plugin_id.clone(), values.clone());
                });
                host.set_text_settings(&plugin_id, values);
            }
            "host.set_watching" => {
                let Ok((session_id,)) = args::<(Option<String>,)>(params) else { return };
                *conn.watching.lock().unwrap() = session_id;
                self.update_watching();
            }
            "host.set_thread_defaults" => {
                let Ok((defaults,)) = args::<(Option<space_protocol::ConfigureSession>,)>(params) else { return };
                self.save_config(|c| c.thread_defaults = defaults);
            }
            "host.answer_approval" => {
                let Ok((id, approved)) = args::<(String, bool)>(params) else { return };
                if let Err(e) = host.answer_approval(&id, approved) {
                    tracing::warn!("{e:#}");
                }
            }
            "host.save_thread_meta" => {
                let Ok((meta,)) = args::<(space_protocol::service::ThreadMeta,)>(params) else { return };
                host.save_thread_meta(meta.clone());
                if let Some(hub) = self.mobile.get() {
                    hub.meta_saved(meta);
                }
            }
            "host.record_event" => {
                let Ok((thread_id, event)) = args::<(String, space_core::SessionEvent)>(params) else { return };
                host.record_event(&thread_id, &event);
            }
            "host.thread_renamed" => {
                let Ok((session_id, title)) = args::<(String, String)>(params) else { return };
                host.thread_renamed(&session_id, &title);
            }
            "host.terminal_input" => {
                let Ok((id, data)) = args::<(String, space_protocol::terminal::Bytes)>(params) else { return };
                host.terminal_input(&id, data.0);
            }
            "host.terminal_resize" => {
                let Ok((id, cols, rows)) = args::<(String, u16, u16)>(params) else { return };
                host.terminal_resize(&id, cols, rows);
            }
            "agent.stop" => {
                let Ok((plugin_id,)) = args::<(String,)>(params) else { return };
                // The app stops an agent it thinks is idle; it only sees its own threads. One a
                // phone uses, or with work the app doesn't show, keeps going.
                if self.agent_busy(&plugin_id) {
                    tracing::info!("kept `{plugin_id}` running: it has work the app doesn't show");
                    return;
                }
                if let Some(agent) = self.agents.lock().unwrap().remove(&plugin_id) {
                    agent.stop();
                }
                self.sessions.lock().unwrap().retain(|_, e| e.plugin_id != plugin_id);
                self.write_sessions();
            }
            "agent.resolve_permission" => {
                let Ok((plugin_id, request_id, decision)) = args::<(String, u64, space_core::PermissionDecision)>(params) else { return };
                if let Err(e) = match self.agent(&plugin_id) { Ok(a) => a, Err(_) => return }.resolve_permission(request_id, decision) {
                    tracing::warn!("{method}: {e:#}");
                }
            }
            "session.cancel" => {
                let Ok((id,)) = args::<(String,)>(params) else { return };
                if let Err(e) = match self.session(&id) { Ok(s) => s, Err(_) => return }.cancel() {
                    tracing::warn!("{method}: {e:#}");
                }
            }
            "session.resolve_permission" => {
                let Ok((id, request_id, decision)) = args::<(String, u64, space_core::PermissionDecision)>(params) else { return };
                if let Err(e) = match self.session(&id) { Ok(s) => s, Err(_) => return }.resolve_permission(request_id, decision) {
                    tracing::warn!("{method}: {e:#}");
                }
            }
            "session.set_permission_mode" => {
                let Ok((id, mode)) = args::<(String, String)>(params) else { return };
                match self.session(&id) { Ok(s) => s, Err(_) => return }.set_permission_mode(mode);
                self.write_sessions();
            }
            "session.seed_history" => {
                let Ok((id, items)) = args::<(String, Vec<space_core::TranscriptItem>)>(params) else { return };
                match self.session(&id) { Ok(s) => s, Err(_) => return }.seed_history(&items);
            }
            "session.unqueue" => {
                let Ok((id, message)) = args::<(String, String)>(params) else { return };
                self.unqueue(&id, &message);
            }
            "session.clear_queue" => {
                let Ok((id,)) = args::<(String,)>(params) else { return };
                self.take_queue(&id);
            }
            "session.send_queued" => {
                let Ok((id,)) = args::<(String,)>(params) else { return };
                self.send_next(&id);
            }
            "session.release" => {
                let Ok((id,)) = args::<(String,)>(params) else { return };
                // A phone follows its thread: it stays.
                let thread = self.host.session_thread(&id);
                if thread.is_some_and(|t| self.mobile.get().is_some_and(|h| h.watched_threads().contains(&t))) {
                    return;
                }
                let released = self.sessions.lock().unwrap().remove(&id).is_some();
                if released {
                    self.write_sessions();
                }
            }
            other => tracing::warn!("unknown notification `{other}`"),
        }
    }

    async fn handle(&self, conn: &Conn, method: &str, params: Value) -> Result<Value, RpcError> {
        let host = &self.host;
        match method {
            "server.hello" => {
                let (protocol, version): (u32, Option<String>) = args(params)?;
                if protocol != remote::SERVER_PROTOCOL {
                    return Err(RpcError::new(-32001, format!("this server speaks protocol {}", remote::SERVER_PROTOCOL)));
                }
                *conn.version.lock().unwrap() = version;
                conn.hello.store(true, Ordering::SeqCst);
                let welcome = self.welcome();
                *conn.last_state.lock().unwrap() = Some(welcome.state.clone());
                ok(welcome)
            }
            "server.apply_update" => {
                let (when_idle,): (bool,) = args(params)?;
                self.apply_update(Apply { when_idle, from_phone: false });
                ok(())
            }
            "server.quit" => {
                self.quit().await;
                ok(())
            }
            remote::CLI_OPEN => {
                let (request,): (OpenRequest,) = args(params)?;
                if !request.dir.is_dir() {
                    return Err(RpcError::invalid_params(format!("{} isn't a folder", request.dir.display())));
                }
                self.open(request).await.map_err(internal)?;
                ok(())
            }
            remote::CLI_THREADS => {
                let (dir,): (PathBuf,) = args(params)?;
                ok(self.folder_threads(&dir).await.map_err(internal)?)
            }
            remote::CLI_STATUS => ok(self.status().await),
            remote::APP_TAKE_OPENS => {
                conn.takes_opens.store(true, Ordering::SeqCst);
                let taken: Vec<OpenRequest> = std::mem::take(&mut *self.opens.lock().unwrap())
                    .into_iter()
                    .map(|(request, done)| {
                        let _ = done.send(());
                        request
                    })
                    .collect();
                ok(taken)
            }
            "host.start_services" => {
                host.start_services().await;
                ok(())
            }
            "host.shutdown" => {
                host.shutdown();
                ok(())
            }
            "host.set_setting" => {
                let (plugin_id, key, value, force): (String, String, Option<String>, bool) = args(params)?;
                ok(host.set_setting(&plugin_id, &key, value, force).await)
            }
            "host.retry_plugin" => {
                let (id,): (String,) = args(params)?;
                host.retry_plugin(&id).await;
                ok(())
            }
            "host.restart_service" => {
                let (id,): (String,) = args(params)?;
                host.restart_service(&id).await.map_err(internal)?;
                ok(())
            }
            "host.list_threads" => ok(host.list_threads().await.map_err(internal)?),
            "host.open_thread" => {
                let (id,): (String,) = args(params)?;
                conn.opening.lock().unwrap().insert(id.clone());
                let opened = host.open_thread(&id).await;
                if opened.is_err() {
                    conn.opening.lock().unwrap().remove(&id);
                }
                ok(opened.map_err(internal)?)
            }
            "host.delete_thread" => {
                let (id,): (String,) = args(params)?;
                host.delete_thread(&id).await.map_err(internal)?;
                self.search.forget(&id);
                if let Some(hub) = self.mobile.get() {
                    hub.thread_deleted(&id);
                }
                ok(())
            }
            "host.search_threads" => {
                let (query, done): (String, bool) = args(params)?;
                ok(self.search_threads(&query, done).await.map_err(internal)?)
            }
            "mobile.check" => {
                if let Some(hub) = self.mobile.get() {
                    hub.check().await;
                }
                ok(())
            }
            "mobile.enable" => {
                let (on,): (bool,) = args(params)?;
                let hub = self.mobile.get().cloned().ok_or_else(|| RpcError::invalid_params("this server keeps no Space folder"))?;
                hub.set_enabled(on).await;
                ok(())
            }
            "mobile.pair" => {
                let (show,): (bool,) = args(params)?;
                if let Some(hub) = self.mobile.get() {
                    if show { hub.new_code() } else { hub.cancel_code() }
                }
                ok(())
            }
            "mobile.forget" => {
                let (id,): (String,) = args(params)?;
                if let Some(hub) = self.mobile.get() {
                    hub.forget(&id);
                }
                ok(())
            }
            "host.flush_saves" => {
                let (ms,): (u64,) = args(params)?;
                host.flush_saves(Duration::from_millis(ms)).await;
                ok(())
            }
            "host.thread_attachments_dir" => {
                let (id,): (String,) = args(params)?;
                ok(host.thread_attachments_dir(&id).await)
            }
            "host.generate_title" => {
                let (session_id, first, ms): (String, String, u64) = args(params)?;
                ok(host.generate_title(&session_id, &first, Duration::from_millis(ms)).await)
            }
            "host.complete" => {
                let (session_id, prompt): (String, String) = args(params)?;
                ok(host.complete(&session_id, &prompt).await)
            }
            "host.share_publish" => {
                let (request,): (space_protocol::service::SharePublish,) = args(params)?;
                ok(host.share_publish(request).await.map_err(internal)?)
            }
            "host.share_list" => ok(host.share_list().await.map_err(internal)?),
            "host.share_unpublish" => {
                let (id,): (String,) = args(params)?;
                ok(host.share_unpublish(&id).await.map_err(internal)?)
            }
            "host.trajectory_read" => {
                let (read,): (space_protocol::trace::TrajectoryRead,) = args(params)?;
                ok(host.trajectory_read(read).await.map_err(internal)?)
            }
            "host.trajectory_stats" => {
                let (id,): (String,) = args(params)?;
                ok(host.trajectory_stats(&id).await.map_err(internal)?)
            }
            "host.trajectory_detail" => {
                let (req,): (space_protocol::trace::TrajectoryDetailRequest,) = args(params)?;
                ok(host.trajectory_detail(req).await.map_err(internal)?)
            }
            "host.terminal_open" => {
                let (open,): (space_protocol::terminal::TerminalOpen,) = args(params)?;
                ok(host.terminal_open(open).await.map_err(internal)?)
            }
            "host.terminal_close" => {
                let (id,): (String,) = args(params)?;
                host.terminal_close(&id).await.map_err(internal)?;
                ok(())
            }
            "host.terminal_attach" => {
                let (id,): (String,) = args(params)?;
                ok(host.terminal_attach(&id).await.map_err(internal)?)
            }
            "host.terminal_list" => ok(host.terminal_list().await.map_err(internal)?),
            "host.start_agent" => {
                let (plugin_id,): (String,) = args(params)?;
                let agent = self.running_agent(&plugin_id).await.map_err(internal)?;
                ok(Self::agent_info(&agent))
            }
            "agent.logs" => {
                let (plugin_id,): (String,) = args(params)?;
                ok(self.agents.lock().unwrap().get(&plugin_id).map(|a| a.logs()).unwrap_or_default())
            }
            "agent.new_session" => {
                let (plugin_id, cwd, thread_id, side_of, fork): (String, PathBuf, Option<String>, Option<String>, Option<space_protocol::ForkOf>) = args(params)?;
                let agent = self.agent(&plugin_id)?;
                if let Some(t) = &thread_id {
                    conn.opened.lock().unwrap().insert(t.clone());
                }
                let session = match (&side_of, &fork) {
                    (_, Some(fork)) => agent.fork_session(fork, &cwd, thread_id.as_deref()).await,
                    (Some(main), None) => agent.new_side_session(main, &cwd, thread_id.as_deref()).await,
                    (None, None) => agent.new_session_in(&cwd, thread_id.as_deref()).await,
                }
                .map_err(internal)?;
                ok(self.add_session(conn, session, &plugin_id, thread_id, cwd))
            }
            "agent.load_session" => {
                let (plugin_id, session_id, cwd, thread_id, side_of): (String, String, PathBuf, Option<String>, Option<String>) = args(params)?;
                let agent = self.agent(&plugin_id)?;
                if let Some(t) = &thread_id {
                    conn.opened.lock().unwrap().insert(t.clone());
                }
                // Already open here (a phone loaded it, or the app asked again after it thought
                // the agent slept): that one, not a second copy of the conversation.
                if let Some(live) = self.live_sessions().into_iter().find(|s| s.session_id == session_id) {
                    return ok(live);
                }
                let session = match &side_of {
                    Some(main) => agent.load_side_session(&session_id, main, &cwd, thread_id.as_deref()).await,
                    None => agent.load_session(&session_id, &cwd, thread_id.as_deref()).await,
                }
                .map_err(internal)?;
                ok(self.add_session(conn, session, &plugin_id, thread_id, cwd))
            }
            "session.enqueue" => {
                let (id, queued): (String, Queued) = args(params)?;
                self.session(&id)?;
                // The turn ended before this arrived: it goes now.
                self.enqueue(&id, queued);
                ok(())
            }
            "session.prompt" => {
                let (id, input): (String, space_core::UserInput) = args(params)?;
                ok(self.session(&id)?.prompt_with(input).await.map_err(internal)?)
            }
            "session.steer" => {
                let (id, steer_id, input): (String, String, space_core::UserInput) = args(params)?;
                self.session(&id)?.steer(steer_id, input).await.map_err(internal)?;
                ok(())
            }
            "session.unsteer" => {
                let (id,): (String,) = args(params)?;
                ok(self.session(&id)?.unsteer().await.map_err(internal)?)
            }
            "session.rewind" => {
                let (id, message_id, restore): (String, String, bool) = args(params)?;
                ok(self.session(&id)?.rewind(&message_id, restore).await.map_err(internal)?)
            }
            "session.configure" => {
                let (id, request): (String, space_protocol::ConfigureSession) = args(params)?;
                ok(self.session(&id)?.configure(request).await.map_err(internal)?)
            }
            other => Err(RpcError::method_not_found(other)),
        }
    }
}

/// Switch a just-made session to `request`. When that fails (the model isn't offered now, say),
/// keep the agent's model but still try the thinking level.
async fn configure_or_keep(session: &Session, request: space_protocol::ConfigureSession) {
    let level = request.thinking_level.clone().filter(|_| request.model.is_some());
    if let Err(e) = session.configure(request).await {
        tracing::info!("a phone's thread keeps the agent's model: {e:#}");
        if let Some(level) = level
            && let Err(e) = session.configure(space_protocol::ConfigureSession { thinking_level: Some(level), ..Default::default() }).await
        {
            tracing::info!("a phone's thread keeps the agent's thinking level: {e:#}");
        }
    }
}

/// Quit Server ends the shells too: the terminal plugin keeps them in a private tmux server
/// (`<spaceDir>/tmux.sock`) that outlives the plugin and the server.
fn end_shells(space_dir: Option<&Path>) {
    let Some(sock) = space_dir.map(|d| d.join("tmux.sock")).filter(|s| s.exists()) else { return };
    let path = std::env::var_os("PATH").unwrap_or_default();
    let tmux = std::env::split_paths(&path)
        .map(|d| d.join("tmux"))
        .chain(["/opt/homebrew/bin/tmux", "/usr/local/bin/tmux"].map(PathBuf::from))
        .find(|p| p.is_file());
    if let Some(tmux) = tmux {
        let _ = std::process::Command::new(tmux).arg("-S").arg(&sock).arg("kill-server").stderr(std::process::Stdio::null()).status();
    }
}

/// "1 thread", "3 threads".
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Whether a thread's folder is `dir` (canonical): the same folder, however it was written.
fn same_folder(project: &Path, dir: &Path) -> bool {
    project == dir || project.canonicalize().is_ok_and(|p| p == dir)
}

/// A new build in a line, as the menu bar item says it.
fn update_line(update: &remote::Update, release: bool) -> String {
    let v = &update.version;
    match (update.stage, update.kind) {
        (remote::UpdateStage::Getting, _) => format!("{} Space {v}…", if release { "Downloading" } else { "Building" }),
        (remote::UpdateStage::Failed, _) => update.error.clone().unwrap_or_else(|| format!("Space {v} couldn't be readied")),
        (remote::UpdateStage::Ready, Some(remote::UpdateKind::App)) => format!("Space {v} is ready (relaunches the window)"),
        (remote::UpdateStage::Ready, Some(remote::UpdateKind::Server)) => format!("Space {v} is ready (nothing stops)"),
        (remote::UpdateStage::Ready, _) if update.waiting_for_idle => format!("Space {v} restarts when every thread is done"),
        (remote::UpdateStage::Ready, _) => format!("Space {v} is ready (restarts agents)"),
    }
}

/// Open Space: the current build's app (the one updates switched to), else the one this server
/// came with. Opening it while it runs brings it forward.
pub fn open_app(space_dir: &Path) {
    let current = std::fs::read_to_string(space_dir.join("builds").join("current")).ok().map(|p| PathBuf::from(p.trim())).filter(|p| p.is_dir());
    let Some(app) = current.or_else(app_bundle) else {
        tracing::warn!("no Space app found beside this server");
        return;
    };
    if let Err(e) = std::process::Command::new("/usr/bin/open").arg(&app).spawn() {
        tracing::warn!("opening {}: {e}", app.display());
    }
}

/// The app this server came with: `Space.app/Contents/Helpers/space-server`'s, or a
/// `Space.app` beside it (a development build in `target/`).
fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if dir.ends_with("Contents/Helpers") {
        return dir.parent()?.parent().map(Path::to_path_buf);
    }
    Some(dir.join("Space.app")).filter(|p| p.is_dir())
}

fn args<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    rpc::params(params)
}

fn ok<T: Serialize>(value: T) -> Result<Value, RpcError> {
    rpc::result(value)
}

fn internal(e: impl std::fmt::Display) -> RpcError {
    RpcError::internal(format!("{e:#}").trim_end_matches(':').to_string())
}

/// Turn an error from a call into an `anyhow` error.
pub fn rpc_error(e: RpcError) -> anyhow::Error {
    anyhow!("{}", e.message)
}
