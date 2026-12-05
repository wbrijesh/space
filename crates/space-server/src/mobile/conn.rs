//! One phone's connection: a WebSocket from `tailscale serve`.
//!
//! - The handshake is refused unless the page is the phone app's (`Origin`) and, when Tailscale
//!   says who's connecting, it's this Mac's owner.
//! - The first message must be the hello ([`space_mobile::hello`]), within ten seconds.
//! - Then JSON-RPC: only pairing or signing in until one works.
//! - What goes out waits in a bounded queue: a phone that can't keep up is disconnected (it
//!   reconnects and reads everything again) rather than letting it grow.
//! - The server pings every 20 seconds; a phone that doesn't answer for 60 is gone.
//! - Changes to the list and open threads go out at most every 50 ms, each thread's as one
//!   [`space_mobile::view::ViewChange`] from what the phone has.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use space_core::{SessionEvent, SessionState};
use space_mobile::hello::{HELLO, Hello, Welcome};
use space_mobile::protocol::{self, ThreadChanged};
use space_mobile::view::{self, ThreadView};
use tokio::net::TcpStream;
use tokio::sync::{Notify, mpsc};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

use super::Hub;
use super::devices::Device;

/// Messages waiting to go out before a phone counts as unable to keep up.
const OUTBOX: usize = 1024;
const HELLO_WAIT: Duration = Duration::from_secs(10);
const PING_EVERY: Duration = Duration::from_secs(20);
const GONE_AFTER: Duration = Duration::from_secs(60);
/// Changes are gathered this long before they go out.
const COALESCE: Duration = Duration::from_millis(50);
/// The largest message taken from a phone.
const MAX_MESSAGE: usize = 1 << 20;

pub struct Conn {
    out: mpsc::Sender<Message>,
    pub(super) device: Mutex<Option<Device>>,
    /// The phone asked for the list: it gets it again as it changes.
    listed: AtomicBool,
    threads: Mutex<HashMap<String, Open>>,
    /// Threads being opened: their events start at the host's marker.
    opening: Mutex<HashSet<String>>,
    list_dirty: AtomicBool,
    /// The new build may have changed; and what the phone has of it (`None`: not signed in yet).
    update_dirty: AtomicBool,
    shown_update: Mutex<Option<Option<protocol::MacUpdate>>>,
    wake: Notify,
    closed: AtomicBool,
    close: Notify,
}

/// A thread the phone follows.
#[derive(Default)]
struct Open {
    /// Its events so far, folded (`None` until they've been read).
    state: Option<SessionState>,
    /// The marker passed: its events come here.
    following: bool,
    /// Events that came before it was read.
    early: Vec<SessionEvent>,
    /// What the phone has.
    shown: Option<ThreadView>,
    /// The phone has the thread (its answer to `open` went out): changes may follow.
    ready: bool,
    dirty: bool,
}

impl Conn {
    pub fn device_id(&self) -> Option<String> {
        self.device.lock().unwrap().as_ref().map(|d| d.id.clone())
    }

    pub fn signed_in(&self) -> bool {
        self.device.lock().unwrap().is_some()
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.close.notify_waiters();
        self.close.notify_one();
    }

    pub fn open_threads(&self) -> Vec<String> {
        self.threads.lock().unwrap().keys().cloned().collect()
    }

    fn send(&self, message: Value) {
        if self.out.try_send(Message::text(message.to_string())).is_err() {
            tracing::info!("a phone can't keep up: disconnecting it");
            self.close();
        }
    }

