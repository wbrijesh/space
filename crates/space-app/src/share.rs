//! Sharing a thread by link: the title bar's share button, through the `share` plugin.
//!
//! Not shared: a click shares the thread as it shows now and copies its link; the notice says
//! so. Shared: the button opens a menu: Copy Link (bringing what the link shows up to date
//! first, so it shows what you see), Open in Browser, Stop Sharing… (asked first, in the
//! notice). When the plugin can't share yet (no GitHub CLI, signed out), the notice says so,
//! with a button that runs the fix in a terminal.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::*;
use space_core::protocol::service::{Share, SharePublish, SharePublished};
use space_ui::components::share::{ShareButton, ShareState};

use crate::app::SpaceApp;
use crate::rewind::{NoticeAction, NoticeKind};

/// What the app knows of shared threads.
#[derive(Default)]
pub(crate) struct Shares {
    /// Each shared thread's link, by thread id.
    pub(crate) by_thread: HashMap<String, Share>,
    /// Threads being shared, updated or taken down.
    pub(crate) busy: HashSet<String>,
    /// The thread whose share menu is open.
    pub(crate) menu: Option<u64>,
}

/// The message under a failed call, without the host's "Share (share/publish): " in front.
fn plain(e: &anyhow::Error) -> String {
    let e = format!("{e:#}");
    match e.split_once("): ") {
        Some((_, rest)) => rest.to_string(),
        None => e,
    }
}

