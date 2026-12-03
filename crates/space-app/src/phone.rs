//! What a phone does to threads, as the app sees it (the server tells it; see `space_mobile`).
//!
//! - A summary changed: the thread's name and pin follow; marked done, it moves under Done (or,
//!   while it's the one shown, stays shown as a done thread being read); reopened, it comes
//!   back; a thread made on the phone joins the list.
//! - A session was opened for a thread's message: the thread goes on in it (once read).
//! - A queue changed: messages queued on the phone wait above the composer here too, and ones
//!   taken back there go.
//!
//! The app also gives the server Settings' defaults for new threads, for threads started there.

use gpui::*;
use space_core::protocol::ConfigureSession;
use space_core::protocol::service::ThreadMeta;
use space_core::remote::{AgentInfo, LiveSession, Queued};
use space_core::SessionEvent;

use crate::app::SpaceApp;
use crate::queue::When;

impl SpaceApp {
    pub(crate) fn phone_meta(&mut self, meta: ThreadMeta, cx: &mut Context<Self>) {
        if meta.side_of.is_some() {
            return;
        }
        let id = meta.id.clone();
        let known = self.threads.iter().find(|t| t.id == id).map(|t| t.key);
        let was_done = self.done_threads.iter().any(|m| m.id == id);
        match (known, meta.done_ms) {
            // Done on the phone.
            (Some(key), Some(_)) => {
                let shown = self.selected == Some(key) && !self.show_settings;
                if shown {
                    // Read as a done thread until you leave it.
                    if let Some(t) = self.thread_mut(key) {
                        t.done_ms = meta.done_ms;
                        apply_summary(t, &meta);
                    }
                } else {
                    self.drop_thread(key, cx);
                }
                self.done_threads.retain(|m| m.id != id);
                self.done_threads.push(meta);
            }
            (None, Some(_)) => {
                self.done_threads.retain(|m| m.id != id);
                self.done_threads.push(meta);
            }
            // Reopened on the phone.
            (_, None) if was_done => {
                if let Some(ix) = self.done_threads.iter().position(|m| m.id == id) {
                    self.done_threads[ix] = meta.clone();
                }
                if let Some(key) = self.reopen_done(&id, cx)
                    && let Some(t) = self.thread_mut(key)
                {
                    apply_summary(t, &meta);
                }
            }
            (Some(key), None) => {
                if let Some(t) = self.thread_mut(key) {
                    apply_summary(t, &meta);
                }
            }
            // Made on the phone.
            (None, None) => {
                let thread = self.saved_thread(meta);
                self.threads.push(thread);
            }
        }
        cx.notify();
    }

    pub(crate) fn phone_session(&mut self, live: LiveSession, agent: AgentInfo, new_conversation: bool, cx: &mut Context<Self>) {
        let Some(key) = live.thread_id.as_ref().and_then(|id| self.threads.iter().find(|t| &t.id == id)).map(|t| t.key) else { return };
        let Some(thread) = self.thread(key) else { return };
        if thread.live_session().is_some_and(|s| s.id() == live.session_id) {
            return;
        }
        let session = self.host.session_on(&live, &agent);
        let Some(thread) = self.thread_mut(key) else { return };
        if thread.unloaded || thread.loading {
            // Followed once it's read.
            thread.adopted = Some(session);
            thread.resume = None;
            return;
        }
        if new_conversation {
            thread.apply(&SessionEvent::NewSession);
        }
        thread.resume = None;
        self.attach_session(key, session, cx);
    }

    pub(crate) fn phone_queue(&mut self, session_id: String, queued: Vec<Queued>, cx: &mut Context<Self>) {
        let Some(&key) = self.session_threads.get(&session_id) else { return };
        let Some(thread) = self.thread_mut(key) else { return };
        // Queued elsewhere: shown here too.
        for q in &queued {
            if !thread.pending.iter().any(|p| p.id == q.id) {
                thread.pending.push(crate::queue::pending_from_server(q));
            }
        }
        // Taken back elsewhere (or sent): gone here too. Only messages the server was known to
        // hold, so one queued here a moment ago, still on its way to the server, stays.
        let now: std::collections::HashSet<&str> = queued.iter().map(|q| q.id.as_str()).collect();
        let seen = &thread.server_queued;
        thread.pending.retain(|p| p.when != When::Done || now.contains(p.id.as_str()) || !seen.contains(&p.id));
        thread.server_queued.extend(queued.into_iter().map(|q| q.id));
        cx.notify();
    }

    /// Settings' defaults for new threads, as the server applies them to threads started on a
    /// phone.
    pub(crate) fn send_thread_defaults(&self) {
        let d = &self.settings.settings.new_threads;
        let (provider, model) = d.model.clone().map_or((None, None), |m| (Some(m.provider), Some(m.id)));
        let request = ConfigureSession { provider, model, thinking_level: d.thinking_level.clone(), ..Default::default() };
        let any = request.model.is_some() || request.thinking_level.is_some();
        self.host.set_thread_defaults(any.then_some(request));
    }
}

/// What a summary from elsewhere changes in a thread kept here.
fn apply_summary(thread: &mut crate::threads::Thread, meta: &ThreadMeta) {
    if meta.titled || meta.renamed {
        thread.name = Some(meta.title.clone());
    }
    thread.renamed = meta.renamed;
    thread.pinned_ms = meta.pinned_ms;
    // A message sent on the phone: the thread is in use (and, if it was its first, starts then).
    if let Some(sent) = meta.last_sent_ms.filter(|s| *s > thread.last_sent_ms) {
        if thread.last_sent_ms == 0 || thread.unloaded {
            thread.created_ms = meta.created_ms;
        }
        thread.last_sent_ms = sent;
    }
    thread.meta = Some(meta.clone());
}
