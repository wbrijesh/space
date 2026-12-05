//! What phones' thread rows show besides work and permission requests, followed from session
//! events as they pass (so only since the server started): calls held by the guardrail, model
//! requests waiting out a bad network, turns that failed, and when each thread last replied
//! against when each phone last had it open.

use std::collections::{HashMap, HashSet};

use space_core::SessionEvent;
use space_mobile::protocol::RowIcon;

#[derive(Default)]
pub(super) struct Activity {
    /// Tool calls held, by session.
    held: HashMap<String, HashSet<String>>,
    /// Sessions whose model request waits out a bad network.
    retrying: HashSet<String>,
    /// Threads whose last turn failed.
    failed: HashSet<String>,
    /// When each thread's last turn ended (Unix ms).
    replied: HashMap<String, u64>,
    /// When each phone (device id) last had each thread open, or left it.
    seen: HashMap<(String, String), u64>,
}

impl Activity {
    /// Follow `event` of `session` (thread `thread`); `true`: a row may show differently.
    pub fn apply(&mut self, session: &str, thread: Option<&str>, event: &SessionEvent, now_ms: u64) -> bool {
        match event {
            SessionEvent::ToolCallHeld { id, reason, .. } => {
                let held = self.held.entry(session.to_string()).or_default();
                if reason.is_some() {
                    held.insert(id.clone());
                } else {
                    held.remove(id);
                }
                true
            }
            SessionEvent::Retry(retry) => {
                if retry.is_some() {
                    self.retrying.insert(session.to_string());
                } else {
                    self.retrying.remove(session);
                }
                true
            }
            SessionEvent::TurnStarted => {
                if let Some(t) = thread {
                    self.failed.remove(t);
                }
                true
            }
            SessionEvent::Error { .. } => {
                if let Some(t) = thread {
                    self.failed.insert(t.to_string());
                }
                true
            }
            SessionEvent::TurnEnded { stop_reason, .. } => {
                self.held.remove(session);
                self.retrying.remove(session);
                if let Some(t) = thread {
                    if stop_reason == "error" {
                        self.failed.insert(t.to_string());
                    }
                    self.replied.insert(t.to_string(), now_ms);
                }
                true
            }
            _ => false,
        }
    }

    /// The turn in `session` is paused: a call is held, or (while it runs) the model request
    /// waits for the network.
    pub fn paused(&self, session: &str, running: bool) -> bool {
        self.held.get(session).is_some_and(|h| !h.is_empty()) || (running && self.retrying.contains(session))
    }

    pub fn failed(&self, thread: &str) -> bool {
        self.failed.contains(thread)
    }

    /// Thread `thread` replied since phone `device` last had it open.
    pub fn unread(&self, device: &str, thread: &str) -> bool {
        let seen = self.seen.get(&(device.to_string(), thread.to_string())).copied().unwrap_or(0);
        self.replied.get(thread).is_some_and(|r| *r > seen)
    }

    /// Phone `device` opened `thread`, or left it: what it said so far is seen.
    pub fn seen(&mut self, device: &str, thread: &str, now_ms: u64) {
        self.seen.insert((device.to_string(), thread.to_string()), now_ms);
    }
}

/// A row's icon, by the Mac's priority (`RowIndicator::resolve_paused` in space-ui): `shown`, the
/// thread is open on this phone, hides the dots.
pub(super) fn icon(paused: bool, shown: bool, working: bool, needs_you: bool, unread: bool, failed: bool) -> RowIcon {
    match () {
        _ if paused => RowIcon::Paused,
        _ if needs_you && !shown => RowIcon::NeedsYou,
        _ if working => RowIcon::Working,
        _ if unread && !shown && failed => RowIcon::Error,
        _ if unread && !shown => RowIcon::Unread,
        _ => RowIcon::None,
    }
}

#[cfg(test)]
mod tests {
    use space_core::SessionEvent;
    use space_mobile::protocol::RowIcon;

    use super::{Activity, icon};

    #[test]
    fn rows_say_what_is_new_since_a_phone_last_looked() {
        let mut a = Activity::default();
        a.apply("s", Some("t"), &SessionEvent::TurnStarted, 10);
        a.apply("s", Some("t"), &SessionEvent::ToolCallHeld { id: "c".into(), title: String::new(), reason: Some("guard".into()) }, 11);
        assert!(a.paused("s", true));
        a.apply("s", Some("t"), &SessionEvent::ToolCallHeld { id: "c".into(), title: String::new(), reason: None }, 12);
        assert!(!a.paused("s", true));
        a.apply("s", Some("t"), &SessionEvent::turn_ended("error"), 20);
        assert!(a.failed("t") && a.unread("phone", "t"));
        assert_eq!(icon(false, false, false, false, a.unread("phone", "t"), a.failed("t")), RowIcon::Error);
        // Opened on the phone: seen there, not on another.
        a.seen("phone", "t", 30);
        assert!(!a.unread("phone", "t") && a.unread("other", "t"));
        // The next turn clears the failure.
        a.apply("s", Some("t"), &SessionEvent::TurnStarted, 40);
        assert!(!a.failed("t"));
        assert_eq!(icon(true, true, true, true, true, true), RowIcon::Paused);
        assert_eq!(icon(false, true, false, true, true, false), RowIcon::None);
    }
}
