//! User settings, persisted as JSON in `~/.space/settings.json` (or `SPACE_SETTINGS`).
//!
//! Missing fields take their defaults, so older or partial files load. A file that can't be
//! read or parsed loads as defaults with a warning and is left alone until the user changes a
//! setting. Every change is saved at once, atomically (temp file + rename).
//!
//! Also the app's actions that change settings (the Settings page, plugin settings, turning
//! plugins on and off).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use gpui::{Context, Window};
use serde::{Deserialize, Serialize};
use space_core::protocol::ModelInfo;
use space_core::protocol::service::round_days;
use space_core::{PluginStatus, SettingError};
use space_ui::components::settings::FieldCheck;

use space_ui::components::settings::SettingsTab;

use crate::app::SpaceApp;
use crate::notify;

/// Env var overriding the settings file path.
pub const SETTINGS_ENV: &str = "SPACE_SETTINGS";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub new_threads: NewThreads,
    pub threads: Threads,
    pub trackpad: Trackpad,
    pub plugins: Plugins,
    /// The right pane's width in px, as last dragged.
    pub pane_width: Option<f32>,
    /// The app "Open in" used last (a bundle id); Finder when unset or uninstalled.
    pub open_in: Option<String>,
    /// Projects collapsed in the inbox (their folders), kept until you expand them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collapsed_projects: Vec<PathBuf>,
    /// Projects collapsed under Done, apart from the inbox's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub collapsed_done_projects: Vec<PathBuf>,
    /// Pinned projects, in the order they were pinned: they lead the inbox and Done.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pinned_projects: Vec<PathBuf>,
    /// Thread search (⇧⌘F) looks in done threads too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub search_done: bool,
}

/// Applied when a new thread's session is created; `None` keeps the agent's default.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewThreads {
    pub model: Option<ModelRef>,
    pub thinking_level: Option<String>,
    /// Permission mode id (from the `permission-modes` catalog); `None`: the catalog's default.
    pub permission_mode: Option<String>,
}

/// Done threads are kept this many days (to be reopened), then deleted.
pub const DEFAULT_KEEP_DONE_DAYS: u32 = 30;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Threads {
    /// Days a done thread is kept before it's deleted; `null`: never deleted. Read it with
    /// [`Threads::keep_done`].
    #[serde(alias = "keepClosedDays")]
    pub keep_done_days: Option<u32>,
}

impl Default for Threads {
    fn default() -> Self {
        Self { keep_done_days: Some(DEFAULT_KEEP_DONE_DAYS) }
    }
}

impl Threads {
    /// Days a done thread is kept, as one of Settings' choices (`None`: never). A number saved
    /// when it was typed goes up to the next choice, so nothing is deleted sooner than asked.
    pub fn keep_done(&self) -> Option<u32> {
        self.keep_done_days.and_then(|d| round_days(d.into()))
    }
}

/// Trackpad gestures.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Trackpad {
    /// The pane a two-finger swipe shows and hides.
    pub swipe: SwipePane,
}

/// What a two-finger swipe shows and hides (see `swipe`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SwipePane {
    #[default]
    RightPane,
    Sidebar,
    Off,
}

impl SwipePane {
    /// In the order of the Settings choices (`SWIPE_CHOICES`).
    pub const ALL: [SwipePane; 3] = [SwipePane::RightPane, SwipePane::Sidebar, SwipePane::Off];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// Plugins turned off, and plugins' text settings (secrets live in the Keychain, not here).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Plugins {
    pub disabled: Vec<String>,
    /// Text setting values by plugin id, then key.
    pub settings: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelRef {
    pub provider: String,
    pub id: String,
}

/// The settings file location: `SPACE_SETTINGS`, else `~/.space/settings.json`.
pub fn default_path() -> Option<PathBuf> {
    match std::env::var_os(SETTINGS_ENV).filter(|p| !p.is_empty()) {
        Some(p) => Some(PathBuf::from(p)),
        None => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".space/settings.json")),
    }
}

/// Settings plus where they are saved (`None`: kept in memory only).
#[derive(Debug, Clone, Default)]
pub struct SettingsStore {
    path: Option<PathBuf>,
    pub settings: Settings,
}

impl SettingsStore {
    pub fn load(path: Option<PathBuf>) -> Self {
        let settings: Settings = path.as_deref().map(read).unwrap_or_default();
        Self { path, settings }
    }

    /// Apply `f` and save if anything changed.
    pub fn update(&mut self, f: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        f(&mut self.settings);
        if self.settings != before
            && let Some(path) = &self.path
            && let Err(e) = write(path, &self.settings)
        {
            tracing::warn!("saving settings to {} failed: {e:#}", path.display());
        }
    }
}

