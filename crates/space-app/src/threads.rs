//! Threads: their state, applying session events, sessions and the message queue (a message
//! sent before its session exists waits on the thread). Saving and reopening them is in
//! [`crate::persist`].

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

use gpui::*;
use space_client::{AgentHandle, Session};
use space_core::protocol::ConfigureSession;
use space_core::protocol::service::ThreadMeta;
use space_core::{PlanEntry, PluginStatus, SessionEvent, SessionState, TranscriptItem};
use space_ui::format;

use crate::app::{SeedThread, SpaceApp};
use crate::attach::{DraftImage, thread_attachments_dir};
use crate::images::Prepared;
use crate::paste::Paste;
use crate::settings::ModelRef;

/// One conversation with the agent (an ACP session once it has been created).
pub struct Thread {
    pub key: u64,
    /// Stable id: the saved thread's folder name.
    pub id: String,
    /// When its first message was sent: the thread's start, which orders it in the sidebar.
    /// Until then, when it was made (it isn't listed while nothing's been sent).
    pub created_ms: u64,
    /// When you last sent a message in it: the sidebar's date section. 0 until one is sent.
    pub last_sent_ms: u64,
    /// The summary last saved (or read from disk); `None` until the thread is first saved.
    pub meta: Option<ThreadMeta>,
    /// A save was asked for while the thread was loading.
    pub save_again: bool,
    /// A session an earlier app left open on the server, attached once the thread has loaded.
    pub adopted: Option<Session>,
    /// A saved thread whose events haven't been read yet (they are when it's opened).
    pub unloaded: bool,
    pub loading: bool,
    /// The title the `session-title` plugin gave it; until then (or without one) the first line
    /// of the first message.
    pub name: Option<String>,
    /// You renamed it (⌘R): `name` is yours, and a generated title doesn't replace it.
    pub renamed: bool,
    /// When you pinned it (Unix ms): listed at the top of the sidebar.
    pub pinned_ms: Option<u64>,
    /// A done thread opened to read (when it was marked done): it stays done and under Done, isn't
    /// listed, and goes when you leave it. Sending a message reopens it.
    pub done_ms: Option<u64>,
    /// The agent session to load to continue a saved conversation.
    pub resume: Option<String>,
    pub cwd: PathBuf,
    /// The project it's in ([`format::project_of`] its folder): its group in the
    /// sidebar. Worked out when the thread is made (each launch, for saved ones).
    pub project: PathBuf,
    pub branch: Option<String>,
    /// Something it ran may have switched the branch (a tool call finished, the turn ended): the
    /// app reads it again, off the main thread (`SpaceApp::reread_branch`).
    pub branch_stale: bool,
    pub session: Option<Session>,
    pub state: SessionState,
    /// `session/new` is in flight.
    pub creating: bool,
    /// Creating the session failed.
    pub error: Option<String>,
    /// Turns that finished (or need input) while the thread was not selected.
    pub unread: usize,
    pub draft: String,
    pub attachments: Vec<PathBuf>,
    /// ↑/↓ through the sent messages.
    pub recall: crate::recall::Recall,
    /// Images in the draft, in order.
    pub images: Vec<DraftImage>,
    /// Long pastes in the draft, in order.
    pub pastes: Vec<Paste>,
    /// Text quoted from the transcript into the draft.
    pub quote: Option<String>,
    /// Where the thread's sent images are kept (from the session store; known once a session
    /// was created).
    pub attachments_dir: Option<PathBuf>,
    /// Message sent before the session existed; sent once it does.
    pub queued: Option<Queued>,
    /// Messages typed while the agent works, in order (see `queue`).
    pub pending: Vec<crate::queue::Pending>,
    /// Messages the server was seen holding in this thread's queue (see `phone`).
    pub server_queued: HashSet<String>,
    /// The turn was stopped: its queued messages go back into the composer when it's shown.
    pub restore_pending: bool,
    /// Permission mode picked for this thread (a `permission-modes` id); `None`: the default
    /// for new threads. Applied to every session the thread gets.
    pub mode: Option<String>,
    /// Modes that need confirming and were confirmed in this thread.
    pub confirmed: HashSet<String>,
    /// This turn already counted a paused tool call as unread.
    paused_seen: bool,
    /// Expanded thought/tool items (transcript indices).
    pub expanded: HashSet<usize>,
    /// Work sections opened or folded by hand (see `space_ui::components::turns`); in memory
    /// only.
    pub sections: space_ui::components::turns::SectionOverrides,
    /// The plan strip above the composer is open.
    pub plan_open: bool,
    thought_started: HashMap<usize, Instant>,
    pub thought_secs: HashMap<usize, u64>,
    /// A side chat: the thread it's beside (see `side_chat`).
    pub side_of: Option<u64>,
    /// Told to the agent with the next message: the folder was switched to another branch
    /// from the Changes view (see `changes`).
    pub branch_note: Option<String>,
    /// Going back to an earlier message (see `rewind`): what undoes each rewind, the last one
    /// last; what waits for the turn to stop or the session to load; one under way; the
    /// rewound message on its way into the composer, and the composer as it was before it.
    pub undo: Vec<crate::rewind::UndoEntry>,
    pub waiting: Option<crate::rewind::Waiting>,
    pub rewinding: bool,
    pub to_composer: Option<Outgoing>,
    pub composer_undo: Option<(String, usize, usize, usize, Option<String>, String)>,
}

