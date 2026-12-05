//! Space on your phone: the server's side ([`space_mobile`] has the protocol).
//!
//! Settings ▸ Mobile turns it on. The server then listens on 127.0.0.1 (never another
//! interface) and has `tailscale serve` pass `https://<mac>.<tailnet>.ts.net` to it, so only
//! the tailnet reaches it, over TLS. A phone pairs with the code Settings shows, then signs in
//! with its token; a connection from another site's page (`Origin`) or another Tailscale user
//! is refused before that.
//!
//! [`Hub`] keeps the phones' connections ([`conn`]) and what they follow: each open thread's
//! events (as the app gets them: the thread read whole, then followed from the host's marker)
//! folded into a [`space_core::SessionState`], and the view sent as it changes. Doing things in
//! a thread goes through the server ([`threads`]), as the app's own calls do.

mod activity;
mod attachments;
mod conn;
pub mod devices;
pub mod tailscale;
mod threads;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use space_core::protocol::ModelInfo;
use space_core::protocol::service::ThreadMeta;
use space_core::remote::{MobileDevice, MobileState, Pairing, Tailscale};
use space_core::{SessionEvent, SessionState};
use tokio::task::JoinHandle;

use crate::Server;
use devices::Devices;

/// Where the phone app lives: the only page allowed to connect, and what pairing links open.
pub const APP_ORIGIN: &str = "https://space.brijesh.dev";
/// More origins allowed to connect (comma-separated; a development server of the app).
pub const ORIGINS_ENV: &str = "SPACE_MOBILE_ORIGINS";
/// Set: phones are served on 127.0.0.1 only, without Tailscale (developing the phone app
/// against `http://localhost`, and tests).
pub const LOCAL_ENV: &str = "SPACE_MOBILE_LOCAL";
/// The port the server listens on unless one was kept.
const DEFAULT_PORT: u16 = 47390;
/// How long after a phone last did something the agent is kept awake for it.
pub const PHONE_ACTIVE: Duration = Duration::from_secs(30 * 60);

pub struct Hub {
    server: Weak<Server>,
    devices: Mutex<Devices>,
    tailscale: Mutex<Tailscale>,
    address: Mutex<Option<String>>,
    error: Mutex<Option<String>>,
    listener: Mutex<Option<(u16, JoinHandle<()>)>>,
    conns: Mutex<Vec<Arc<conn::Conn>>>,
    /// The last time a signed-in phone did something.
    active: Mutex<Option<Instant>>,
    /// Saved threads' summaries (read once, then kept current), and threads made on a phone that
    /// haven't sent anything yet.
    metas: Mutex<HashMap<String, ThreadMeta>>,
    /// The saved summaries have been read into `metas` (once; later saves keep it current).
    metas_read: tokio::sync::OnceCell<()>,
    fresh: Mutex<HashMap<String, ThreadMeta>>,
    /// Threads whose session is being made for a message, and why that last failed.
    starting: Mutex<HashSet<String>>,
    problems: Mutex<HashMap<String, String>>,
    /// One message at a time per thread while its session is made.
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Messages sent per thread, recently: a message sent again (its answer was lost) isn't
    /// sent twice. `(message id, queued)`.
    sent: Mutex<HashMap<String, Vec<(String, bool)>>>,
    /// Permission requests waiting, by session.
    waiting: Mutex<HashMap<String, HashSet<u64>>>,
    /// The rest of what rows show (pauses, failures, what's new to each phone).
    activity: Mutex<activity::Activity>,
    /// Each folder's project, as worked out so far.
    projects_of: Mutex<HashMap<std::path::PathBuf, std::path::PathBuf>>,
    /// Attachments phones upload and fetch.
    attachments: attachments::Attachments,
    /// What the agent last said it offers.
    models: Mutex<Vec<ModelInfo>>,
    efforts: Mutex<Vec<String>>,
    /// The build the Mac is switching to now (phones are told before the connection drops).
    switching: Mutex<Option<String>>,
}

impl Hub {
    /// The hub for a server keeping its things in `space_dir`; turned on again if it was on.
    pub fn start(server: &Arc<Server>, space_dir: &Path) -> Arc<Hub> {
        let hub = Arc::new(Hub {
            server: Arc::downgrade(server),
            devices: Mutex::new(Devices::load(&space_dir.join("mobile.json"))),
            tailscale: Mutex::new(Tailscale::Unknown),
            address: Mutex::new(None),
            error: Mutex::new(None),
            listener: Mutex::new(None),
            conns: Mutex::new(Vec::new()),
            active: Mutex::new(None),
            metas: Mutex::new(HashMap::new()),
            metas_read: tokio::sync::OnceCell::new(),
            fresh: Mutex::new(HashMap::new()),
            starting: Mutex::new(HashSet::new()),
            problems: Mutex::new(HashMap::new()),
            gates: Mutex::new(HashMap::new()),
            sent: Mutex::new(HashMap::new()),
            waiting: Mutex::new(HashMap::new()),
            activity: Mutex::default(),
            projects_of: Mutex::default(),
            attachments: attachments::Attachments::new(space_dir),
            models: Mutex::new(Vec::new()),
            efforts: Mutex::new(Vec::new()),
            switching: Mutex::new(None),
        });
        let enabled = hub.devices.lock().unwrap().saved.enabled;
        let h = hub.clone();
        tokio::spawn(async move {
            if enabled {
                h.turn_on().await;
            } else {
                h.check().await;
            }
        });
        hub
    }

