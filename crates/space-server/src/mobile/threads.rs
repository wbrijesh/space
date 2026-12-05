//! What a phone can do, and what it's shown: the thread list, a thread's view, and sending,
//! stopping, answering and changing a thread. Everything goes through the server as the app's
//! own calls do, so the app sees it as it happens (its sessions, queues and summaries).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;
use space_core::protocol::ConfigureSession;
use space_core::protocol::service::ThreadMeta;
use space_core::remote::Queued;
use space_core::{PermissionDecision, SessionEvent, SessionState, TranscriptItem, UserInput, format, sidebar};
use space_mobile::protocol::{self as p, codes};
use space_mobile::view::{self, Facts, QueuedMessage, ThreadView};

use super::attachments::Kept;
use super::conn::Conn;
use super::devices::PairOutcome;
use super::{Hub, now_ms};

type Answer = Result<Value, (i64, String)>;

fn args<T: DeserializeOwned>(params: Value) -> Result<T, (i64, String)> {
    serde_json::from_value(params).map_err(|e| (-32602, format!("invalid params: {e}")))
}

fn ok(value: impl serde::Serialize) -> Answer {
    serde_json::to_value(value).map_err(|e| (-32603, e.to_string()))
}

fn cant(why: impl std::fmt::Display) -> (i64, String) {
    (codes::CANT_NOW, why.to_string())
}

/// The phone this connection signed in as.
fn device(conn: &Conn) -> Result<String, (i64, String)> {
    conn.device_id().ok_or_else(|| (codes::NOT_SIGNED_IN, "pair or sign in first".into()))
}

/// What names a thread whose first message is `text` (or only attachments).
fn first_line(text: &str, kept: &[Kept]) -> String {
    if !text.trim().is_empty() {
        return text.to_string();
    }
    match kept.first() {
        Some(Kept::Image(i)) => i.name.clone().unwrap_or_else(|| "Picture".into()),
        Some(Kept::Text(_)) => "Pasted text".into(),
        Some(Kept::File(f)) => f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "File".into()),
        None => "New thread".into(),
    }
}

fn no_thread(id: &str) -> (i64, String) {
    (codes::NO_THREAD, format!("no thread {id}"))
}