/// A message on its way: what the composer held when it was sent.
#[derive(Clone, Default)]
pub struct Outgoing {
    pub text: String,
    /// Text quoted from the transcript.
    pub quote: Option<String>,
    pub attachments: Vec<PathBuf>,
    pub images: Vec<Prepared>,
    pub pastes: Vec<Paste>,
    /// Its id (a UUID; empty until it's given one, when it's sent or queued).
    pub id: String,
}

impl Outgoing {
    /// The message as the agent gets it, once its images and pastes are saved.
    pub fn input(&self, images: Vec<space_core::ImageRef>, texts: Vec<space_core::TextRef>) -> space_core::UserInput {
        space_core::UserInput {
            text: self.text.clone(),
            quote: self.quote.clone(),
            attachments: self.attachments.clone(),
            images,
            texts,
            note: None,
            id: (!self.id.is_empty()).then(|| self.id.clone()),
        }
    }

    /// Give it an id unless it has one (it keeps it through the queue and a steer).
    pub fn with_id(mut self) -> Self {
        if self.id.is_empty() {
            self.id = space_core::new_message_id();
        }
        self
    }
}

/// A message waiting for the session to start.
pub type Queued = Outgoing;

impl Thread {
    /// A thread in `cwd`, looking its project and branch up on disk (tests; the app makes
    /// threads with `SpaceApp::make_thread`, from its caches).
    #[cfg(test)]
    pub(crate) fn new(key: u64, cwd: PathBuf) -> Self {
        let (project, branch) = (format::project_of(&cwd), format::git_branch(&cwd));
        Self::with_folder(key, cwd, project, branch)
    }

    /// A thread in `cwd`, whose project and branch are already known.
    pub(crate) fn with_folder(key: u64, cwd: PathBuf, project: PathBuf, branch: Option<String>) -> Self {
        Self {
            key,
            id: crate::persist::new_thread_id(),
            created_ms: crate::app::now_ms(),
            last_sent_ms: 0,
            meta: None,
            save_again: false,
            adopted: None,
            unloaded: false,
            loading: false,
            name: None,
            renamed: false,
            pinned_ms: None,
            done_ms: None,
            resume: None,
            branch,
            project,
            branch_stale: false,
            cwd,
            session: None,
            state: SessionState::default(),
            creating: false,
            error: None,
            unread: 0,
            draft: String::new(),
            attachments: Vec::new(),
            recall: Default::default(),
            images: Vec::new(),
            pastes: Vec::new(),
            quote: None,
            attachments_dir: None,
            queued: None,
            pending: Vec::new(),
            server_queued: HashSet::new(),
            restore_pending: false,
            mode: None,
            confirmed: HashSet::new(),
            paused_seen: false,
            expanded: HashSet::new(),
            sections: HashMap::new(),
            plan_open: false,
            thought_started: HashMap::new(),
            thought_secs: HashMap::new(),
            side_of: None,
            branch_note: None,
            undo: Vec::new(),
            waiting: None,
            rewinding: false,
            to_composer: None,
            composer_undo: None,
        }
    }

    /// Thoughts' timings from transcript index `at` on are gone (the transcript was cut there).
    pub(crate) fn forget_thoughts_from(&mut self, at: usize) {
        self.thought_started.retain(|ix, _| *ix < at);
        self.thought_secs.retain(|ix, _| *ix < at);
    }

    pub fn is_empty(&self) -> bool {
        self.state.items.is_empty() && self.queued.is_none() && self.meta.is_none()
    }