impl SpaceApp {
    /// Read which threads are shared, once the plugin runs (it may start after the app).
    pub(crate) fn load_shares(&mut self, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            for _ in 0..60 {
                if host.has_share() {
                    match host.share_list().await {
                        Ok(list) => {
                            let _ = this.update(cx, |this, cx| {
                                this.shares.by_thread = list.shares.into_iter().collect();
                                cx.notify();
                            });
                            return;
                        }
                        Err(e) => tracing::info!("shared threads: {e:#}"),
                    }
                }
                cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
            }
        })
        .detach();
    }

    /// The thread as it shows, for `share/publish`.
    fn share_request(&self, key: u64) -> Option<SharePublish> {
        let thread = self.thread(key)?;
        let items = thread.state.items.iter().filter_map(|i| serde_json::to_value(i).ok()).collect();
        let model = thread.state.status.model.as_deref().map(|id| {
            let models = thread.state.status.available_models.as_ref().or(self.agent_models.as_ref());
            space_ui::format::model_label(id, models.and_then(|m| m.iter().find(|m| m.id == id)))
        });
        Some(SharePublish {
            thread_id: thread.id.clone(),
            title: thread.title(),
            project: thread.cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            model,
            created_ms: thread.created_ms,
            items,
        })
    }

    /// Share thread `key` (or bring what its link shows up to date) and copy its link.
    pub(crate) fn share_thread(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(request) = self.share_request(key) else { return };
        let id = request.thread_id.clone();
        if !self.shares.busy.insert(id.clone()) {
            return;
        }
        self.shares.menu = None;
        cx.notify();
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            let result = host.share_publish(request).await;
            let _ = this.update(cx, |this, cx| {
                this.shares.busy.remove(&id);
                match result {
                    Ok(SharePublished { share: Some(share), .. }) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(share.url.clone()));
                        let open = NoticeAction::OpenUrl(share.url.clone());
                        this.shares.by_thread.insert(id, share);
                        this.show_notice_with(
                            key,
                            NoticeKind::Shared,
                            "Link copied".into(),
                            Some("Anyone with it can view.".into()),
                            Vec::new(),
                            vec![("Open".into(), open)],
                            cx,
                        );
                    }
                    Ok(SharePublished { problem: Some(p), .. }) => {
                        let actions = p.fix.map(|f| (f.label, NoticeAction::RunCommand { key, command: f.command })).into_iter().collect();
                        this.show_notice_with(key, NoticeKind::Problem, p.message, None, Vec::new(), actions, cx);
                    }
                    Ok(_) => this.show_notice_with(key, NoticeKind::Problem, "Couldn't share this thread".into(), None, Vec::new(), Vec::new(), cx),
                    Err(e) => {
                        this.show_notice_with(key, NoticeKind::Problem, "Couldn't share this thread".into(), Some(plain(&e)), Vec::new(), Vec::new(), cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Stop Sharing…: ask first.
    pub(crate) fn ask_stop_sharing(&mut self, key: u64, cx: &mut Context<Self>) {
        self.shares.menu = None;
        self.show_notice_with(
            key,
            NoticeKind::ConfirmStopSharing,
            "Stop sharing this thread?".into(),
            Some("The link will stop working.".into()),
            Vec::new(),
            vec![("Cancel".into(), NoticeAction::Dismiss), ("Stop Sharing".into(), NoticeAction::StopSharing(key))],
            cx,
        );
    }

    /// Take thread `key`'s link down.
    fn stop_sharing(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(id) = self.thread(key).map(|t| t.id.clone()) else { return };
        if !self.shares.busy.insert(id.clone()) {
            return;
        }
        cx.notify();
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            let result = host.share_unpublish(&id).await;
            let _ = this.update(cx, |this, cx| {
                this.shares.busy.remove(&id);
                match result {
                    Ok(()) => {
                        this.shares.by_thread.remove(&id);
                        this.show_notice_with(key, NoticeKind::Shared, "Stopped sharing".into(), Some("The link no longer works.".into()), Vec::new(), Vec::new(), cx);
                    }
                    Err(e) => this.show_notice_with(key, NoticeKind::Problem, "Couldn't stop sharing".into(), Some(plain(&e)), Vec::new(), Vec::new(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A notice's button.
    pub(crate) fn notice_action(&mut self, action: NoticeAction, window: &mut Window, cx: &mut Context<Self>) {
        self.close_notice(cx);
        match action {
            NoticeAction::OpenUrl(url) => crate::app::open_url(url),
            NoticeAction::RunCommand { key, command } => self.run_in_terminal(key, command, window, cx),
            NoticeAction::StopSharing(key) => self.stop_sharing(key, cx),
            NoticeAction::Dismiss => {}
        }
    }

    /// The share button for the thread shown: with a share plugin, on a thread that has started.
    pub(crate) fn share_view(&self, cx: &mut Context<Self>) -> Option<ShareButton> {
        let thread = self.current().filter(|t| !t.is_empty())?;
        if !self.host.has_share() {
            return None;
        }
        let key = thread.key;
        let state = if self.shares.busy.contains(&thread.id) {
            ShareState::Busy
        } else if self.shares.by_thread.contains_key(&thread.id) {
            ShareState::Shared
        } else {
            ShareState::Off
        };
        let url = self.shares.by_thread.get(&thread.id).map(|s| s.url.clone());
        let this = cx.entity().downgrade();
        let on = move |f: fn(&mut SpaceApp, u64, &mut Window, &mut Context<SpaceApp>)| -> space_ui::components::share::Handler {
            let this = this.clone();
            Rc::new(move |w, cx| {
                let _ = this.update(cx, |this, cx| f(this, key, w, cx));
            })
        };
        let menu = {
            let this = cx.entity().downgrade();
            Rc::new(move |open: bool, _: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| {
                    this.shares.menu = open.then_some(key);
                    cx.notify();
                });
            })
        };
        Some(ShareButton {
            state,
            menu_open: self.shares.menu == Some(key),
            on_share: on(|this, key, _, cx| this.share_thread(key, cx)),
            on_menu: menu,
            on_copy: on(|this, key, _, cx| this.share_thread(key, cx)),
            on_open: {
                let url = url.clone();
                Rc::new(move |_, _| {
                    if let Some(url) = url.clone() {
                        crate::app::open_url(url);
                    }
                })
            },
            on_stop: on(|this, key, _, cx| this.ask_stop_sharing(key, cx)),
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn errors_lose_the_hosts_prefix() {
        let e = anyhow::anyhow!("Share (share/publish): GitHub answered: Server Error (HTTP 500)");
        assert_eq!(super::plain(&e), "GitHub answered: Server Error (HTTP 500)");
        assert_eq!(super::plain(&anyhow::anyhow!("no share plugin is installed")), "no share plugin is installed");
    }
}