fn read(path: &Path) -> Settings {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            tracing::warn!("{} is not valid settings ({e}); using defaults", path.display());
            Settings::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => {
            tracing::warn!("reading {} failed ({e}); using defaults", path.display());
            Settings::default()
        }
    }
}

fn write(path: &Path, settings: &Settings) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut json = serde_json::to_string_pretty(settings)?;
    json.push('\n');
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

// ----- the app's settings actions ------------------------------------------------------

impl SpaceApp {
    /// Start the service plugins (permissions and the like) with the saved plugin settings;
    /// failures show in the Plugins section and the logs.
    pub(crate) fn start_services(&mut self, cx: &mut Context<Self>) {
        let plugins = &self.settings.settings.plugins;
        self.host.set_disabled(plugins.disabled.iter().cloned());
        for (id, values) in &plugins.settings {
            self.host.set_text_settings(id, values.clone());
        }
        self.send_thread_defaults();
        let host = self.host.clone();
        cx.spawn(async move |_, _| host.start_services().await).detach();
    }

    /// The Settings pages there are now (see `SettingsTab::all`).
    pub(crate) fn settings_tabs(&self) -> Vec<SettingsTab> {
        let placed = self.shown_plugin_settings().flat_map(|(_, states)| states.iter().map(|s| SettingsTab::from(s.field.page)));
        SettingsTab::all(self.saving_threads(), !self.host.plugins().is_empty(), self.host.mobile().available, placed)
    }

    /// The settings of each running plugin that's on, by plugin id.
    pub(crate) fn shown_plugin_settings(&self) -> impl Iterator<Item = (&String, &Vec<space_core::SettingState>)> {
        self.plugin_settings.iter().filter(|(id, _)| !self.host.is_disabled(id))
    }

    /// The page shown: the one picked last while it's still there, else the first.
    pub(crate) fn current_settings_tab(&self) -> SettingsTab {
        let tabs = self.settings_tabs();
        if tabs.contains(&self.settings_tab) { self.settings_tab } else { tabs.into_iter().next().unwrap_or_default() }
    }

    /// The page with `plugin_id`'s settings (a blocker's "Open Settings"): the page its first
    /// field is on; Plugins while it waits for approval or has none.
    pub(crate) fn settings_tab_for(&self, plugin_id: &str) -> SettingsTab {
        let waiting = self.awaiting_approval().iter().any(|p| p.id() == plugin_id);
        let first = self.plugin_settings.get(plugin_id).and_then(|states| states.first());
        match first {
            Some(state) if !waiting => state.field.page.into(),
            _ => SettingsTab::Plugins,
        }
    }