    /// When it started, for the sidebar: its first message's time, or now while that's on its way
    /// (waiting for the agent to start).
    pub fn started_ms(&self) -> u64 {
        if self.last_sent_ms == 0 { crate::app::now_ms() } else { self.created_ms }
    }

    /// Something is in its composer (its text as last left; the shown thread's is the input's).
    pub fn has_draft(&self) -> bool {
        !self.draft.trim().is_empty() || !self.attachments.is_empty() || !self.images.is_empty() || !self.pastes.is_empty() || self.quote.is_some()
    }

    /// The plan shown above the composer: the latest one, while it's from the last turn or has
    /// steps still to do.
    pub fn shown_plan(&self) -> Option<&[PlanEntry]> {
        space_core::sections::shown_plan(&self.state.items)
    }

    pub fn title(&self) -> String {
        self.name
            .clone()
            .or_else(|| format::thread_title(&self.state))
            .or_else(|| self.meta.as_ref().map(|m| m.title.clone()))
            .or_else(|| self.queued.as_ref().map(|q| format::truncate_chars(&format::one_line(&q.text), 120)))
            .unwrap_or_else(|| "New thread".into())
    }

    /// The session can take a prompt now.
    pub fn live_session(&self) -> Option<&Session> {
        self.session.as_ref().filter(|s| s.agent().is_running())
    }

    pub(crate) fn apply(&mut self, event: &SessionEvent) {
        // A thread starts with its first message, and is in use when you send one (here or on
        // the phone; read again as a saved thread opens).
        if let SessionEvent::UserMessage { at_ms: Some(at), .. } = event {
            if !self.state.items.iter().any(|i| matches!(i, TranscriptItem::User { .. })) {
                self.created_ms = *at;
            }
            self.last_sent_ms = self.last_sent_ms.max(*at);
        }
        self.state.apply(event);
        let now = Instant::now();
        let last = self.state.items.len().checked_sub(1);
        match (last, self.state.items.last()) {
            (Some(ix), Some(TranscriptItem::Thought(_))) => {
                self.thought_started.entry(ix).or_insert(now);
            }
            _ => {
                for (ix, start) in &self.thought_started {
                    self.thought_secs.entry(*ix).or_insert_with(|| now.duration_since(*start).as_secs());
                }
            }
        }
        // The branch shown under the composer follows a `git switch` the agent ran.
        let tool_done = |s: Option<space_core::ToolStatus>| matches!(s, Some(space_core::ToolStatus::Completed | space_core::ToolStatus::Failed));
        if match event {
            SessionEvent::TurnEnded { .. } => true,
            SessionEvent::ToolCallUpdate(p) => tool_done(p.status),
            SessionEvent::ToolCall(c) => tool_done(Some(c.status)),
            _ => false,
        } {
            self.branch_stale = true;
        }
    }
}

impl SpaceApp {
    pub(crate) fn apply_session_event(&mut self, key: u64, event: &SessionEvent, cx: &mut Context<Self>) {
        if let SessionEvent::UserMessage { id: Some(id), steered: false, .. } = event {
            self.sent_from_queue(key, id);
        }
        if let SessionEvent::Status(status) = event {
            // What the agent offers, for the Settings page.
            if let Some(models) = &status.available_models {
                self.agent_models = Some(models.clone());
            }
            if let Some(levels) = &status.thinking_levels {
                self.agent_levels = Some(levels.clone());
            }
            if let Some(commands) = &status.commands {
                self.agent_commands = Some(commands.clone());
            }
        }
        // On the Settings page nothing is being watched.
        let selected = self.selected == Some(key) && !self.show_settings;
        let Some(thread) = self.thread_mut(key) else { return };
        thread.apply(event);
        if std::mem::take(&mut thread.branch_stale) {
            let cwd = thread.cwd.clone();
            self.reread_branch(cwd, cx);
        }
        if selected && matches!(event, SessionEvent::TurnEnded { .. }) && !self.transcript_scroll.is_following() {
            let thread = self.thread_mut(key).expect("thread exists");
            // Scrolled up while it ran: its last section stays open, so nothing moves under you.
            let user = thread.state.items.iter().rposition(|i| matches!(i, TranscriptItem::User { .. })).unwrap_or(0);
            let last = space_ui::components::turns::work_sections(&thread.state.items, false).into_iter().rfind(|s| s.start > user);
            if let Some(s) = last {
                thread.sections.entry(s.start).or_insert(true);
            }
        }
        if let SessionEvent::TurnEnded { stop_reason, .. } = event {
            self.note_written(key, cx);
            self.turn_ended_with_queue(key, stop_reason, cx);
            // A rewind or Undo waiting for the turn to stop.
            self.run_waiting(key, cx);
        }
        // The host saves the events; the summary (title, model, times) is the app's.
        if self.saving_threads() && matches!(event, SessionEvent::TurnEnded { .. }) {
            self.save_thread(key, cx);
        }
        let Some(thread) = self.thread_mut(key) else { return };
        // A tool call waiting for the guardrail counts once per turn (it may stay paused long).
        let paused = match event {
            SessionEvent::TurnStarted => {
                thread.paused_seen = false;
                false
            }
            SessionEvent::ToolCallHeld { reason: Some(_), .. } if !thread.paused_seen => {
                thread.paused_seen = true;
                true
            }
            _ => false,
        };
        let attention = paused
            || matches!(
                event,
                SessionEvent::TurnEnded { .. } | SessionEvent::PermissionRequested(_) | SessionEvent::Error { .. }
            );
        if !selected && attention && !matches!(event, SessionEvent::TurnEnded { stop_reason, .. } if stop_reason == "error") {
            thread.unread += 1;
        }
    }