    pub fn notify(&self, method: &str, params: impl serde::Serialize) {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }));
    }

    pub fn marker(&self, thread: &str) {
        if self.opening.lock().unwrap().remove(thread)
            && let Some(open) = self.threads.lock().unwrap().get_mut(thread)
        {
            open.following = true;
        }
    }

    pub fn event(&self, thread: &str, event: &SessionEvent) {
        let mut threads = self.threads.lock().unwrap();
        let Some(open) = threads.get_mut(thread).filter(|o| o.following) else { return };
        match &mut open.state {
            Some(state) => state.apply(event),
            None => open.early.push(event.clone()),
        }
        open.dirty = true;
        drop(threads);
        self.wake.notify_one();
    }

    pub fn list_changed(&self) {
        self.list_dirty.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    pub fn update_changed(&self) {
        self.update_dirty.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    /// Signed in with `update` shown: changes to it follow.
    pub(super) fn update_shown(&self, update: Option<protocol::MacUpdate>) {
        *self.shown_update.lock().unwrap() = Some(update);
    }

    pub fn touch_thread(&self, thread: &str) {
        if let Some(open) = self.threads.lock().unwrap().get_mut(thread) {
            open.dirty = true;
            self.wake.notify_one();
        }
    }

    /// Start following `thread`: before its events are read, so none is missed.
    pub(super) fn begin_open(&self, thread: &str, marker: bool) {
        self.threads.lock().unwrap().insert(thread.to_string(), Open { following: !marker, ..Default::default() });
        if marker {
            self.opening.lock().unwrap().insert(thread.to_string());
        }
    }

    /// The thread's events were read: the view the phone gets now.
    pub(super) fn opened(&self, thread: &str, events: &[SessionEvent], view: impl Fn(&SessionState) -> ThreadView) -> Option<ThreadView> {
        let mut threads = self.threads.lock().unwrap();
        let open = threads.get_mut(thread)?;
        let mut state = super::reduce(events);
        for e in open.early.drain(..) {
            state.apply(&e);
        }
        let shown = view(&state);
        open.state = Some(state);
        open.shown = Some(shown.clone());
        open.dirty = false;
        Some(shown)
    }

    pub(super) fn ready(&self, thread: &str) {
        if let Some(open) = self.threads.lock().unwrap().get_mut(thread) {
            open.ready = true;
            if open.dirty {
                self.wake.notify_one();
            }
        }
    }

    pub(super) fn close_thread(&self, thread: &str) {
        self.threads.lock().unwrap().remove(thread);
        self.opening.lock().unwrap().remove(thread);
    }

    /// The phone has `thread` open.
    pub(super) fn has_open(&self, thread: &str) -> bool {
        self.threads.lock().unwrap().contains_key(thread)
    }

    /// A thread's state as followed here (`None`: not open, or not read yet).
    pub(super) fn state_of(&self, thread: &str) -> Option<SessionState> {
        self.threads.lock().unwrap().get(thread).and_then(|o| o.state.clone())
    }

    pub(super) fn listing(&self) {
        self.listed.store(true, Ordering::SeqCst);
    }

    /// Send what changed since the last time.
    fn flush(&self, hub: &Hub) {
        if self.list_dirty.swap(false, Ordering::SeqCst)
            && self.signed_in()
            && self.listed.load(Ordering::SeqCst)
        {
            self.notify(protocol::THREADS_CHANGED, hub.thread_list(self));
        }
        if self.update_dirty.swap(false, Ordering::SeqCst) {
            let update = hub.mac_update();
            let mut shown = self.shown_update.lock().unwrap();
            if shown.as_ref().is_some_and(|s| s != &update) {
                *shown = Some(update.clone());
                drop(shown);
                self.notify(protocol::UPDATE_CHANGED, protocol::UpdateChanged { update });
            }
        }
        let dirty: Vec<(String, SessionState, Option<ThreadView>)> = {
            let mut threads = self.threads.lock().unwrap();
            threads
                .iter_mut()
                .filter(|(_, o)| o.dirty && o.ready)
                .filter_map(|(id, o)| {
                    o.dirty = false;
                    Some((id.clone(), o.state.clone()?, o.shown.clone()))
                })
                .collect()
        };
        for (id, state, shown) in dirty {
            let new = hub.view(&id, &state);
            let change = match &shown {
                Some(old) => view::change(old, &new),
                None => Some(view::ViewChange { head: Some(new.head.clone()), blocks: view::BlocksChange::Replace { from: 0, blocks: new.blocks.clone() } }),
            };
            if let Some(open) = self.threads.lock().unwrap().get_mut(&id) {
                open.shown = Some(new);
            }
            if let Some(change) = change {
                self.notify(protocol::THREAD_CHANGED, ThreadChanged { thread_id: id, change });
            }
        }
    }
}

/// Serve one phone until it goes.
pub async fn serve(hub: Arc<Hub>, stream: TcpStream) {
    let origins = Hub::origins();
    let owner = hub.owner();
    // The callback's type is tungstenite's (its error is a whole HTTP response).
    #[allow(clippy::result_large_err)]
    let check = move |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
        let header = |name: &str| req.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let origin = header("origin").unwrap_or_default();
        if !origins.iter().any(|o| o == &origin) {
            tracing::info!("refused a connection from {origin:?}");
            return Err(refuse(403, "This page can't connect to Space."));
        }
        // Tailscale says who it is (not for tagged devices): it must be this Mac's owner.
        if let (Some(who), Some(owner)) = (header("tailscale-user-login"), owner.as_ref())
            && &who != owner
        {
            tracing::info!("refused a connection from {who}");
            return Err(refuse(403, "Only this computer's owner can connect."));
        }
        Ok(resp)
    };
    let config = WebSocketConfig::default().max_message_size(Some(MAX_MESSAGE)).max_frame_size(Some(MAX_MESSAGE));
    let ws = match tokio_tungstenite::accept_hdr_async_with_config(stream, check, Some(config)).await {
        Ok(ws) => ws,
        Err(e) => {
            tracing::debug!("a phone's handshake failed: {e}");
            return;
        }
    };
    let (mut sink, mut source) = ws.split();
    let (out, mut outbox) = mpsc::channel::<Message>(OUTBOX);
    let conn = Arc::new(Conn {
        out,
        device: Mutex::new(None),
        listed: AtomicBool::new(false),
        threads: Mutex::new(HashMap::new()),
        opening: Mutex::new(HashSet::new()),
        list_dirty: AtomicBool::new(false),
        update_dirty: AtomicBool::new(false),
        shown_update: Mutex::new(None),
        wake: Notify::new(),
        closed: AtomicBool::new(false),
        close: Notify::new(),
    });

    // The hello, first.
    let hello = tokio::time::timeout(HELLO_WAIT, source.next()).await;
    let said_hello = matches!(&hello, Ok(Some(Ok(Message::Text(t)))) if serde_json::from_str::<Hello>(t).is_ok_and(|h| h.space == HELLO));
    if !said_hello {
        let _ = sink.close().await;
        return;
    }
    let welcome = Welcome {
        space: HELLO.into(),
        protocol: space_mobile::MOBILE_PROTOCOL,
        build: space_core::build_info::current().version.clone(),
        update_ready: hub.server().is_some_and(|s| s.update_ready()),
    };
    if sink.send(Message::text(serde_json::to_string(&welcome).unwrap_or_default())).await.is_err() {
        return;
    }
    hub.conns.lock().unwrap().push(conn.clone());

    let last_heard = Arc::new(Mutex::new(Instant::now()));
    // What goes out, and the pings.
    let writer = {
        let (conn, last_heard) = (conn.clone(), last_heard.clone());
        tokio::spawn(async move {
            let mut ping = tokio::time::interval(PING_EVERY);
            loop {
                tokio::select! {
                    message = outbox.recv() => match message {
                        Some(m) => if sink.send(m).await.is_err() { break },
                        None => break,
                    },
                    _ = ping.tick() => {
                        if last_heard.lock().unwrap().elapsed() > GONE_AFTER || sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                            break;
                        }
                    }
                    _ = conn.close.notified() => break,
                }
            }
            let _ = sink.close().await;
            conn.close();
        })
    };
    // Changes, gathered.
    let flusher = {
        let (conn, hub) = (conn.clone(), hub.clone());
        tokio::spawn(async move {
            loop {
                conn.wake.notified().await;
                tokio::time::sleep(COALESCE).await;
                if conn.closed.load(Ordering::SeqCst) {
                    break;
                }
                conn.flush(&hub);
            }
        })
    };
    // What comes in.
    loop {
        let next = tokio::select! {
            m = source.next() => m,
            _ = conn.close.notified() => None,
        };
        let Some(Ok(message)) = next else { break };
        *last_heard.lock().unwrap() = Instant::now();
        let text = match message {
            Message::Text(t) => t.to_string(),
            Message::Close(_) => break,
            _ => continue,
        };
        let Ok(request) = serde_json::from_str::<Value>(&text) else {
            conn.send(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "not JSON" } }));
            continue;
        };
        let (conn, hub) = (conn.clone(), hub.clone());
        tokio::spawn(async move {
            let id = request.get("id").cloned().unwrap_or(Value::Null);
            let method = request.get("method").and_then(Value::as_str).unwrap_or_default().to_string();
            let params = request.get("params").cloned().unwrap_or(Value::Null);
            let result = hub.handle(&conn, &method, params).await;
            let reply = match result {
                Ok(value) => json!({ "jsonrpc": "2.0", "id": id, "result": value }),
                Err((code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
            };
            conn.send(reply);
            // Its view went out: changes to it may follow.
            if method == protocol::OPEN
                && let Some(thread) = request["params"]["threadId"].as_str()
            {
                conn.ready(thread);
            }
        });
    }
    conn.close();
    flusher.abort();
    let _ = writer.await;
    hub.conns.lock().unwrap().retain(|c| !Arc::ptr_eq(c, &conn));
    hub.disconnected();
}

fn refuse(status: u16, why: &str) -> ErrorResponse {
    let mut r = ErrorResponse::new(Some(why.to_string()));
    *r.status_mut() = tokio_tungstenite::tungstenite::http::StatusCode::from_u16(status).unwrap_or_default();
    r
}