impl Hub {
    pub(super) async fn handle(self: &Arc<Self>, conn: &Arc<Conn>, method: &str, params: Value) -> Answer {
        match method {
            p::PAIR => return self.pair(conn, args(params)?),
            p::SIGN_IN => return self.sign_in(conn, args(params)?),
            _ if !conn.signed_in() => return Err((codes::NOT_SIGNED_IN, "pair or sign in first".into())),
            _ => {}
        }
        self.touch();
        match method {
            p::THREADS => {
                conn.listing();
                self.metas().await;
                ok(self.thread_list(conn))
            }
            p::OPEN => {
                let p::ThreadRef { thread_id } = args(params)?;
                self.seen(conn, &thread_id);
                ok(self.open(conn, &thread_id).await?)
            }
            p::CLOSE => {
                let p::ThreadRef { thread_id } = args(params)?;
                conn.close_thread(&thread_id);
                self.seen(conn, &thread_id);
                self.update_watching();
                ok(())
            }
            p::NEW_THREAD => {
                let p::NewThreadParams { project } = args(params)?;
                ok(self.new_thread(&project)?)
            }
            p::SEND => ok(self.send(conn, args(params)?).await?),
            p::STOP => {
                let p::ThreadRef { thread_id } = args(params)?;
                ok(self.stop(&thread_id)?)
            }
            p::UNQUEUE => {
                let p::UnqueueParams { thread_id, message_id } = args(params)?;
                self.unqueue(&thread_id, &message_id);
                ok(())
            }
            p::ANSWER => ok(self.answer(args(params)?)?),
            p::UPDATE => ok(self.update(args(params)?).await?),
            p::CONFIGURE => ok(self.configure(args(params)?).await?),
            p::PROJECTS => ok(self.projects().await),
            p::SEARCH => ok(self.search(args(params)?).await?),
            p::PING => ok(()),
            p::APPLY_UPDATE => ok(self.apply_update(args(params)?)?),
            p::UPLOAD_START => {
                let params: p::UploadStart = args(params)?;
                self.meta(&params.thread_id).ok_or_else(|| no_thread(&params.thread_id))?;
                ok(self.attachments.start(&device(conn)?, params)?)
            }
            p::UPLOAD_CHUNK => ok(self.attachments.chunk(&device(conn)?, args(params)?)?),
            p::UPLOAD_FINISH => {
                let p::UploadRef { upload_id } = args(params)?;
                let server = self.server().ok_or_else(|| cant("Space is quitting"))?;
                let dir = move |thread: String| -> futures::future::BoxFuture<'static, PathBuf> {
                    Box::pin(async move { server.host().thread_attachments_dir(&thread).await })
                };
                ok(self.attachments.finish(&device(conn)?, &upload_id, dir).await?)
            }
            p::FETCH => {
                let params: p::FetchParams = args(params)?;
                let state = conn.state_of(&params.thread_id).ok_or_else(|| cant("Open the thread first."))?;
                ok(self.attachments.fetch(&state.items, &params).await?)
            }
            other => Err((-32601, format!("no method {other}"))),
        }
    }

    fn pair(&self, conn: &Conn, params: p::PairParams) -> Answer {
        let outcome = self.devices.lock().unwrap().pair(&params.code, &params.device_name, now_ms());
        match outcome {
            PairOutcome::Paired(device, token) => {
                tracing::info!("paired a phone: {}", device.name);
                *conn.device.lock().unwrap() = Some(device);
                self.touch();
                self.changed();
                ok(p::Paired { token, mac_name: mac_name() })
            }
            PairOutcome::BadCode => Err((codes::BAD_CODE, "That code isn't right, or it expired.".into())),
            PairOutcome::SlowDown => Err((codes::SLOW_DOWN, "Too many tries. Wait a minute, then show a new code on your computer.".into())),
        }
    }

    fn sign_in(&self, conn: &Conn, params: p::SignInParams) -> Answer {
        let device = self.devices.lock().unwrap().sign_in(&params.token, now_ms());
        let Some(device) = device else {
            return Err((codes::UNKNOWN_DEVICE, "This phone isn't paired with this computer.".into()));
        };
        *conn.device.lock().unwrap() = Some(device);
        self.touch();
        self.changed();
        let update = self.mac_update();
        conn.update_shown(update.clone());
        ok(p::SignedIn { mac_name: mac_name(), agent: self.offer(), update })
    }

    /// Switch the Mac to its new build, if it's still the one the phone showed.
    fn apply_update(&self, params: p::ApplyUpdateParams) -> Result<(), (i64, String)> {
        let server = self.server().ok_or_else(|| cant("Space is quitting."))?;
        let ready = self.mac_update().is_some_and(|u| u.version == params.version && u.stage == p::UpdateStage::Ready);
        if !ready {
            return Err(cant(format!("Space {} isn't ready to switch to any more.", params.version)));
        }
        tracing::info!("a phone asked to switch to Space {}", params.version);
        server.apply_update(crate::Apply { when_idle: params.when_idle, from_phone: true });
        Ok(())
    }

    fn offer(&self) -> p::AgentOffer {
        let models = self.models.lock().unwrap().clone();
        p::AgentOffer {
            models: models.iter().map(|m| p::Choice { id: m.id.clone(), label: format::model_label(&m.id, Some(m)) }).collect(),
            efforts: self.efforts.lock().unwrap().iter().map(|l| p::Choice { id: l.clone(), label: format::effort_label(l) }).collect(),
        }
    }

    /// A phone went: Settings shows it's not connected, and nobody looks at its threads.
    pub(super) fn disconnected(&self) {
        self.update_watching();
        self.changed();
    }

    fn update_watching(&self) {
        if let Some(server) = self.server() {
            server.update_watching();
        }
    }

    // ----- the list ----------------------------------------------------------------------------

    /// The sidebar for phone connection `conn` (its row icons say what's new since it last had
    /// each thread open).
    pub(super) fn thread_list(&self, conn: &Conn) -> p::ThreadList {
        let Some(server) = self.server() else { return Default::default() };
        let metas: Vec<ThreadMeta> = self.metas.lock().unwrap().values().filter(|m| m.side_of.is_none()).cloned().collect();
        let device = conn.device_id();
        let row = |m: &ThreadMeta| {
            let sessions = server.thread_sessions(&m.id);
            let activity = self.activity.lock().unwrap();
            let working = sessions.iter().any(|s| s.is_running()) || self.starting.lock().unwrap().contains(&m.id);
            let paused = sessions.iter().any(|s| activity.paused(s.id(), s.is_running()));
            let shown = conn.has_open(&m.id);
            let unread = device.as_deref().is_some_and(|d| activity.unread(d, &m.id));
            p::ThreadRow {
                id: m.id.clone(),
                title: m.title.clone(),
                pinned: m.pinned_ms.is_some(),
                done_ms: m.done_ms,
                icon: super::activity::icon(paused, shown, working, sessions.iter().any(|s| self.waiting_in(s.id())), unread, activity.failed(&m.id)),
            }
        };
        let projects: Vec<PathBuf> = metas.iter().map(|m| self.project_of(Path::new(&m.project))).collect();
        let home = format::dirs_home();
        let lay = |done: bool| {
            let items: Vec<sidebar::Item<String>> = metas
                .iter()
                .zip(&projects)
                .filter(|(m, _)| m.done_ms.is_some() == done)
                .map(|(m, project)| sidebar::Item {
                    key: m.id.clone(),
                    pinned: m.pinned_ms.is_some() && !done,
                    at_ms: if done { m.done_ms.unwrap_or(0) } else { m.created_ms },
                    project,
                })
                .collect();
            sidebar::rows(&items, &sidebar::Layout { home: home.as_deref(), pinned_section: !done, ..Default::default() })
        };
        let by_id = |id: &str| metas.iter().find(|m| m.id == id);
        let mut list = p::ThreadList::default();
        for (done, rows) in [(false, lay(false)), (true, lay(true))] {
            for r in rows {
                match r {
                    sidebar::Row::PinnedHeader => {}
                    sidebar::Row::Project(h) => {
                        let group = p::ProjectGroup { path: h.root.display().to_string(), name: h.name, parent: h.parent, threads: Vec::new() };
                        if done { list.done.push(group) } else { list.inbox.push(group) }
                    }
                    sidebar::Row::Thread { key, in_pinned, .. } => {
                        let Some(row) = by_id(&key).map(row) else { continue };
                        let groups = if done { &mut list.done } else { &mut list.inbox };
                        match groups.last_mut() {
                            Some(group) if !in_pinned => group.threads.push(row),
                            _ => list.pinned.push(row),
                        }
                    }
                }
            }
        }
        list
    }

    /// The saved threads matching `query`, grouped as the list is, the inbox's before done ones
    /// in each project.
    async fn search(&self, params: p::SearchParams) -> Result<p::SearchResults, (i64, String)> {
        let server = self.server().ok_or_else(|| cant("Space is quitting"))?;
        let hits = server.search_threads(&params.query, params.done).await.map_err(|e| cant(format!("{e:#}")))?;
        let metas = self.metas().await;
        // An inbox thread sorts above every done one: its time with the top bit set.
        const INBOX: u64 = 1 << 63;
        let found: Vec<(&space_core::search::ThreadHit, &ThreadMeta, PathBuf)> = hits
            .iter()
            .filter_map(|h| metas.get(&h.thread_id).map(|m| (h, m, self.project_of(Path::new(&m.project)))))
            .collect();
        let items: Vec<sidebar::Item<String>> = found
            .iter()
            .map(|(h, m, project)| sidebar::Item {
                key: h.thread_id.clone(),
                pinned: false,
                at_ms: if m.done_ms.is_some() { m.created_ms & !INBOX } else { INBOX | m.created_ms },
                project,
            })
            .collect();
        let home = format::dirs_home();
        let mut results = p::SearchResults::default();
        for row in sidebar::rows(&items, &sidebar::Layout { home: home.as_deref(), ..Default::default() }) {
            match row {
                sidebar::Row::Project(h) => results.groups.push(p::SearchGroup { path: h.root.display().to_string(), name: h.name, parent: h.parent, threads: Vec::new() }),
                sidebar::Row::Thread { key, .. } => {
                    let Some((hit, meta, _)) = found.iter().find(|(h, _, _)| h.thread_id == key) else { continue };
                    if let Some(group) = results.groups.last_mut() {
                        group.threads.push(p::SearchRow { id: key, title: meta.title.clone(), done: meta.done_ms.is_some(), snippet: hit.hit.snippet.clone() });
                    }
                }
                sidebar::Row::PinnedHeader => {}
            }
        }
        Ok(results)
    }

    /// The phone on `conn` has seen what `thread` said so far (it opened it, or left it).
    fn seen(&self, conn: &Conn, thread: &str) {
        if let Some(device) = conn.device_id() {
            self.activity.lock().unwrap().seen(&device, thread, now_ms());
        }
    }

    /// The project folder `dir` is in ([`format::project_of`]), worked out once per folder.
    fn project_of(&self, dir: &Path) -> PathBuf {
        self.projects_of.lock().unwrap().entry(dir.to_path_buf()).or_insert_with(|| format::project_of(dir)).clone()
    }

    async fn projects(&self) -> Vec<p::Project> {
        let mut metas: Vec<ThreadMeta> = self.metas().await.into_values().collect();
        metas.sort_by_key(|m| std::cmp::Reverse(m.updated_ms));
        let mut seen = std::collections::HashSet::new();
        let home_project = self.server().map(|s| s.host().project_dir().to_path_buf());
        metas
            .iter()
            .map(|m| PathBuf::from(&m.project))
            .chain(home_project)
            .filter(|p| p.is_dir() && seen.insert(p.clone()))
            .map(|p| p::Project { path: p.display().to_string(), label: format::abbreviate_home(&p), name: format::dir_name(&p) })
            .collect()
    }

    // ----- a thread ----------------------------------------------------------------------------

    /// What a thread shows on the phone now.
    pub(super) fn view(&self, id: &str, state: &SessionState) -> ThreadView {
        let meta = self.meta(id).unwrap_or_else(|| ThreadMeta { id: id.into(), ..Default::default() });
        let server = self.server();
        let queued = server
            .as_ref()
            .map(|s| s.queued_for(id))
            .unwrap_or_default()
            .into_iter()
            .map(|q| QueuedMessage { id: q.id, text: q.input.text })
            .collect();
        let models = self.models.lock().unwrap().clone();
        let project = PathBuf::from(&meta.project);
        let facts = Facts {
            id,
            title: Some(meta.title.as_str()),
            titled: meta.titled || meta.renamed,
            project: &project,
            pinned: meta.pinned_ms.is_some(),
            done: meta.done_ms.is_some(),
            queued,
            starting: self.starting.lock().unwrap().contains(id),
            problem: self.problems.lock().unwrap().get(id).cloned(),
            models: &models,
            files: &self.attachments,
        };
        view::thread_view(state, &facts)
    }

    async fn open(self: &Arc<Self>, conn: &Arc<Conn>, id: &str) -> Result<ThreadView, (i64, String)> {
        let server = self.server().ok_or_else(|| cant("Space is quitting"))?;
        // Made on a phone and not sent yet: nothing to read.
        if self.fresh.lock().unwrap().contains_key(id) {
            conn.begin_open(id, false);
            self.update_watching();
            return conn.opened(id, &[], |s| self.view(id, s)).ok_or_else(|| no_thread(id));
        }
        conn.begin_open(id, true);
        match server.host().open_thread(id).await {
            Ok((meta, events)) => {
                if !meta.project.is_empty() && self.meta(id).is_none() {
                    self.metas.lock().unwrap().insert(id.to_string(), meta);
                }
                // A turn cut short (the agent's gone) ends as cancelled, as on the Mac.
                let mut events = events;
                if server.thread_sessions(id).is_empty() {
                    let state = super::reduce(&events);
                    if state.running || state.pending_permission().is_some() {
                        events.push(SessionEvent::turn_ended("cancelled"));
                    }
                }
                self.update_watching();
                conn.opened(id, &events, |s| self.view(id, s)).ok_or_else(|| no_thread(id))
            }
            Err(e) => {
                conn.close_thread(id);
                tracing::info!("a phone couldn't open thread {id}: {e:#}");
                Err(no_thread(id))
            }
        }
    }

    fn new_thread(&self, project: &str) -> Result<p::ThreadRow, (i64, String)> {
        let path = PathBuf::from(project);
        if !path.is_dir() {
            return Err(cant(format!("{project} isn't a folder on this computer")));
        }
        let now = now_ms();
        let meta = ThreadMeta {
            id: space_core::new_thread_id(),
            title: "New thread".into(),
            project: path.display().to_string(),
            created_ms: now,
            updated_ms: now,
            ..Default::default()
        };
        self.fresh.lock().unwrap().insert(meta.id.clone(), meta.clone());
        Ok(p::ThreadRow { id: meta.id, title: meta.title, pinned: false, done_ms: None, icon: p::RowIcon::None })
    }

    async fn send(self: &Arc<Self>, conn: &Arc<Conn>, params: p::SendParams) -> Result<p::Sent, (i64, String)> {
        let p::SendParams { thread_id: id, message_id, text, attachments } = params;
        let attachments = attachments.unwrap_or_default();
        if text.trim().is_empty() && attachments.is_empty() {
            return Err(cant("The message is empty."));
        }
        let server = self.server().ok_or_else(|| cant("Space is quitting"))?;
        // One message at a time per thread while its session is made; a message sent again
        // (its answer was lost) isn't sent twice.
        let gate = self.gates.lock().unwrap().entry(id.clone()).or_default().clone();
        let _turn = gate.lock().await;
        if let Some(queued) = self.sent.lock().unwrap().get(&id).and_then(|s| s.iter().find(|(m, _)| m == &message_id)).map(|(_, q)| *q) {
            return Ok(p::Sent { queued });
        }
        if conn.state_of(&id).is_some_and(|s| s.items.iter().any(|i| matches!(i, TranscriptItem::User { id: Some(m), .. } if m == &message_id))) {
            return Ok(p::Sent { queued: false });
        }
        let mut meta = self.meta(&id).ok_or_else(|| no_thread(&id))?;
        // What it carries, all uploaded for this thread (checked before anything starts).
        let kept = self.attachments.claim(&device(conn)?, &id, &attachments)?;
        // Writing in a done thread reopens it, as on the Mac.
        if meta.done_ms.is_some() {
            meta.done_ms = None;
            self.save_meta(meta.clone(), true);
        }
        let first = self.fresh.lock().unwrap().contains_key(&id);
        let session = match server.thread_sessions(&id).into_iter().next() {
            Some(s) => s,
            None => {
                self.starting.lock().unwrap().insert(id.clone());
                self.problems.lock().unwrap().remove(&id);
                self.thread_changed(&id);
                self.list_changed();
                let made = server.session_for_thread(&meta, conn.state_of(&id).as_ref(), first).await;
                self.starting.lock().unwrap().remove(&id);
                self.list_changed();
                match made {
                    Ok(s) => s,
                    Err(e) => {
                        let why = format!("Couldn't start the agent: {e:#}");
                        self.problems.lock().unwrap().insert(id.clone(), why.clone());
                        self.thread_changed(&id);
                        return Err(cant(why));
                    }
                }
            }
        };
        // In use from now (and, if this is its first message, started now): saved before the
        // message goes, so its events are kept from the first one, and the Mac's sidebar follows.
        let now = now_ms();
        meta.session_id = Some(session.id().to_string());
        meta.updated_ms = now;
        meta.last_sent_ms = Some(now);
        if first {
            meta.created_ms = now;
            meta.title = format::truncate_chars(&format::one_line(&first_line(&text, &kept)), 120);
        }
        self.save_meta(meta.clone(), true);
        if first {
            self.name_thread(&id, session.id(), &first_line(&text, &kept));
        }
        let mut input = UserInput { text, id: Some(message_id.clone()), ..Default::default() };
        for k in kept {
            match k {
                Kept::Image(i) => input.images.push(i),
                Kept::Text(t) => input.texts.push(t),
                Kept::File(f) => input.attachments.push(f),
            }
        }
        self.attachments.claimed(&attachments);
        let queued = session.is_running();
        if queued {
            server.enqueue(session.id(), Queued { id: message_id.clone(), input });
        } else {
            tokio::spawn(async move {
                // A failure ends the turn with the error, which the thread shows.
                let _ = session.prompt_with(input).await;
            });
        }
        let mut sent = self.sent.lock().unwrap();
        let list = sent.entry(id).or_default();
        list.push((message_id, queued));
        if list.len() > 100 {
            list.remove(0);
        }
        Ok(p::Sent { queued })
    }

    /// Ask the titles plugin to name a thread made on a phone, after its first message.
    fn name_thread(self: &Arc<Self>, id: &str, session_id: &str, first: &str) {
        let (hub, id, session_id, first) = (self.clone(), id.to_string(), session_id.to_string(), first.to_string());
        tokio::spawn(async move {
            let Some(server) = hub.server() else { return };
            let Some(title) = server.host().generate_title(&session_id, &first, space_core::TITLE_TIMEOUT).await else { return };
            // Renamed meanwhile: that name stays.
            let Some(mut meta) = hub.meta(&id).filter(|m| !m.renamed) else { return };
            meta.title = title.clone();
            meta.titled = true;
            hub.save_meta(meta, true);
            server.host().thread_renamed(&session_id, &title);
        });
    }

    fn stop(&self, id: &str) -> Result<Vec<QueuedMessage>, (i64, String)> {
        let server = self.server().ok_or_else(|| cant("Space is quitting"))?;
        // What waited comes back to the phone's composer, as on the Mac.
        let mut returned = Vec::new();
        for session in server.thread_sessions(id) {
            returned.extend(server.take_queue(session.id()).into_iter().map(|q| QueuedMessage { id: q.id, text: q.input.text }));
            if let Err(e) = session.cancel() {
                tracing::warn!("stopping a turn from a phone: {e:#}");
            }
        }
        self.thread_changed(id);
        Ok(returned)
    }

    fn unqueue(&self, id: &str, message_id: &str) {
        if let Some(server) = self.server() {
            for session in server.thread_sessions(id) {
                server.unqueue(session.id(), message_id);
            }
        }
    }

    fn answer(&self, params: p::AnswerParams) -> Result<(), (i64, String)> {
        let server = self.server().ok_or_else(|| cant("Space is quitting"))?;
        let decision = params.option_id.map_or(PermissionDecision::Cancelled, PermissionDecision::Selected);
        // The request must still wait in one of the thread's sessions (an agent's request ids
        // start again when it restarts).
        let session = server
            .thread_sessions(&params.thread_id)
            .into_iter()
            .find(|s| self.waiting.lock().unwrap().get(s.id()).is_some_and(|w| w.contains(&params.request_id)))
            .ok_or_else(|| cant("That request was already answered."))?;
        session.resolve_permission(params.request_id, decision).map_err(cant)
    }

    async fn update(&self, params: p::UpdateParams) -> Result<(), (i64, String)> {
        self.metas().await;
        let mut meta = self.meta(&params.thread_id).ok_or_else(|| no_thread(&params.thread_id))?;
        if self.fresh.lock().unwrap().contains_key(&meta.id) {
            return Err(cant("Send a message first."));
        }
        let now = now_ms();
        if let Some(pinned) = params.pinned {
            meta.pinned_ms = pinned.then(|| meta.pinned_ms.unwrap_or(now));
        }
        if let Some(title) = params.title.as_deref().map(format::one_line).map(|t| format::truncate_chars(t.trim(), 200)).filter(|t| !t.is_empty()) {
            meta.title = title.clone();
            meta.renamed = true;
            if let Some(server) = self.server() {
                for s in server.thread_sessions(&meta.id) {
                    server.host().thread_renamed(s.id(), &title);
                }
            }
        }
        if let Some(done) = params.done {
            if done && meta.done_ms.is_none() {
                meta.done_ms = Some(now);
                // Done stops its turn, as on the Mac.
                self.stop(&meta.id)?;
            } else if !done {
                meta.done_ms = None;
            }
        }
        self.save_meta(meta, true);
        Ok(())
    }

    async fn configure(&self, params: p::ConfigureParams) -> Result<(), (i64, String)> {
        let server = self.server().ok_or_else(|| cant("Space is quitting"))?;
        let session = server.thread_sessions(&params.thread_id).into_iter().next().ok_or_else(|| cant("Send a message first: the thread isn't loaded."))?;
        let provider = params.model.as_ref().and_then(|id| self.models.lock().unwrap().iter().find(|m| &m.id == id).map(|m| m.provider.clone()));
        let request = ConfigureSession { provider, model: params.model, thinking_level: params.effort, ..Default::default() };
        session.configure(request).await.map(|_| ()).map_err(cant)
    }

    /// Save a thread's summary, tell phones and (`tell_apps`) the Mac's app.
    pub(super) fn save_meta(&self, meta: ThreadMeta, tell_apps: bool) {
        let Some(server) = self.server() else { return };
        server.host().save_thread_meta(meta.clone());
        if tell_apps {
            server.tell_apps_meta(&meta);
        }
        self.meta_saved(meta);
    }
}

/// This Mac's name ("Brijesh's MacBook Pro").
fn mac_name() -> String {
    std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Computer".into())
}