    /// The thread goes on in a new agent session: a divider says so (and is saved, so going back
    /// knows the messages before it aren't in the new conversation).
    fn emit_new_session(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(thread) = self.thread_mut(key) else { return };
        thread.apply(&SessionEvent::NewSession);
        let id = thread.id.clone();
        self.host.record_event(&id, &SessionEvent::NewSession);
        self.save_thread(key, cx);
    }

    /// A thread in `cwd`, its project and branch from the caches (looked up on disk only for a
    /// folder never seen; saved threads' folders are looked up off the main thread at launch).
    pub(crate) fn make_thread(&self, key: u64, cwd: PathBuf) -> Thread {
        let project = self.project_of(&cwd);
        let branch = self.branch_cache.borrow_mut().entry(cwd.clone()).or_insert_with(|| format::git_branch(&cwd)).clone();
        Thread::with_folder(key, cwd, project, branch)
    }

    /// Read `cwd`'s branch again in the background (something run there may have switched it);
    /// every thread there shows it, under the composer.
    pub(crate) fn reread_branch(&mut self, cwd: PathBuf, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let dir = cwd.clone();
            let branch = cx.background_spawn(async move { format::git_branch(&dir) }).await;
            let _ = this.update(cx, |this, cx| {
                this.branch_cache.borrow_mut().insert(cwd.clone(), branch.clone());
                let mut changed = false;
                for t in this.threads.iter_mut().filter(|t| t.cwd == cwd && t.branch != branch) {
                    t.branch = branch.clone();
                    changed = true;
                }
                if changed {
                    this.regions().composer_changed(cx);
                }
            });
        })
        .detach();
    }

    pub(crate) fn add_thread(&mut self, cwd: PathBuf) -> u64 {
        let key = self.next_key;
        self.next_key += 1;
        let thread = self.make_thread(key, cwd);
        self.threads.push(thread);
        key
    }

    /// Start the agent plugin if it is not running; sessions are created once it is up.
    pub(crate) fn ensure_agent(&mut self, cx: &mut Context<Self>) {
        if self.agent_running() || self.agent_status == PluginStatus::Starting {
            return;
        }
        let Some(id) = self.agent_id.clone() else { return };
        self.agent_status = PluginStatus::Starting;
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            let result = host.start_agent(&id).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(agent) => {
                        this.rewind.agent_can = agent.can_rewind();
                        this.agent = Some(agent);
                        this.agent_status = PluginStatus::Running;
                        let woke = std::mem::take(&mut this.agent_asleep);
                        this.touch_agent();
                        this.create_pending_sessions(cx);
                        // Woken by writing: load the thread you're in now, not when you send.
                        if woke
                            && let Some(key) = this.selected
                            && this.thread(key).is_some_and(|t| t.session.is_none() && !t.creating && t.resume.is_some())
                        {
                            this.create_session(key, cx);
                        }
                    }
                    Err(e) => {
                        // The host's own status says whether it's waiting for something
                        // (`NotStarted`: it starts once that runs) or failed.
                        this.agent_status = this
                            .host
                            .status(&id)
                            .filter(|s| matches!(s, PluginStatus::NotStarted(_)))
                            .unwrap_or_else(|| PluginStatus::Crashed(format!("{e:#}")));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn create_pending_sessions(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<u64> = self
            .threads
            .iter()
            // A saved conversation gets its session when you write in it.
            .filter(|t| t.session.is_none() && !t.creating && t.error.is_none() && t.meta.is_none())
            .map(|t| t.key)
            .collect();
        for key in keys {
            self.create_session(key, cx);
        }
    }

    pub(crate) fn create_session(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(agent) = self.agent.clone().filter(AgentHandle::is_running) else {
            self.ensure_agent(cx);
            return;
        };
        let Some(thread) = self.thread(key) else { return };
        // A side chat follows its thread's session: it waits for one.
        let side_of = match thread.side_of {
            None => None,
            Some(main) => match self.main_session_id(main) {
                Some(id) => Some(id),
                None => {
                    if self.thread(main).is_some_and(|t| t.session.is_none() && !t.creating) {
                        self.create_session(main, cx);
                    }
                    return;
                }
            },
        };
        let defaults = self.session_defaults(thread);
        let host = self.host.clone();
        // Sessions are kept (and can be loaded) only with a session store.
        let can_load = agent.can_load_session() && self.saving_threads();
        // The thread went back to an earlier message: the next message goes on from a copy of
        // the conversation up to there. (A rewind waiting for the session loads it instead.)
        let fork = thread.state.fork.clone().filter(|_| agent.can_rewind() && thread.waiting.is_none() && thread.side_of.is_none());
        let Some(thread) = self.thread_mut(key) else { return };
        thread.creating = true;
        thread.error = None;
        // Continue the saved conversation (a new session when it can't be loaded).
        let resume = thread.resume.take().filter(|_| can_load && fork.is_none());
        let new_session = resume.is_none() && fork.is_none() && !thread.state.items.is_empty();
        let (cwd, id) = (thread.cwd.clone(), thread.id.clone());
        cx.spawn(async move |this, cx| {
            let attachments = host.thread_attachments_dir(&id).await;
            let _ = this.update(cx, |this, _| {
                if let Some(t) = this.thread_mut(key) {
                    t.attachments_dir = Some(attachments);
                }
            });
            let result = match (&resume, &side_of, &fork) {
                (_, None, Some(fork)) => agent.fork_session(fork, cwd, Some(&id)).await,
                (Some(session_id), Some(main), _) => agent.load_side_session(session_id, main, cwd, Some(&id)).await,
                (Some(session_id), None, _) => agent.load_session(session_id, cwd, Some(&id)).await,
                (None, Some(main), _) => agent.new_side_session(main, cwd, Some(&id)).await,
                (None, None, None) => agent.new_session_in(cwd, Some(&id)).await,
            };
            let session = match result {
                Ok(s) => s,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        let Some(t) = this.thread_mut(key) else { return };
                        t.creating = false;
                        if fork.is_some() {
                            // Not silently in a new conversation: say so, and keep the message.
                            t.error = Some(format!("Couldn't go back to that message: {e:#}"));
                        } else if resume.is_some() {
                            // The saved session is gone: go on in a new one.
                            tracing::warn!("loading the saved session failed: {e:#}");
                            this.create_session(key, cx);
                        } else {
                            t.error = Some(format!("{e:#}"));
                            if t.waiting.take().is_some() {
                                t.rewinding = false;
                            }
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                // The thread goes on in a new conversation: what came before isn't in it.
                if new_session {
                    this.emit_new_session(key, cx);
                }
                // Guards judge a loaded (or copied) session's calls with what the thread already shows.
                if (resume.is_some() || fork.is_some())
                    && let Some(t) = this.thread(key)
                {
                    session.seed_history(&t.state.items);
                }
                this.attach_session(key, session.clone(), cx);
            });
            if let Some(request) = defaults {
                apply_defaults(&session, request).await;
            }
            let _ = this.update(cx, |this, cx| {
                if let Some(t) = this.thread_mut(key) {
                    t.creating = false;
                    if let Some(q) = t.queued.take() {
                        this.prompt(key, q, cx);
                    }
                }
                // A rewind waiting for the session.
                this.run_waiting(key, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What a new session should be switched to: for a new thread, the defaults from
    /// Settings; for a thread whose agent exited, the model and level it was using.
    pub(crate) fn session_defaults(&self, thread: &Thread) -> Option<ConfigureSession> {
        // A new side chat: on its thread's model and level.
        let thread = match thread.side_of.and_then(|main| self.thread(main)) {
            Some(main) if thread.state.items.is_empty() && !main.state.items.is_empty() => main,
            _ => thread,
        };
        let request = if thread.state.items.is_empty() {
            let d = &self.settings.settings.new_threads;
            // A saved model the agent no longer offers: its default instead (Settings marks it
            // "unavailable").
            let offered = |m: &ModelRef| {
                self.agent_models.as_ref().is_none_or(|list| list.iter().any(|o| o.provider == m.provider && o.id == m.id))
            };
            let (provider, model) = d
                .model
                .clone()
                .filter(offered)
                .map_or((None, None), |ModelRef { provider, id }| (Some(provider), Some(id)));
            ConfigureSession { provider, model, thinking_level: d.thinking_level.clone(), ..Default::default() }
        } else {
            let s = &thread.state.status;
            ConfigureSession {
                provider: s.provider.clone(),
                model: s.model.clone(),
                thinking_level: s.thinking_level.clone(),
                ..Default::default()
            }
        };
        (request.model.is_some() || request.thinking_level.is_some()).then_some(request)
    }

    pub(crate) fn attach_session(&mut self, key: u64, session: Session, cx: &mut Context<Self>) {
        let sid = session.id().to_string();
        let Some(thread) = self.thread_mut(key) else { return };
        if thread.state.id.is_empty() {
            thread.state.id.clone_from(&sid);
        }
        thread.state.status.session_id.clone_from(&sid);
        thread.state.cwd.clone_from(&thread.cwd);
        thread.state.plugin_id = session.agent().plugin_id().to_string();
        thread.session = Some(session);
        self.session_threads.insert(sid.clone(), key);
        self.sync_session_modes();
        for event in self.orphans.remove(&sid).unwrap_or_default() {
            self.apply_session_event(key, &event, cx);
        }
        self.main_session_started(key, cx);
        cx.notify();
    }

    /// Open the launch threads (one empty thread when `seed` is empty). Prompts are queued
    /// and sent once the agent is up.
    pub(crate) fn seed_threads(&mut self, seed: Vec<SeedThread>, select: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let seed = if seed.is_empty() { vec![SeedThread::default()] } else { seed };
        let mut keys = Vec::new();
        let mut scrolled_up = Vec::new();
        for s in seed {
            let key = self.add_thread(s.cwd.unwrap_or_else(|| self.project_dir.clone()));
            let prepare = |paths: Vec<PathBuf>| -> Vec<Prepared> {
                paths.iter().filter_map(|p| crate::images::prepare_file(p).map_err(|e| tracing::warn!("{}: {e}", p.display())).ok()).collect()
            };
            let (images, drafts) = (prepare(s.images), prepare(s.draft_images));
            let first_id = self.next_image_id;
            self.next_image_id += drafts.len() as u64;
            if let Some(t) = self.thread_mut(key) {
                t.queued = s.prompt.map(|text| Queued { text, images, quote: s.quote, ..Default::default() });
                // Each goes when the turn before it ends.
                t.pending = s
                    .followups
                    .into_iter()
                    .map(|text| {
                        let message = Outgoing { text, ..Default::default() }.with_id();
                        crate::queue::Pending { id: message.id.clone(), message, when: crate::queue::When::Done }
                    })
                    .collect();
                t.quote = s.draft_quote;
                t.images = drafts.into_iter().zip(first_id..).map(|(p, id)| DraftImage::ready(id, p)).collect();
                t.draft = s.draft.unwrap_or_default();
                t.mode = s.mode;
                // Pinned in seed order, so the pinned section keeps the seed's order.
                t.pinned_ms = s.pinned.then_some(key);
            }
            keys.push(key);
            scrolled_up.push(s.scrolled_up);
        }
        let ix = select.filter(|i| *i < keys.len()).unwrap_or(keys.len() - 1);
        let key = keys.get(ix).copied();
        self.selected = key;
        if let Some(distance) = scrolled_up[ix] {
            self.transcript_scroll.scroll_up_from_bottom(px(distance));
        }
        if let Some(draft) = key.and_then(|k| self.thread(k)).map(|t| t.draft.clone()).filter(|d| !d.is_empty()) {
            self.input.update(cx, |s, cx| s.set_value(draft, window, cx));
        }
    }

    /// ⏎: send now, or when the turn is done if the agent is working.
    pub(crate) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send_when(crate::queue::When::Done, window, cx);
    }

    /// ⌘⏎: send now, or after the current step if the agent is working.
    pub(crate) fn send_after_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.send_when(crate::queue::When::Step, window, cx);
    }

    fn send_when(&mut self, when: crate::queue::When, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected else { return };
        self.touch_agent();
        // ⏎ in the `/` menu sends the selected command.
        self.accept_command(window, cx);
        let text = self.input.read(cx).value().trim().to_string();
        let Some(thread) = self.thread_mut(key) else { return };
        // `/btw …` goes to the side chat (also while a turn runs).
        let plain = thread.attachments.is_empty() && thread.images.is_empty() && thread.pastes.is_empty() && thread.quote.is_none();
        if plain && let Some(rest) = crate::slash::side_text(&text, &self.commands()).map(str::to_string) {
            if let Some(side) = self.open_side_chat_with("", window, cx) {
                if let Some(s) = self.side_chats.get(&side) {
                    s.input.update(cx, |s, cx| s.set_value(rest, window, cx));
                }
                self.send_side(side, window, cx);
            }
            return;
        }
        let Some(thread) = self.thread_mut(key) else { return };
        if text.is_empty() && thread.attachments.is_empty() && thread.images.is_empty() && thread.pastes.is_empty() && thread.quote.is_none() {
            return;
        }
        // Images still being prepared: the send button waits for them.
        if thread.images.iter().any(|i| i.prepared.is_none()) {
            return;
        }
        // Not into a saved thread that isn't open (it didn't load).
        if thread.queued.is_some() || thread.loading || thread.unloaded {
            return;
        }
        let running = thread.state.running && thread.live_session().is_some();
        // The thread's mode isn't set up yet (the composer says so, with a link).
        if let Some(t) = self.thread(key)
            && self.blocker(t).is_some()
        {
            return;
        }
        let Some(thread) = self.thread_mut(key) else { return };
        let attachments = std::mem::take(&mut thread.attachments);
        thread.recall.end();
        let images: Vec<Prepared> = std::mem::take(&mut thread.images).into_iter().filter_map(|i| i.prepared).collect();
        let pastes = std::mem::take(&mut thread.pastes);
        let quote = thread.quote.take();
        thread.draft.clear();
        self.input.update(cx, |s, cx| s.clean(window, cx));
        let message = Outgoing { text, quote, attachments, images, pastes, id: space_core::new_message_id() };
        // Another message: the last rewind stays.
        self.forget_undo(key);
        self.dispatch(key, when, running, message, cx);
        // Sent (or queued): its draft is gone.
        self.save_drafts(cx);
    }

    /// Continue after a failed turn (its error card's button): "Continue" goes out as a message,
    /// leaving the composer as it is.
    pub(crate) fn continue_turn(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected else { return };
        self.touch_agent();
        let Some(thread) = self.thread(key) else { return };
        if thread.state.running || thread.queued.is_some() || thread.loading || thread.unloaded || self.blocker(thread).is_some() {
            return;
        }
        let message = Outgoing { text: "Continue".into(), id: space_core::new_message_id(), ..Default::default() };
        self.forget_undo(key);
        self.dispatch(key, crate::queue::When::Done, false, message, cx);
    }

    /// Send `message` in thread `key`: now, queued while the agent works, or once a session is up.
    pub(crate) fn dispatch(&mut self, key: u64, when: crate::queue::When, running: bool, message: Outgoing, cx: &mut Context<Self>) {
        let message = message.with_id();
        // A done thread opened to read is reopened by writing in it.
        if let Some(id) = self.thread(key).filter(|t| t.done_ms.is_some()).map(|t| t.id.clone())
            && self.reopen_done(&id, cx).is_none()
            && let Some(thread) = self.thread_mut(key)
        {
            // No longer kept as done (deleted meanwhile): it's in the inbox from here on.
            thread.done_ms = None;
        }
        // The agent is working: the message waits (for the turn, or for the current step).
        if running {
            self.queue_message(key, when, message, cx);
            return;
        }
        let thread = self.thread_mut(key).expect("thread exists");
        // After going back to an earlier message, the next one goes to a copy of the conversation.
        if thread.live_session().is_some() && thread.state.fork.is_none() {
            self.prompt(key, message, cx);
        } else {
            // No session yet (agent starting) or its agent exited: send once there is one (the
            // old session is loaded again if the agent can).
            if let Some(old) = thread.session.take() {
                thread.resume = Some(old.id().to_string());
            }
            thread.queued = Some(message);
            thread.error = None;
            if !thread.creating {
                self.create_session(key, cx);
            }
        }
        if self.selected == Some(key) {
            self.transcript_scroll.jump_to_bottom();
        }
        cx.notify();
    }

    /// Send a message: its images and long pastes are saved in the thread's attachments folder
    /// first (one that can't be saved stops the send and says why), then the prompt goes out.
    pub(crate) fn prompt(&mut self, key: u64, message: Outgoing, cx: &mut Context<Self>) {
        let message = message.with_id();
        let Some(thread) = self.thread(key) else { return };
        let Some(session) = thread.session.clone() else { return };
        // A thread that was saved already had its first message.
        let first = thread.name.is_none()
            && thread.meta.is_none()
            && !thread.state.items.iter().any(|i| matches!(i, TranscriptItem::User { .. }));
        if first && !message.text.trim().is_empty() {
            self.request_title(key, session.id().to_string(), message.text.clone(), cx);
        }
        // A thread's first message: from here the server saves it, even if this app goes away
        // before the turn ends.
        if first && self.saving_threads() {
            self.save_thread_meta_now(key);
        }
        let dir = thread_attachments_dir(self.thread(key));
        let note = self.thread_mut(key).and_then(|t| t.branch_note.take());
        cx.spawn(async move |this, cx| {
            let (images, pastes) = (message.images.clone(), message.pastes.clone());
            let saved = cx.background_spawn(async move { crate::paste::save_all(&images, &pastes, &dir) }).await;
            let (images, texts) = match saved {
                Ok(saved) => saved,
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.banner = Some(format!("Couldn't save an attachment for this message: {e}"));
                        cx.notify();
                    });
                    return;
                }
            };
            // Failures are reported as session events (Error + TurnEnded).
            let _ = session.prompt_with(space_core::UserInput { note, ..message.input(images, texts) }).await;
        })
        .detach();
    }

    /// Ask the `session-title` plugin to name the thread after its first message; it keeps the
    /// first-line title until a title arrives, and if none does.
    fn request_title(&mut self, key: u64, session_id: String, first_message: String, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            let Some(title) = host.generate_title(&session_id, &first_message, space_core::TITLE_TIMEOUT).await else { return };
            let _ = this.update(cx, |this, cx| {
                // Renamed while the title was on its way: yours stays.
                let Some(thread) = this.thread_mut(key).filter(|t| !t.renamed) else { return };
                thread.name = Some(title);
                if this.saving_threads() {
                    this.save_thread(key, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// Switch a just-created session to `request`. When that fails (say the model is no longer
/// offered), keep the agent's model but still try the thinking level; otherwise stay on the
/// agent's defaults.
async fn apply_defaults(session: &Session, request: ConfigureSession) {
    let level = request.thinking_level.clone().filter(|_| request.model.is_some());
    if let Err(e) = session.configure(request).await {
        tracing::info!("new thread keeps the agent's model: {e:#}");
        if let Some(level) = level {
            let request = ConfigureSession { thinking_level: Some(level), ..Default::default() };
            if let Err(e) = session.configure(request).await {
                tracing::info!("new thread keeps the agent's thinking level: {e:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use space_core::SessionEvent;

    use super::Thread;

    #[test]
    fn a_generated_title_replaces_the_first_line() {
        let mut thread = Thread::new(1, PathBuf::from("/nonexistent"));
        assert_eq!(thread.title(), "New thread");
        thread.apply(&SessionEvent::UserMessage { text: "please fix the login page\nit redirects".into(), quote: None, attachments: vec![], images: vec![], texts: vec![], at_ms: None, id: None, steered: false });
        // Until a title arrives (or if none does): the first line.
        assert_eq!(thread.title(), "please fix the login page");
        thread.name = Some("Fix login redirect".into());
        assert_eq!(thread.title(), "Fix login redirect");
    }

    #[test]
    fn a_thread_starts_with_its_first_message_and_is_used_when_you_send() {
        let sent = |at: u64| SessionEvent::UserMessage { text: "hi".into(), quote: None, attachments: vec![], images: vec![], texts: vec![], at_ms: Some(at), id: None, steered: false };
        // Made long before anything was sent in it: that time doesn't count.
        let mut thread = Thread::new(1, PathBuf::from("/nonexistent"));
        thread.apply(&sent(1_000));
        assert_eq!((thread.created_ms, thread.last_sent_ms), (1_000, 1_000));
        thread.apply(&SessionEvent::AgentText { text: "hello".into() });
        thread.apply(&sent(5_000));
        assert_eq!((thread.created_ms, thread.last_sent_ms), (1_000, 5_000));
        // A saved thread read again: its first message is its start, whatever the summary said.
        let mut saved = Thread::new(2, PathBuf::from("/nonexistent"));
        (saved.created_ms, saved.last_sent_ms) = (500, 6_000);
        saved.apply(&sent(1_000));
        saved.apply(&sent(5_000));
        assert_eq!((saved.created_ms, saved.last_sent_ms), (1_000, 6_000));
    }
}