    fn server(&self) -> Option<Arc<Server>> {
        self.server.upgrade()
    }

    fn changed(&self) {
        if let Some(server) = self.server() {
            server.push_state_all();
        }
    }

    /// What Settings shows.
    pub fn state(&self) -> MobileState {
        let devices = self.devices.lock().unwrap();
        let connected: HashSet<String> = self.conns.lock().unwrap().iter().filter_map(|c| c.device_id()).collect();
        let address = self.address.lock().unwrap().clone();
        MobileState {
            available: true,
            enabled: devices.saved.enabled,
            tailscale: self.tailscale.lock().unwrap().clone(),
            address: address.clone(),
            error: self.error.lock().unwrap().clone(),
            pairing: devices.shown_code().zip(address).map(|((code, expires_ms), address)| Pairing {
                link: pairing_link(&address, &code),
                code: format!("{}-{}", &code[..4], &code[4..]),
                expires_ms,
            }),
            devices: devices
                .saved
                .devices
                .iter()
                .map(|d| MobileDevice {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    paired_ms: d.paired_ms,
                    last_seen_ms: d.last_seen_ms,
                    connected: connected.contains(&d.id),
                })
                .collect(),
        }
    }

    /// Look at Tailscale again (Settings was opened, or its Check again).
    pub async fn check(&self) -> Tailscale {
        let (tailscale, owner) = if std::env::var_os(LOCAL_ENV).is_some() {
            // Served on this Mac alone: Tailscale doesn't come into it.
            (Tailscale::Ready { host: "127.0.0.1".into() }, None)
        } else {
            tokio::task::spawn_blocking(tailscale::check).await.unwrap_or((Tailscale::Unknown, None))
        };
        *self.tailscale.lock().unwrap() = tailscale.clone();
        if let Some(owner) = owner {
            let mut devices = self.devices.lock().unwrap();
            if devices.saved.owner.as_ref() != Some(&owner) {
                devices.saved.owner = Some(owner);
                devices.save();
            }
        }
        self.changed();
        tailscale
    }

    /// Turn Space on your phone on or off (kept for the next start).
    pub async fn set_enabled(self: &Arc<Self>, on: bool) {
        {
            let mut devices = self.devices.lock().unwrap();
            devices.saved.enabled = on;
            devices.save();
        }
        if on {
            self.turn_on().await;
        } else {
            self.turn_off().await;
        }
    }

    async fn turn_on(self: &Arc<Self>) {
        *self.error.lock().unwrap() = None;
        // Developing the phone app (or testing): served on 127.0.0.1 alone, without Tailscale.
        if std::env::var_os(LOCAL_ENV).is_some() {
            match self.listen().await {
                Ok(port) => *self.address.lock().unwrap() = Some(format!("ws://127.0.0.1:{port}")),
                Err(e) => *self.error.lock().unwrap() = Some(e),
            }
            self.changed();
            return;
        }
        let Tailscale::Ready { host } = self.check().await else {
            *self.address.lock().unwrap() = None;
            self.changed();
            return;
        };
        let result = self.listen().await.and_then(|port| {
            let preferred = self.devices.lock().unwrap().saved.served_port;
            tailscale::serve(&host, port, preferred).map(|public| (port, public))
        });
        match result {
            Ok((port, public)) => {
                {
                    let mut devices = self.devices.lock().unwrap();
                    devices.saved.port = Some(port);
                    devices.saved.served_port = Some(public);
                    devices.save();
                }
                *self.address.lock().unwrap() = Some(if public == 443 { format!("wss://{host}") } else { format!("wss://{host}:{public}") });
                tracing::info!("phones reach Space at {host}:{public} (127.0.0.1:{port})");
            }
            Err(e) => {
                tracing::warn!("turning on Space on your phone: {e}");
                *self.error.lock().unwrap() = Some(e);
                *self.address.lock().unwrap() = None;
            }
        }
        self.changed();
    }