    pub(crate) fn pick_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        if tab == SettingsTab::Mobile {
            self.mobile_check(cx);
        }
        cx.notify();
    }

    // ----- Space on your phone (Settings ▸ Mobile; the server does it) --------------------------

    /// Look at Tailscale again (the page was opened, or Check again).
    pub(crate) fn mobile_check(&mut self, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |_, _| host.mobile_check().await).detach();
    }

    pub(crate) fn set_mobile(&mut self, on: bool, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            if let Err(e) = host.mobile_enable(on).await {
                let _ = this.update(cx, |this, cx| {
                    this.banner = Some(format!("Couldn't change Space on your phone: {e:#}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn mobile_pair(&mut self, show: bool, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |_, _| host.mobile_pair(show).await).detach();
    }

    pub(crate) fn mobile_forget(&mut self, id: String, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |_, _| host.mobile_forget(&id).await).detach();
    }

    pub(crate) fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_settings {
            self.close_settings(window, cx);
        } else {
            self.open_settings(window, cx);
        }
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings = true;
        // Its pages are listed in the sidebar: show it.
        if !self.sidebar_open {
            self.toggle_sidebar(cx);
        }
        // Off the composer (it's hidden), so Esc reaches the page.
        window.focus(&self.focus, cx);
        self.refresh_permission(cx);
        cx.notify();
    }

    /// Back to the current thread.
    pub(crate) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_settings = false;
        match self.selected {
            Some(key) => self.select_inner(key, false, window, cx),
            None => cx.notify(),
        }
    }

    /// Ask macOS whether notifications are allowed (answers on another thread).
    pub(crate) fn refresh_permission(&mut self, cx: &mut Context<Self>) {
        let answer = notify::permission();
        cx.spawn(async move |this, cx| {
            if let Ok(permission) = answer.await {
                let _ = this.update(cx, |this, cx| {
                    if this.permission != permission {
                        this.permission = permission;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    pub(crate) fn allow_notifications(&mut self, cx: &mut Context<Self>) {
        let answered = notify::request_permission();
        cx.spawn(async move |this, cx| {
            let _ = answered.await;
            let _ = this.update(cx, |this, cx| this.refresh_permission(cx));
        })
        .detach();
    }

    pub(crate) fn set_default_model(&mut self, model: Option<ModelInfo>, cx: &mut Context<Self>) {
        self.settings.update(|s| s.new_threads.model = model.map(|m| ModelRef { provider: m.provider, id: m.id }));
        self.send_thread_defaults();
        cx.notify();
    }

    pub(crate) fn set_default_thinking(&mut self, level: Option<String>, cx: &mut Context<Self>) {
        self.settings.update(|s| s.new_threads.thinking_level = level);
        self.send_thread_defaults();
        cx.notify();
    }

    pub(crate) fn set_swipe_pane(&mut self, pane: SwipePane, cx: &mut Context<Self>) {
        self.settings.update(|s| s.trackpad.swipe = pane);
        cx.notify();
    }

    /// How many days done threads are kept (`None`: never deleted); the ones older than that
    /// are deleted now.
    pub(crate) fn set_keep_done_days(&mut self, days: Option<u32>, cx: &mut Context<Self>) {
        self.settings.update(|s| s.threads.keep_done_days = days);
        self.purge_done_threads(cx);
        cx.notify();
    }

    pub(crate) fn set_default_mode(&mut self, mode: Option<String>, cx: &mut Context<Self>) {
        self.settings.update(|s| s.new_threads.permission_mode = mode);
        self.sync_session_modes();
        cx.notify();
    }

    /// Save a plugin setting from its Settings field. The plugin checks a new value first:
    /// the field shows "Checking…", then the outcome (a rejected value isn't stored; one that
    /// couldn't be checked can be saved anyway).
    pub(crate) fn save_plugin_setting(
        &mut self,
        plugin_id: String,
        key: String,
        kind: SaveKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let field = (plugin_id.clone(), key.clone());
        let input = self.setting_inputs.get(&field).map(|(i, _)| i.clone());
        let value = match kind {
            SaveKind::Clear => None,
            SaveKind::Checked | SaveKind::Anyway => {
                let v = input.as_ref().map(|i| i.read(cx).value().trim().to_string()).unwrap_or_default();
                if v.is_empty() {
                    return;
                }
                Some(v)
            }
        };
        let secret = self
            .plugin_settings
            .get(&plugin_id)
            .and_then(|fields| fields.iter().find(|f| f.field.key == key))
            .is_some_and(|f| f.field.kind == space_core::protocol::service::SettingKind::Secret);
        self.field_checks.insert(field.clone(), if value.is_some() { FieldCheck::Checking } else { FieldCheck::Idle });
        let host = self.host.clone();
        let force = kind == SaveKind::Anyway;
        cx.spawn_in(window, async move |this, cx| {
            let result = host.set_setting(&plugin_id, &key, value.clone(), force).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let check = match result {
                    Ok(()) => {
                        // Text values live in the settings file (secrets only in the Keychain).
                        if !secret {
                            let (id, k, v) = (plugin_id.clone(), key.clone(), value.clone());
                            this.settings.update(|s| {
                                let map = s.plugins.settings.entry(id).or_default();
                                match v {
                                    Some(v) => map.insert(k, v),
                                    None => map.remove(&k),
                                };
                            });
                        }
                        if let Some(input) = &input {
                            input.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        if value.is_some() { FieldCheck::Saved } else { FieldCheck::Idle }
                    }
                    Err(SettingError::Invalid(m)) => FieldCheck::Invalid(m.into()),
                    Err(SettingError::Unverifiable(m)) => FieldCheck::Unverifiable(m.into()),
                    Err(SettingError::Failed(e)) => {
                        this.banner = Some(format!("Couldn't save the setting: {e}"));
                        FieldCheck::Idle
                    }
                };
                this.field_checks.insert(field, check);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Set a switch or model setting of a plugin (`None` clears it), saved once the plugin has it.
    pub(crate) fn set_plugin_value(&mut self, plugin_id: String, key: String, value: Option<String>, cx: &mut Context<Self>) {
        let host = self.host.clone();
        cx.spawn(async move |this, cx| {
            let result = host.set_setting(&plugin_id, &key, value.clone(), false).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.settings.update(|s| {
                        let values = s.plugins.settings.entry(plugin_id).or_default();
                        match value {
                            Some(v) => values.insert(key, v),
                            None => values.remove(&key),
                        };
                    }),
                    Err(e) => this.banner = Some(format!("Couldn't save the setting: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Turn a service plugin on or off (saved; takes effect at once).
    pub(crate) fn set_plugin_enabled(&mut self, plugin_id: String, enabled: bool, cx: &mut Context<Self>) {
        if self.host.plugin(&plugin_id).is_some_and(|p| p.manifest.required) {
            return; // required guards stay on
        }
        self.settings.update(|s| {
            s.plugins.disabled.retain(|id| *id != plugin_id);
            if !enabled {
                s.plugins.disabled.push(plugin_id.clone());
            }
        });
        self.host.set_disabled(self.settings.settings.plugins.disabled.iter().cloned());
        if enabled {
            let host = self.host.clone();
            cx.spawn(async move |_, _| host.start_services().await).detach();
        } else {
            self.plugin_settings.remove(&plugin_id);
            self.plugin_status.insert(plugin_id, PluginStatus::Stopped);
        }
        cx.notify();
    }

    /// Approve or deny a plugin from your home or project folder (saved). An approved one
    /// starts at once.
    pub(crate) fn answer_plugin_approval(&mut self, plugin_id: String, approved: bool, cx: &mut Context<Self>) {
        if let Err(e) = self.host.answer_approval(&plugin_id, approved) {
            self.banner = Some(format!("Couldn't save your answer: {e:#}"));
        } else if approved && self.agent_id.as_deref() == Some(plugin_id.as_str()) {
            self.restart_agent(cx);
        } else if approved {
            let host = self.host.clone();
            cx.spawn(async move |_, _| host.start_services().await).detach();
        }
        cx.notify();
    }
}

/// What a Settings field's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SaveKind {
    /// Save the field's value once the plugin has checked it.
    Checked,
    /// Save it although it couldn't be checked.
    Anyway,
    /// Remove the setting.
    Clear,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("space-settings-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("nested/settings.json")
    }

    #[test]
    fn defaults_when_missing_and_round_trip() {
        let path = temp("roundtrip");
        let mut store = SettingsStore::load(Some(path.clone()));
        assert_eq!(store.settings, Settings::default());
        assert!(!path.exists(), "loading never writes");
        store.update(|s| {
            s.new_threads.model = Some(ModelRef { provider: "stub".into(), id: "stub-fast".into() });
            s.new_threads.thinking_level = Some("high".into());
            s.new_threads.permission_mode = Some("locked".into());
            s.trackpad.swipe = SwipePane::Sidebar;
            s.plugins.disabled = vec!["alerts".into()];
        });
        let json = std::fs::read_to_string(&path).unwrap();
        assert!(json.contains("\"newThreads\"") && json.contains("\"thinkingLevel\""));
        assert!(json.contains("\"permissionMode\"") && json.contains("\"disabled\""));
        assert!(json.contains("\"swipe\": \"sidebar\""), "{json}");
        assert_eq!(SettingsStore::load(Some(path)).settings, store.settings);
    }

    #[test]
    fn partial_file_takes_defaults() {
        let s: Settings = serde_json::from_str(r#"{ "newThreads": { "thinkingLevel": "high" } }"#).unwrap();
        assert_eq!(s.new_threads.thinking_level.as_deref(), Some("high"));
        assert_eq!(s.plugins, Plugins::default());
        assert_eq!(s.threads.keep_done(), Some(30));
        let s: Settings = serde_json::from_str(r#"{ "threads": { "keepDoneDays": 7 } }"#).unwrap();
        assert_eq!(s.threads.keep_done(), Some(7));
        // Saved before threads were marked done rather than closed.
        let s: Settings = serde_json::from_str(r#"{ "threads": { "keepClosedDays": 7 } }"#).unwrap();
        assert_eq!(s.threads.keep_done(), Some(7));
    }

    #[test]
    fn typed_days_round_up_to_a_choice_and_never_is_kept() {
        let keep = |json: &str| serde_json::from_str::<Settings>(json).unwrap().threads.keep_done();
        // Typed before there were choices: a 45 is kept (and shown) as 90, past 90 as never, so
        // nothing goes sooner than asked.
        assert_eq!(keep(r#"{ "threads": { "keepDoneDays": 45 } }"#), Some(90));
        assert_eq!(keep(r#"{ "threads": { "keepDoneDays": 1 } }"#), Some(7));
        assert_eq!(keep(r#"{ "threads": { "keepDoneDays": 365 } }"#), None);
        assert_eq!(keep(r#"{ "threads": { "keepDoneDays": null } }"#), None);
        let path = temp("never");
        let mut store = SettingsStore::load(Some(path.clone()));
        store.update(|s| s.threads.keep_done_days = None);
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"keepDoneDays\": null"));
        assert_eq!(SettingsStore::load(Some(path)).settings.threads.keep_done(), None);
    }

    #[test]
    fn corrupt_file_loads_defaults_and_is_kept_until_a_change() {
        let path = temp("corrupt");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{ not json").unwrap();
        let mut store = SettingsStore::load(Some(path.clone()));
        assert_eq!(store.settings, Settings::default());
        store.update(|_| {});
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        store.update(|s| s.new_threads.thinking_level = Some("low".into()));
        assert_eq!(SettingsStore::load(Some(path)).settings.new_threads.thinking_level.as_deref(), Some("low"));
    }
}
