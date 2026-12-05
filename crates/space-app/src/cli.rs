//! What the `space` command asks Space to show (`crates/space-cli`; it goes through the server,
//! `space_core::remote::OpenRequest`), done as if you had: Space comes forward on a new thread
//! in the folder (the empty one there, if you have one), with the message sent; or on a saved
//! thread.
//!
//! Requests made while Space was opening wait on the server until the saved threads are listed
//! (so a new thread lands among them, and isn't moved by "work where you last did"); from then
//! on they arrive as they're made.
//!
//! Space ▸ Install Command Line Tool… puts `space` on your PATH (`space-cli --install`).

use gpui::*;
use space_core::remote::OpenRequest;

use crate::app::SpaceApp;

impl SpaceApp {
    /// The saved threads are listed (or there are none to list): take what `space` asked for
    /// meanwhile, and what it asks from now on.
    pub(crate) fn take_cli_opens(&mut self, cx: &mut Context<Self>) {
        let host = self.host.clone();
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            let requests = match host.take_opens().await {
                Ok(requests) => requests,
                // A server from before `space` (until it restarts on this build).
                Err(e) => {
                    tracing::info!("taking requests from `space`: {e:#}");
                    return;
                }
            };
            for request in requests {
                let _ = handle.update(cx, |_, window, cx| this.update(cx, |this, cx| this.open_request(request, window, cx)));
            }
        })
        .detach();
    }

    /// A request from `space` while Space is open.
    pub(crate) fn cli_open(&mut self, request: OpenRequest, cx: &mut Context<Self>) {
        // After this event's update: it needs the window.
        let handle = self.window_handle;
        cx.spawn(async move |this, cx| {
            let _ = handle.update(cx, |_, window, cx| this.update(cx, |this, cx| this.open_request(request, window, cx)));
        })
        .detach();
    }

    fn open_request(&mut self, request: OpenRequest, window: &mut Window, cx: &mut Context<Self>) {
        // You asked for it from a terminal: Space comes forward (a window manager takes you to
        // its workspace), its window too if it was minimized. Not a window a script drives (test
        // runs): your typing stays where you are.
        #[cfg(feature = "dev")]
        let scripted = crate::devscript::active();
        #[cfg(not(feature = "dev"))]
        let scripted = false;
        if !scripted {
            cx.activate(true);
            window.activate_window();
        }
        if self.show_settings {
            self.close_settings(window, cx);
        }
        if let Some(id) = &request.thread {
            if self.threads.iter().any(|t| &t.id == id) || self.done_threads.iter().any(|m| &m.id == id) {
                // Open or done (read, and reopened by writing in it), as picking it in the sidebar.
                self.view_done_thread(id, window, cx);
                self.focus_composer(window, cx);
                return;
            }
            tracing::info!("`space` asked for thread {id}, which isn't here: a new thread instead");
        }
        let (prompt, paste) = (request.prompt.filter(|p| !p.trim().is_empty()), request.paste.filter(|p| !p.trim().is_empty()));
        if prompt.is_none() && paste.is_none() {
            // Just the folder: as ⌘N there (the empty thread you have there, if any).
            self.new_thread(Some(request.dir), window, cx);
            return;
        }
        // Something to write: in a thread with nothing typed in it, so no draft of yours mixes in.
        let key = match self.untouched_thread_in(&request.dir, cx) {
            Some(key) => {
                self.select_thread(key, window, cx);
                key
            }
            None => {
                let key = self.add_thread(request.dir);
                self.select_thread(key, window, cx);
                self.create_session(key, cx);
                key
            }
        };
        // A long paste is a chip, as pasting it would make; a short one goes in the text.
        let mut text = prompt.clone().unwrap_or_default();
        if let Some(paste) = paste {
            if crate::paste::is_long(&paste) {
                if let Some(t) = self.thread_mut(key) {
                    t.pastes.push(crate::paste::Paste::new(paste));
                }
            } else if text.is_empty() {
                text = paste;
            } else {
                text = format!("{text}\n\n{paste}");
            }
        }
        self.input.update(cx, |s, cx| s.set_value(text, window, cx));
        // With a prompt it's sent; piped text alone waits for you to say what to do with it.
        if prompt.is_some() {
            self.send(window, cx);
        }
        self.focus_composer(window, cx);
        cx.notify();
    }

    /// An empty thread in `dir` with nothing typed, attached or pasted in it.
    fn untouched_thread_in(&self, dir: &std::path::Path, cx: &App) -> Option<u64> {
        let typed = !self.input.read(cx).value().trim().is_empty();
        self.threads
            .iter()
            .rev()
            .find(|t| t.cwd == dir && t.is_empty() && !t.has_draft() && !(self.selected == Some(t.key) && typed))
            .map(|t| t.key)
    }

    /// Space ▸ Install Command Line Tool…: `space` in `~/.local/bin`, following Space's updates.
    /// The installer runs off the main thread (it may ask the login shell for its PATH).
    pub(crate) fn install_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cli = space_core::process::target_dir().join("space-cli");
        cx.spawn_in(window, async move |_, cx| {
            let ran = cli.clone();
            let out = cx.background_executor().spawn(async move { std::process::Command::new(&ran).arg("--install").output() }).await;
            let (level, title, detail) = match out {
                Ok(out) if out.status.success() => (PromptLevel::Info, "`space` is installed", String::from_utf8_lossy(&out.stdout).trim().to_string()),
                Ok(out) => (PromptLevel::Warning, "Couldn't install `space`", String::from_utf8_lossy(&out.stderr).trim().to_string()),
                Err(e) => (PromptLevel::Warning, "Couldn't install `space`", format!("{}: {e}", cli.display())),
            };
            if let Ok(answer) = cx.update(|window, cx| window.prompt(level, title, Some(&detail), &["OK"], cx)) {
                let _ = answer.await;
            }
        })
        .detach();
    }
}