    async fn turn_off(&self) {
        let (port, public) = {
            let mut devices = self.devices.lock().unwrap();
            devices.cancel_code();
            (devices.saved.port, devices.saved.served_port.take())
        };
        self.devices.lock().unwrap().save();
        if let Some((_, task)) = self.listener.lock().unwrap().take() {
            task.abort();
        }
        for c in self.conns.lock().unwrap().drain(..) {
            c.close();
        }
        if let (Some(port), Some(public)) = (port, public) {
            let host = match &*self.tailscale.lock().unwrap() {
                Tailscale::Ready { host } => Some(host.clone()),
                _ => None,
            };
            tokio::task::spawn_blocking(move || tailscale::unserve(host.as_deref(), port, public)).await.ok();
        }
        *self.address.lock().unwrap() = None;
        *self.error.lock().unwrap() = None;
        self.changed();
    }

    /// Listen on 127.0.0.1 (the kept port, or the default, or any free one); the port.
    async fn listen(self: &Arc<Self>) -> Result<u16, String> {
        if let Some((port, _)) = &*self.listener.lock().unwrap() {
            return Ok(*port);
        }
        let kept = self.devices.lock().unwrap().saved.port;
        let mut listener = None;
        for port in kept.into_iter().chain([DEFAULT_PORT, 0]) {
            if let Ok(l) = tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
                listener = Some(l);
                break;
            }
        }
        let listener = listener.ok_or("couldn't listen on 127.0.0.1")?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let hub = self.clone();
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else { continue };
                let hub = hub.clone();
                tokio::spawn(async move { conn::serve(hub, stream).await });
            }
        });
        *self.listener.lock().unwrap() = Some((port, task));
        Ok(port)
    }

    /// Show a new pairing code (and its QR code) for five minutes.
    pub fn new_code(&self) {
        let now = now_ms();
        self.devices.lock().unwrap().new_code(now);
        self.changed();
        // Gone from Settings when it expires.
        let server = self.server.clone();
        tokio::spawn(async move {
            tokio::time::sleep(devices::CODE_LIFETIME + Duration::from_millis(100)).await;
            if let Some(s) = server.upgrade() {
                s.push_state_all();
            }
        });
    }

    pub fn cancel_code(&self) {
        self.devices.lock().unwrap().cancel_code();
        self.changed();
    }

    /// Forget a phone: its token stops working, and it's signed out now.
    pub fn forget(&self, id: &str) {
        self.devices.lock().unwrap().forget(id);
        for c in self.conns.lock().unwrap().iter().filter(|c| c.device_id().as_deref() == Some(id)) {
            c.close();
        }
        self.changed();
    }

    /// Origins allowed to connect.
    fn origins() -> Vec<String> {
        let more = std::env::var(ORIGINS_ENV).unwrap_or_default();
        std::iter::once(APP_ORIGIN.to_string()).chain(more.split(',').map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty())).collect()
    }

    /// The Tailscale user who owns this Mac, if known.
    fn owner(&self) -> Option<String> {
        self.devices.lock().unwrap().saved.owner.clone()
    }

    /// A phone did something: the agent stays awake for it a while.
    fn touch(&self) {
        *self.active.lock().unwrap() = Some(Instant::now());
    }

    /// A phone is connected and signed in, or did something lately.
    pub fn phone_active(&self) -> bool {
        self.conns.lock().unwrap().iter().any(|c| c.device_id().is_some()) || self.active.lock().unwrap().is_some_and(|t| t.elapsed() < PHONE_ACTIVE)
    }

    /// Sessions of threads open on a phone now: someone is looking at them.
    pub fn watched_threads(&self) -> HashSet<String> {
        self.conns.lock().unwrap().iter().flat_map(|c| c.open_threads()).collect()
    }

    /// A phone is connected and signed in now.
    pub fn phone_signed_in(&self) -> bool {
        self.conns.lock().unwrap().iter().any(|c| c.signed_in())
    }

    /// The new build changed: phones get it again.
    pub fn update_changed(&self) {
        for c in self.conns.lock().unwrap().iter() {
            c.update_changed();
        }
    }

    /// The Mac is switching to `version` now (`None`: the switch failed).
    pub fn switching(&self, version: Option<String>) {
        *self.switching.lock().unwrap() = version;
        self.update_changed();
    }

    /// The new build, as phones are shown it.
    pub(crate) fn mac_update(&self) -> Option<space_mobile::protocol::MacUpdate> {
        use space_core::remote::{UpdateKind as K, UpdateStage as S};
        use space_mobile::protocol::{MacUpdate, UpdateKind, UpdateStage};
        let server = self.server()?;
        let update = server.update()?;
        let switching = self.switching.lock().unwrap().as_deref() == Some(update.version.as_str());
        Some(MacUpdate {
            stage: match update.stage {
                _ if switching => UpdateStage::Switching,
                S::Getting => UpdateStage::Getting,
                S::Ready => UpdateStage::Ready,
                S::Failed => UpdateStage::Failed,
            },
            kind: update.kind.map(|k| match k {
                K::App => UpdateKind::App,
                K::Server => UpdateKind::Server,
                K::Agent => UpdateKind::Agent,
            }),
            waiting_for_idle: update.waiting_for_idle,
            working: server.working() as u32,
            error: update.error,
            version: update.version,
        })
    }

    /// A permission request waits in session `id`.
    pub fn waiting_in(&self, session_id: &str) -> bool {
        self.waiting.lock().unwrap().get(session_id).is_some_and(|w| !w.is_empty())
    }

    // ----- what the server passes on ---------------------------------------------------------

    /// The host's marker: thread `id` was opened, and its events follow from here.
    pub fn thread_opened(&self, id: &str) {
        for c in self.conns.lock().unwrap().iter() {
            c.marker(id);
        }
    }

    /// A session event of thread `thread` (if the session has one).
    pub fn session_event(&self, session_id: &str, thread: Option<&str>, event: &SessionEvent) {
        let shows = self.activity.lock().unwrap().apply(session_id, thread, event, now_ms());
        let list_changed = shows | match event {
            SessionEvent::PermissionRequested(r) => {
                self.waiting.lock().unwrap().entry(session_id.to_string()).or_default().insert(r.request_id);
                true
            }
            SessionEvent::PermissionResolved { request_id, .. } => {
                if let Some(w) = self.waiting.lock().unwrap().get_mut(session_id) {
                    w.remove(request_id);
                }
                true
            }
            SessionEvent::TurnEnded { .. } => {
                self.waiting.lock().unwrap().remove(session_id);
                true
            }
            SessionEvent::TurnStarted => true,
            SessionEvent::Status(status) => {
                if let Some(models) = &status.available_models {
                    *self.models.lock().unwrap() = models.clone();
                }
                if let Some(levels) = &status.thinking_levels {
                    *self.efforts.lock().unwrap() = levels.clone();
                }
                false
            }
            _ => false,
        };
        if let Some(thread) = thread {
            for c in self.conns.lock().unwrap().iter() {
                c.event(thread, event);
            }
        }
        if list_changed {
            self.list_changed();
        }
    }

    /// The thread list changed (a summary, a turn starting or ending): phones get it again.
    pub fn list_changed(&self) {
        for c in self.conns.lock().unwrap().iter() {
            c.list_changed();
            // A turn starting or ending changes what an Agent update would stop.
            c.update_changed();
        }
    }

    /// An open thread's view may have changed for a reason other than its events (its queue,
    /// its summary): phones following it get it again.
    pub fn thread_changed(&self, thread: &str) {
        for c in self.conns.lock().unwrap().iter() {
            c.touch_thread(thread);
        }
    }

    /// A thread's summary was saved (by the app, or here).
    pub fn meta_saved(&self, meta: ThreadMeta) {
        let id = meta.id.clone();
        self.fresh.lock().unwrap().remove(&id);
        self.metas.lock().unwrap().insert(id.clone(), meta);
        self.list_changed();
        self.thread_changed(&id);
    }

    /// A thread was deleted.
    pub fn thread_deleted(&self, id: &str) {
        self.metas.lock().unwrap().remove(id);
        self.list_changed();
    }

    /// Every saved thread's summary, read from the store the first time.
    async fn metas(&self) -> HashMap<String, ThreadMeta> {
        if let Some(server) = self.server() {
            self.metas_read
                .get_or_init(|| async {
                    match server.host().list_threads().await {
                        Ok(list) => {
                            let mut metas = self.metas.lock().unwrap();
                            for m in list {
                                // A summary saved meanwhile is newer.
                                metas.entry(m.id.clone()).or_insert(m);
                            }
                        }
                        Err(e) => tracing::warn!("listing threads for phones: {e:#}"),
                    }
                })
                .await;
        }
        self.metas.lock().unwrap().clone()
    }

    fn meta(&self, id: &str) -> Option<ThreadMeta> {
        self.metas.lock().unwrap().get(id).cloned().or_else(|| self.fresh.lock().unwrap().get(id).cloned())
    }
}

/// The link a pairing QR code holds: the phone app's page, with the Mac's address and the code
/// after `#`, so they never reach the web server.
pub fn pairing_link(address: &str, code: &str) -> String {
    let host = address.trim_start_matches("wss://");
    format!("{APP_ORIGIN}/pair#{host}/{code}")
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// The view of a thread's events.
pub fn reduce(events: &[SessionEvent]) -> SessionState {
    let mut state = SessionState::default();
    for e in events {
        state.apply(e);
    }
    state
}
