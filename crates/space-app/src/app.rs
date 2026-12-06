//! The main window: thread sidebar, thread view with composer.
//!
//! State lives here; rendering is in [`crate::view`]. Bridge: `space-core` runs on a tokio
//! runtime and its async methods spawn onto it internally, so GPUI tasks (`cx.spawn`) await
//! them directly. Host events arrive on a tokio mpsc receiver that a GPUI foreground task
//! drains in batches.
//!
//! Focus model: the root element tracks its own focus handle, so a mouse-down on anything
//! that is not itself focusable moves focus to the root. That clears the composer's focus
//! state (and any keyboard focus ring) the way clicking empty space does in a browser.
//! Thread selection and "new thread" explicitly focus the composer.
//!
//! Settings (⌘,) replace the thread view in the main column; the sidebar stays. Esc, ⌘, again,
//! Back, ⌘N or picking a thread leave them.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use gpui::component::input::{self, InputEvent, InputState, TextareaState};
use gpui::*;
use space_client::{AgentHandle, EventReceiver, Host};
use space_core::protocol::service::{BlockerAction, CatalogEntry};
use space_core::protocol::{CATALOG_PERMISSION_MODES, ConfigureSession, ModelInfo};
use space_core::{Approval, DiscoveredPlugin, HostEvent, PermissionDecision, PluginStatus, SessionEvent, SessionId, SettingState};
use space_ui::components::settings::FieldCheck;

pub use space_ui::actions::{
    CloseSettings, CloseThread, InstallCli, MarkDone, DeleteThread, CyclePermissionMode, FocusComposer, NextThread, PreviousThread, GoBack, GoForward, NewThread, OpenSettings, Quit, RecallNext, RecallPrevious, UndoRewind, CompleteCommand,
    ScrollToBottom,
    ToggleSidebar,
    ToggleTrajectory, OpenInLastApp,
    ClosePaneTab, MaximizePane, NewPaneTab, NextPaneTab, PreviousPaneTab, TerminalClear, TerminalCopy, TerminalPaste,
    ToggleRightPane, ShowTerminal, ShowFiles, ShowSideChat, ShowChanges, OpenFind, FindNext, FindPrevious, CloseFind, ToggleSearch, ToggleDoneView, CloseSearch, SearchUp, SearchDown, RenameThread, TogglePinThread,
};
use space_ui::assets::SpaceAssets;
use space_ui::components::composer;
use space_ui::components::follow_scroll::FollowList;
use space_ui::format;

#[cfg(feature = "dev")]
use crate::devscript;
use crate::notify::{self, NotificationPermission};
use crate::settings::SettingsStore;
use crate::threads::Thread;

/// Where ⌘↓ means Scroll to Bottom inside the composer: a single-line textarea. Bound after
/// gpui-component's own `cmd-down` (MoveToEnd, context `Input`), so it wins at equal depth.
const SCROLL_IN_COMPOSER: &str = "Input && !ComposerMultiline";
const DEFAULT_AGENT: &str = "claude-agent";

pub struct Options {
    pub project_dir: PathBuf,
    /// No folder came with the launch: once the saved threads are listed, new threads start in
    /// the folder of the one used last (instead of `project_dir`, the home folder).
    pub last_folder: bool,
    /// Plugin id of the agent to run (default `claude-agent`, else the first agent plugin).
    pub agent: Option<String>,
    /// Threads to open at launch (newest last); empty: one new thread.
    pub seed: Vec<SeedThread>,
    /// Index into `seed` of the thread to select (default: the last).
    pub select: Option<usize>,
    /// Post the notifications plugins ask for (the alerts plugin: when a turn finishes). Off for
    /// scenarios; `SPACE_NOTIFY=0` turns it off too.
    pub notify: bool,
    /// Settings file (`None`: in memory only). Scenarios use a temp file.
    pub settings_path: Option<PathBuf>,
    /// Open on the Settings page.
    pub open_settings: bool,
    /// Dev scenarios: show the selected thread's trajectory.
    pub open_trajectory: bool,
    /// Dev scenarios: open the selected thread's terminal pane.
    pub open_terminal: bool,
    /// Dev scenarios: open the selected thread's right pane on Files.
    pub open_files: bool,
    /// Dev scenarios: open the selected thread's right pane on Changes.
    pub open_changes: bool,
}

/// A thread opened at launch: an optional prompt sent once its session exists and an
/// optional composer draft.
#[derive(Debug, Clone, Default)]
pub struct SeedThread {
    pub prompt: Option<String>,
    pub cwd: Option<PathBuf>,
    pub draft: Option<String>,
    /// Permission mode for the thread (a `permission-modes` id).
    pub mode: Option<String>,
    /// Dev scenarios: hold the transcript this far above the bottom, as if scrolled up.
    pub scrolled_up: Option<f32>,
    /// Dev scenarios: images sent with `prompt`, and images in the draft.
    pub images: Vec<PathBuf>,
    pub draft_images: Vec<PathBuf>,
    /// Dev scenarios: pinned (listed at the top of the sidebar).
    pub pinned: bool,
    /// Dev scenarios: a quote sent with `prompt`, and one in the composer.
    pub quote: Option<String>,
    pub draft_quote: Option<String>,
    /// Dev scenarios: messages sent after `prompt`, one per turn.
    pub followups: Vec<String>,
}

/// What the process opens.
pub enum Launch {
    App(Options),
    /// Dev only: just the component gallery.
    Gallery,
}

/// Shortcuts fire once per press: while a ⌘ shortcut is held, macOS sends repeated key-downs,
/// and each would run its action again (⌘B toggling the sidebar on and off). Swallowing them
/// here, before key bindings and the menu bar see them, covers every shortcut. Typing and
/// plain editing keys (arrows, delete) still repeat.
fn ignore_held_shortcuts(cx: &mut App) {
    cx.intercept_keystrokes(|e, _, cx| {
        if e.keystroke.modifiers.platform && current_key_down_is_repeat() {
            cx.stop_propagation();
        }
    })
    .detach();
}

/// Whether the key event macOS is delivering right now is an auto-repeat. GPUI's interceptors
/// don't get the event's `is_held`, but they run while AppKit is handling it.
fn current_key_down_is_repeat() -> bool {
    use objc2_app_kit::{NSApplication, NSEventType};
    let Some(mtm) = objc2_foundation::MainThreadMarker::new() else { return false };
    NSApplication::sharedApplication(mtm)
        .currentEvent()
        .is_some_and(|e| e.r#type() == NSEventType::KeyDown && e.isARepeat())
}

pub fn run(host: Host, events: EventReceiver, launch: Launch) {
    gpui::application().with_assets(SpaceAssets).run(move |cx: &mut App| {
        init(cx);
        // Images in replies that come from the web (https only; see `reply_image_source`).
        match reqwest_client::ReqwestClient::user_agent(&format!("Space/{}", env!("CARGO_PKG_VERSION"))) {
            Ok(client) => cx.set_http_client(std::sync::Arc::new(client)),
            Err(e) => tracing::warn!("no HTTP client for images: {e:#}"),
        }
        launch_app(host, events, launch, cx);
    });
}

/// What every Space app sets up before a window: GPUI and Space's UI, key bindings.
pub(crate) fn init(cx: &mut App) {
        gpui::init(cx);
        space_ui::init(cx);
        #[cfg(feature = "dev")]
        crate::dev::init(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-n", NewThread, None),
            KeyBinding::new("cmd-b", ToggleSidebar, None),
            KeyBinding::new("cmd-[", GoBack, None),
            KeyBinding::new("cmd-]", GoForward, None),
            // The composer would otherwise take these as indent/outdent.
            KeyBinding::new("cmd-[", GoBack, Some("Input")),
            KeyBinding::new("cmd-]", GoForward, Some("Input")),
            KeyBinding::new("cmd-l", FocusComposer, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-shift-r", CyclePermissionMode, None),
            KeyBinding::new("cmd-shift-t", ToggleTrajectory, None),
            KeyBinding::new("cmd-shift-p", TogglePinThread, None),
            KeyBinding::new("cmd-o", OpenInLastApp, None),
            // ⌘↓ scrolls the transcript to the bottom, also from the composer (where the
            // textarea would move the caret to the end) unless its text spans several lines.
            // Not context-free: a `None` binding counts as the deepest match and would beat
            // the textarea's own MoveToEnd even in a multi-line composer.
            KeyBinding::new("cmd-down", ScrollToBottom, Some("Space")),
            KeyBinding::new("cmd-down", ScrollToBottom, Some(SCROLL_IN_COMPOSER)),
            KeyBinding::new("escape", CloseSettings, Some("Space")),
            // ↑ on the composer's first line / ↓ on its last step through the thread's sent
            // messages; otherwise they reach the text field (its MoveUp/MoveDown).
            // ⌘Z undoes the last rewind when no text field is focused (in the composer, too, while
            // it holds nothing of yours since: see `rewind::undo_key`).
            KeyBinding::new("cmd-z", UndoRewind, Some("Space")),
            KeyBinding::new("up", RecallPrevious, Some("Composer > Input")),
            KeyBinding::new("down", RecallNext, Some("Composer > Input")),
            // Tab completes the `/` menu's selected command; with the menu closed it goes on.
            KeyBinding::new("tab", CompleteCommand, Some("Composer > Input")),
            KeyBinding::new("cmd-q", Quit, None),
            // The right pane, from anywhere: ⌘J (or ⌃`, as in VS Code) Terminal, ⌘⌥B show / hide,
            // ⌘P the file tree; the rest while a terminal has focus. ⌘J is bound after ⌃`, so
            // menus and tooltips show it.
            KeyBinding::new("ctrl-`", ShowTerminal, None),
            KeyBinding::new("cmd-j", ShowTerminal, None),
            KeyBinding::new("cmd-alt-b", ToggleRightPane, None),
            KeyBinding::new("cmd-p", ShowFiles, None),
            KeyBinding::new("cmd-shift-l", ShowSideChat, None),
            KeyBinding::new("ctrl-shift-g", ShowChanges, None),
            // Maximize the right pane, from anywhere (the terminal would take the key otherwise).
            KeyBinding::new("cmd-shift-enter", MaximizePane, None),
            KeyBinding::new("cmd-shift-enter", MaximizePane, Some("Terminal")),
            // ⌘W only takes the thread out of view (to a new thread, as ⌘N; ⌘[ brings it back);
            // marking it done is ⇧⌘W, so a stray ⌘W (meant for a tab) can't send it away.
            KeyBinding::new("cmd-w", CloseThread, None),
            KeyBinding::new("cmd-shift-w", MarkDone, None),
            // ⌘⌫ deletes the done thread being read. Text fields keep their own ⌘⌫ (delete to
            // the line's start): bound after, at the same depth, so they win; an empty composer
            // passes it on (`view.rs`). The terminal sends it to the shell.
            KeyBinding::new("cmd-backspace", DeleteThread, None),
            KeyBinding::new("cmd-backspace", input::DeleteToBeginningOfLine, Some("Input")),
            KeyBinding::new("cmd-backspace", gpui::NoAction, Some("Terminal")),
            KeyBinding::new("cmd-r", RenameThread, None),
            KeyBinding::new("cmd-alt-down", NextThread, None),
            KeyBinding::new("cmd-alt-up", PreviousThread, None),
            // In the pane: ⌘W closes the shown tab (Changes first closes its open file), ⌘T
            // opens a new one, ⌃Tab steps through them. A binding without a context matches at
            // the focused element, so each place focus can be needs its own.
            KeyBinding::new("cmd-w", ClosePaneTab, Some("Terminal")),
            KeyBinding::new("cmd-w", ClosePaneTab, Some("PaneTab")),
            KeyBinding::new("cmd-w", ClosePaneTab, Some("Files")),
            KeyBinding::new("cmd-w", ClosePaneTab, Some("FileTree")),
            KeyBinding::new("cmd-w", ClosePaneTab, Some("Files > Input")),
            KeyBinding::new("cmd-w", ClosePaneTab, Some("SideChat > Composer > Input")),
            KeyBinding::new("cmd-w", ClosePaneTab, Some("Changes")),
            KeyBinding::new("cmd-w", ClosePaneTab, Some("Launcher > Input")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("Terminal")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("PaneTab")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("Files")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("FileTree")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("Files > Input")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("SideChat > Composer > Input")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("Changes")),
            KeyBinding::new("cmd-t", NewPaneTab, Some("Launcher > Input")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("Terminal")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("PaneTab")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("PaneTab")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("Terminal")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("Files")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("Files")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("FileTree")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("FileTree")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("Files > Input")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("Files > Input")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("SideChat > Composer > Input")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("SideChat > Composer > Input")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("Changes")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("Changes")),
            KeyBinding::new("ctrl-tab", NextPaneTab, Some("Launcher > Input")),
            KeyBinding::new("ctrl-shift-tab", PreviousPaneTab, Some("Launcher > Input")),
            KeyBinding::new("cmd-c", TerminalCopy, Some("Terminal")),
            KeyBinding::new("cmd-v", TerminalPaste, Some("Terminal")),
            KeyBinding::new("cmd-k", TerminalClear, Some("Terminal")),
            // These go to the shell: the window root takes Tab and Shift-Tab to move focus, and
            // Esc closes things in the app.
            KeyBinding::new("tab", gpui::NoAction, Some("Terminal")),
            KeyBinding::new("shift-tab", gpui::NoAction, Some("Terminal")),
            KeyBinding::new("escape", gpui::NoAction, Some("Terminal")),
            // Find in thread, from anywhere (beats the text field's own ⌘F); Esc in its field
            // closes it (bound after the field's Escape, so it wins at equal depth).
            KeyBinding::new("cmd-f", OpenFind, None),
            KeyBinding::new("cmd-g", FindNext, None),
            KeyBinding::new("cmd-shift-g", FindPrevious, None),
            KeyBinding::new("escape", CloseFind, Some("FindBar > Input")),
            // Thread search, from anywhere; in its field ↑/↓ move through the results and Esc
            // clears it, then closes it.
            KeyBinding::new("cmd-shift-f", ToggleSearch, None),
            KeyBinding::new("cmd-shift-d", ToggleDoneView, None),
            KeyBinding::new("escape", CloseSearch, Some("ThreadSearch > Input")),
            KeyBinding::new("up", SearchUp, Some("ThreadSearch > Input")),
            KeyBinding::new("down", SearchDown, Some("ThreadSearch > Input")),
        ]);
        ignore_held_shortcuts(cx);
        crate::native_edit::init();
}

/// The menus, the main window (or the gallery), and quitting with the last window.
fn launch_app(host: Host, events: EventReceiver, launch: Launch, cx: &mut App) {
        #[cfg(feature = "dev")]
        crate::hangs::start(cx);
        #[allow(unused_mut)]
        let mut menus = vec![
            Menu {
                name: "Space".into(),
                items: vec![
                    MenuItem::action("Settings…", OpenSettings),
                    MenuItem::action("Install Command Line Tool…", InstallCli),
                    MenuItem::separator(),
                    MenuItem::action("Quit Space", Quit),
                ],
                disabled: false,
            },
            Menu {
                name: "File".into(),
                items: vec![MenuItem::action("New Thread", NewThread),
                    MenuItem::action("Close Thread", CloseThread),
                    MenuItem::action("Rename Thread…", RenameThread),
                    MenuItem::action("Mark as Done or Reopen", MarkDone),
                    MenuItem::separator(),
                    MenuItem::action("Pin or Unpin Thread", TogglePinThread),
                    MenuItem::action("Open Thread's Folder", OpenInLastApp),
                ],
                disabled: false,
            },
            Menu {
                name: "Edit".into(),
                // The standard items carry AppKit's own actions (`cut:`, `selectAll:`…), so native
                // text fields (the rename sheet, open panels) get them too: AppKit only sends ⌘X,
                // ⌘C, ⌘V and ⌘A to a native field through these menu items. In Space's own
                // windows the keys reach the focused input first, as before. Undo and Redo in
                // native fields: see `native_edit`.
                items: vec![
                    MenuItem::os_action("Undo", input::Undo, OsAction::Undo),
                    MenuItem::os_action("Redo", input::Redo, OsAction::Redo),
                    MenuItem::separator(),
                    MenuItem::os_action("Cut", input::Cut, OsAction::Cut),
                    MenuItem::os_action("Copy", input::Copy, OsAction::Copy),
                    MenuItem::os_action("Paste", input::Paste, OsAction::Paste),
                    MenuItem::os_action("Select All", input::SelectAll, OsAction::SelectAll),
                    MenuItem::separator(),
                    MenuItem::action("Search Threads", ToggleSearch),
                    MenuItem::action("Find…", OpenFind),
                    MenuItem::action("Find Next", FindNext),
                    MenuItem::action("Find Previous", FindPrevious),
                ],
                disabled: false,
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Toggle Sidebar", ToggleSidebar),
                    MenuItem::action("Done Threads", ToggleDoneView),
                    MenuItem::separator(),
                    MenuItem::action("Back", GoBack),
                    MenuItem::action("Forward", GoForward),
                    MenuItem::action("Next Thread", NextThread),
                    MenuItem::action("Previous Thread", PreviousThread),
                    MenuItem::separator(),
                    MenuItem::action("Trajectory", ToggleTrajectory),
                    MenuItem::separator(),
                    MenuItem::action("Right Pane", ToggleRightPane),
                    MenuItem::action("Terminal", ShowTerminal),
                    MenuItem::action("Files", ShowFiles),
                    MenuItem::action("Side Chat", ShowSideChat),
                    MenuItem::action("Changes", ShowChanges),
                    MenuItem::separator(),
                    MenuItem::action("Scroll to Bottom", ScrollToBottom),
                    MenuItem::action("Focus Composer", FocusComposer),
                    MenuItem::action("Next Permission Mode", CyclePermissionMode),
                ],
                disabled: false,
            },
        ];
        #[cfg(feature = "dev")]
        menus.push(crate::dev::menu());
        cx.set_menus(menus);
        // Quit when the last window closes (the gallery is a second window).
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // Dock icon (and notification registration when bundled), for the gallery too.
        let clicks = notify::init();

        let options = match launch {
            Launch::App(options) => options,
            Launch::Gallery => {
                #[cfg(feature = "dev")]
                if let Some(handle) = space_ui::gallery::open(cx) {
                    devscript::spawn_from_env(handle, cx);
                }
                return;
            }
        };

        // Space never makes itself the active app (only a click on its notification does): when
        // you open it from the Dock, Finder or Spotlight, macOS activates it already, and a start
        // from a script or terminal (`just apps`, `just run`, test runs) must leave you where you
        // are; with a tiling window manager, an app that activates itself pulls you to its
        // workspace. Its window is still the app's key window, for when you switch to it.
        // A window an input script drives (test runs) never takes the keyboard: scripted keys
        // go through GPUI, and your typing stays where you are.
        #[cfg(feature = "dev")]
        let scripted = devscript::active();
        #[cfg(not(feature = "dev"))]
        let scripted = false;
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let window_options = WindowOptions {
            focus: !scripted,
            titlebar: Some(TitlebarOptions {
                title: Some("Space".into()),
                appears_transparent: true,
                // Vertically centered in the 36px title bar (the buttons are ~14px tall).
                traffic_light_position: Some(point(px(13.), px(11.))),
            }),
            // The title bar is drawn by the app, which moves the window itself.
            app_owns_titlebar_drag: true,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(760.), px(520.))),
            // While another app is in front (the agent works while you're elsewhere), what moves
            // here draws at 10 fps, not GPUI's default 30: a working thread's spinner and dots
            // cost a third (docs/performance.md, Energy). Input still draws at once.
            inactive_frame_interval: Some(space_ui::theme::motion::INACTIVE_FRAME_INTERVAL),
            ..Default::default()
        };
        let (handle, space) = open_main_window(window_options, host, events, options, clicks, cx);
        // ⌘Q with another window in front (the gallery) or none: ask in the main window.
        let space = space.downgrade();
        cx.on_action(move |_: &Quit, cx| {
            let asked = handle.update(cx, |_, window, cx| space.update(cx, |this, cx| this.quit(window, cx)).is_ok());
            if !matches!(asked, Ok(true)) {
                cx.quit();
            }
        });
        #[cfg(feature = "dev")]
        devscript::spawn_from_env(handle, cx);
        let _ = handle;
}

/// Space's window, on `host`. `clicks`: the notifications clicked (a thread's key each).
pub(crate) fn open_main_window(
    window_options: WindowOptions,
    host: Host,
    events: EventReceiver,
    options: Options,
    clicks: futures::channel::mpsc::UnboundedReceiver<u64>,
    cx: &mut App,
) -> (AnyWindowHandle, Entity<SpaceApp>) {
    gpui::open_window(window_options, cx, |window, cx| {
        let space = cx.new(|cx| SpaceApp::new(host, events, options, clicks, window, cx));
        space.update(cx, |app, cx| app.regions = Some(crate::regions::Regions::new(cx)));
        space
    })
    .expect("failed to open window")
}

pub struct SpaceApp {
    pub(crate) host: Host,
    /// The sidebar, transcript and composer as views of their own (`regions`); made right after
    /// the app, before its first frame.
    pub(crate) regions: Option<crate::regions::Regions>,
    /// Opened without a folder: start in the last used one once the saved threads are listed.
    pub(crate) last_folder: bool,
    /// The window it's in, for work that arrives without one (a shell that exits).
    pub(crate) window_handle: AnyWindowHandle,
    pub(crate) project_dir: PathBuf,
    pub(crate) agent_id: Option<String>,
    pub(crate) agent: Option<AgentHandle>,
    pub(crate) agent_status: PluginStatus,
    pub(crate) notify: bool,
    pub(crate) threads: Vec<Thread>,
    pub(crate) next_key: u64,
    pub(crate) selected: Option<u64>,
    pub(crate) back: Vec<u64>,
    pub(crate) forward: Vec<u64>,
    pub(crate) session_threads: HashMap<SessionId, u64>,
    pub(crate) orphans: HashMap<SessionId, Vec<SessionEvent>>,
    pub(crate) input: Entity<TextareaState>,
    pub(crate) focus: FocusHandle,
    /// The selected thread's transcript; every thread opens at the bottom.
    pub(crate) transcript_scroll: FollowList,
    /// The shown thread's streaming reply (its index, how much is shown), for its blocks.
    pub(crate) transcript_streaming: Option<(usize, usize)>,
    /// The transcript list's blocks as last given to it (their kind and first item), and whose
    /// thread: what changed is spliced, not the whole list re-measured.
    pub(crate) transcript_list_ids: std::cell::RefCell<ListIds>,
    pub(crate) sidebar_open: bool,
    /// The window's width when last resized: only narrowing closes panels (`fit`).
    pub(crate) window_width: f32,
    /// What narrowing closed, in order, to reopen on widening (`fit`).
    pub(crate) auto_closed: Vec<crate::fit::Closed>,
    /// The sidebar's shown fraction, sliding toward `sidebar_open`.
    pub(crate) sidebar_shown: space_ui::theme::motion::Spring,
    /// How far the current thread's terminal pane is shown (0..1), and the thread it's for:
    /// switching threads snaps it instead of sliding.
    pub(crate) terminal_shown: space_ui::theme::motion::Spring,
    pub(crate) terminal_shown_for: Option<u64>,
    /// How far the current thread's pane is maximized (0: beside the chat, 1: over it), and the
    /// thread it's for (switching threads snaps it).
    pub(crate) pane_max: space_ui::theme::motion::Spring,
    pub(crate) pane_max_for: Option<u64>,
    pub(crate) banner: Option<String>,
    /// The update notice closed (until the update moves on).
    pub(crate) update_closed: Option<(String, space_core::remote::UpdateStage, bool)>,
    /// The image viewer: a message's pictures and the one shown.
    pub(crate) viewer: Option<(Vec<space_ui::components::images::Pic>, usize)>,
    pub(crate) viewer_focus: FocusHandle,
    /// A pasted text open to read: its text and length in characters (focus: `viewer_focus`).
    pub(crate) paste_view: Option<(SharedString, u64)>,
    /// The quit alert is up (a second ⌘Q doesn't open another).
    pub(crate) asking_to_quit: bool,
    /// "Open in": the known apps installed, their icons, and whether its menu is open.
    pub(crate) open_in_apps: Vec<crate::open_in::Installed>,
    pub(crate) open_in_icons: crate::open_in::Icons,
    pub(crate) open_in_menu: bool,
    /// Shared threads' links, and the share button's state.
    pub(crate) shares: crate::share::Shares,
    /// The Files view: each thread's tree (in memory), and its filter, list and watcher.
    pub(crate) file_trees: HashMap<u64, crate::files::Tree>,
    pub(crate) file_tabs: HashMap<u64, crate::files_view::FileTabs>,
    /// Files opened lately, newest first, per thread (the launcher lists them).
    pub(crate) recent_files: HashMap<u64, Vec<std::path::PathBuf>>,
    /// The pane's new tab.
    pub(crate) launcher: crate::pane::Launcher,
    /// A tab with nothing of its own to focus (a terminal starting, or that couldn't start), so
    /// the pane's keys still work there.
    pub(crate) pane_focus: FocusHandle,
    pub(crate) files: crate::files_view::FilesView,
    /// The folder menu's branch page while it's open.
    pub(crate) branch_menu: Option<crate::branches::BranchMenu>,
    /// The right pane's Changes mode: each folder's state, its focus, and the watcher on the
    /// shown one.
    pub(crate) changes: crate::changes::ChangesByFolder,
    pub(crate) changes_focus: FocusHandle,
    pub(crate) changes_watch: Option<crate::changes::ChangesWatch>,
    /// A finished selection in the transcript that can be quoted: its thread and text.
    pub(crate) quote_offer: Option<(u64, String)>,
    pub(crate) transcript_area: crate::quote::Area,
    /// The trajectory view: which threads show it, the shown one's data, the search field.
    pub(crate) trajectories: crate::trajectory::Trajectories,
    /// The message row that shows "Copied" for a moment, and the one whose usage panel is open.
    pub(crate) copied: Option<String>,
    /// The shown thread's streaming reply, revealed at an even pace.
    pub(crate) stream_reveal: std::rc::Rc<std::cell::RefCell<space_ui::components::turns::StreamReveal>>,
    pub(crate) usage_open: Option<String>,
    /// Draft images are told apart by this (they're prepared in the background).
    pub(crate) next_image_id: u64,
    /// Find in thread (⌘F), made when first opened.
    pub(crate) find: Option<crate::find::Find>,
    /// Thread search (⇧⌘F), made when first opened.
    pub(crate) search: Option<crate::search::Search>,
    /// The shown thread's replies' text views (see [`crate::find`]).
    pub(crate) replies: crate::find::Replies,
    /// Recently shown threads' replies' text views, newest first (see [`crate::find`]).
    pub(crate) kept_replies: Vec<crate::find::Replies>,
    /// The sidebar's thread list (which rows are in view, for ⌘ numbers).
    /// The sidebar's rows, as a list (only those on screen are built).
    pub(crate) sidebar_list: ListState,
    /// What the sidebar's list was last given: its mode and its rows' ids (`sync_sidebar_list`).
    pub(crate) sidebar_ids: std::cell::RefCell<(Option<crate::view::SidebarMode>, Vec<u64>)>,
    /// ⌘ alone is held: ⌘ and digits go to a sidebar row.
    pub(crate) cmd_alone: bool,
    /// ⌘ alone has been held a while: the sidebar shows the rows' numbers (see `jump`).
    pub(crate) cmd_numbers: bool,
    /// Counts ⌘ presses, so a wait for the numbers from an earlier one does nothing.
    pub(crate) cmd_press: u64,
    /// Digits typed while ⌘ is held: the row to go to when it's let go.
    pub(crate) cmd_digits: String,
    /// Another ⌘ shortcut was pressed while ⌘ is held: no numbers until it's pressed again.
    pub(crate) cmd_other: bool,
    /// Done threads kept to be reopened (their saved summaries).
    pub(crate) done_threads: Vec<space_core::protocol::service::ThreadMeta>,
    /// The sidebar shows the Done view (only done threads) instead of the inbox.
    pub(crate) done_view: bool,
    /// Rows selected beside the thread shown (⌘-click, ⇧-click).
    pub(crate) marks: crate::select::Marks,
    /// Each folder's project, as worked out this launch ([`SpaceApp::project_of`]).
    pub(crate) project_cache: std::cell::RefCell<std::collections::HashMap<PathBuf, PathBuf>>,
    /// Each folder's git branch, as last read (`make_thread`, `reread_branch`).
    pub(crate) branch_cache: std::cell::RefCell<std::collections::HashMap<PathBuf, Option<String>>>,
    /// The composer says sending reopens the thread (a done thread is open to read).
    pub(crate) composer_reopens: bool,
    pub(crate) settings: SettingsStore,
    /// The Settings page replaces the thread view.
    pub(crate) show_settings: bool,
    /// The Settings section shown (the sidebar lists them while Settings is open); kept for the
    /// next time it opens.
    pub(crate) settings_tab: space_ui::components::settings::SettingsTab,
    /// Models, thinking levels and slash commands from the latest `_space/status` that listed them.
    pub(crate) agent_models: Option<Vec<ModelInfo>>,
    pub(crate) agent_levels: Option<Vec<String>>,
    pub(crate) agent_commands: Option<Vec<space_core::protocol::CommandInfo>>,
    pub(crate) permission: NotificationPermission,
    /// The `permission-modes` catalog (empty until a plugin publishes it).
    pub(crate) permission_modes: Vec<CatalogEntry>,
    /// Service plugins' settings, by plugin id.
    pub(crate) plugin_settings: BTreeMap<String, Vec<SettingState>>,
    /// Service plugins' process status, by plugin id.
    pub(crate) plugin_status: HashMap<String, PluginStatus>,
    /// Settings-page fields, by (plugin id, key), with the placeholder they show.
    pub(crate) setting_inputs: HashMap<(String, String), (Entity<InputState>, Option<String>)>,
    /// How each field's last save went, by (plugin id, key).
    pub(crate) field_checks: HashMap<(String, String), FieldCheck>,
    /// A mode that needs confirming before the thread switches to it: (thread, mode id).
    pub(crate) pending_confirm: Option<(u64, String)>,
    /// When something last kept the agent busy (see `idle`), and whether it was stopped for
    /// being idle (it starts again when you write).
    pub(crate) agent_activity: std::time::Instant,
    pub(crate) agent_asleep: bool,
    /// The `claude` CLI claude-agent needs was found (checked at launch and on each restart).
    pub(crate) claude_cli: bool,
    pub(crate) _subscriptions: Vec<Subscription>,
    /// Going back to an earlier message: its notice, rewind mode and the message editor.
    pub(crate) rewind: crate::rewind::RewindUi,
    /// ⌘ is held (the composer's send button shows "after this step").
    pub(crate) cmd_held: bool,
    /// The composer's `/` menu.
    pub(crate) slash: crate::slash::SlashMenu,
    /// The trackpad gesture under way, for two-finger swipes.
    pub(crate) swipe: crate::swipe::SwipeTracker,
    pub(crate) terminals: crate::terminal::Terminals,
    /// Each thread's side chat (by the thread's key), made when it's first opened.
    pub(crate) side_chats: HashMap<u64, crate::side_chat::SideChat>,
    /// Side chats saved for threads, until they're opened.
    pub(crate) saved_sides: crate::side_chat::SavedSides,
    /// A side chat just deleted, for a moment, for Undo.
    pub(crate) deleted_side: Option<crate::side_chat::Deleted>,
    /// Composer drafts kept across restarts (see `drafts`).
    pub(crate) drafts: crate::drafts::Drafts,
    /// At launch, until the saved threads are listed: the saved thread shown last time (by id),
    /// to show again in place of the launch thread (its key) if that's still untouched.
    pub(crate) restore_shown: Option<(String, u64)>,
}

impl SpaceApp {
    /// Give the transcript's list its blocks: a new thread's resets it; otherwise only the blocks
    /// from the first that changed are replaced (a streamed turn grows in place).
    pub(crate) fn sync_transcript_list(&self, key: u64, blocks: &[space_ui::components::transcript::Block]) {
        let ids: Vec<_> = blocks.iter().map(|b| (b.kind, b.items.start)).collect();
        let mut seen = self.transcript_list_ids.borrow_mut();
        let list = self.transcript_scroll.state();
        if seen.0 != Some(key) {
            list.reset(ids.len());
        } else if seen.1 != ids {
            let common = seen.1.iter().zip(&ids).take_while(|(a, b)| a == b).count();
            list.splice(common..seen.1.len(), ids.len() - common);
        }
        *seen = (Some(key), ids);
    }

    /// Give the sidebar's list its rows: another mode's (inbox, Done, search, Settings) resets
    /// it; otherwise only the rows from the first that changed are replaced.
    pub(crate) fn sync_sidebar_list(&self, mode: crate::view::SidebarMode, ids: Vec<u64>) {
        let mut seen = self.sidebar_ids.borrow_mut();
        if seen.0 != Some(mode) {
            self.sidebar_list.reset(ids.len());
        } else if seen.1 != ids {
            let common = seen.1.iter().zip(&ids).take_while(|(a, b)| a == b).count();
            self.sidebar_list.splice(common..seen.1.len(), ids.len() - common);
        }
        *seen = (Some(mode), ids);
    }

    /// The window's regions (`regions`).
    pub(crate) fn regions(&self) -> &crate::regions::Regions {
        self.regions.as_ref().expect("the regions are made with the app")
    }

    fn new(
        host: Host,
        mut events: EventReceiver,
        options: Options,
        mut clicks: futures::channel::mpsc::UnboundedReceiver<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| composer::new_input(window, cx));
        let sub = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            #[cfg(feature = "dev")]
            if devscript::active() {
                match event {
                    InputEvent::Focus => eprintln!("script: composer focused"),
                    InputEvent::Blur => eprintln!("script: composer blurred"),
                    _ => {}
                }
            }
            match event {
                InputEvent::PressEnter { shift: false, secondary } => {
                    // Rewind mode: ⏎ edits the picked message, ⌘⏎ rewinds to it.
                    if this.act_on_picked(*secondary, window, cx) {
                        return;
                    }
                    if *secondary {
                        this.send_after_step(window, cx)
                    } else {
                        this.send(window, cx)
                    }
                }
                // Typing ends ↑/↓ recall (a recalled message is set without a change event), and
                // typing while the agent sleeps starts it, so it's up when you send.
                InputEvent::Change => {
                    // Keys meant for the side chat `/btw` just opened, before it's drawn.
                    if this.hand_off_to_side(window, cx) {
                        return;
                    }
                    this.end_recall();
                    this.leave_rewind_mode(cx);
                    let text = this.input.read(cx).value().to_string();
                    // `/btw` and a space: to the side chat, with what follows.
                    if let Some(rest) = crate::slash::side_opening(&text, &this.commands()).map(str::to_string) {
                        this.open_side_chat_with(&rest, window, cx);
                        return;
                    }
                    this.slash.edited(&text);
                    if !this.input.read(cx).value().trim().is_empty() {
                        this.wake_agent(cx);
                    }
                    // What's typed shows in the composer alone.
                    this.regions().composer_changed(cx);
                }
                // Send button state and the card's focus border follow the input.
                InputEvent::Focus | InputEvent::Blur => this.regions().composer_changed(cx),
                _ => {}
            }
        });

        // A clicked "finished" notification: bring the window forward on that thread.
        cx.spawn_in(window, async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(key) = clicks.next().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    cx.activate(true);
                    window.activate_window();
                    if this.thread(key).is_some() {
                        this.select_thread(key, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // The transcript's "2 minutes ago" labels: once a minute, the transcript alone (it's cached,
        // so nothing else would draw it again).
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                let alive = this.update(cx, |this, cx| {
                    if let Some(regions) = &this.regions {
                        regions.transcript_changed(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // "Last tried … ago · next try in …" counts live: redraw each second while shown.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.permission_modes.iter().any(|e| e.blocker.as_ref().is_some_and(|b| b.last_attempt_ms.is_some())) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        // Quitting: save what the threads haven't yet and the drafts, then stop the plugins,
        // each before what it requires.
        let quit = cx.on_app_quit(|this, cx| {
            // Sessions dropped from here on stay open on the server, for the next app.
            this.host.close();
            this.save_all_now();
            this.save_drafts(cx);
            this.host.shutdown();
            async {}
        });

        // The shared server went away (an update restarts it, or it crashed): its keeper starts
        // it again, with the agents still working. Once it answers, start again on it: the
        // threads, drafts and running turns all come back.
        if host.is_shared() {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    let Ok(gone) = this.update(cx, |this, _| this.host.is_disconnected()) else { return };
                    if gone {
                        break;
                    }
                }
                // Quit Server stops everything, this app too.
                if this.update(cx, |this, _| this.host.server_quitting()).unwrap_or(false) {
                    cx.update(|cx| cx.quit());
                    return;
                }
                tracing::info!("the server went away; waiting for it to come back");
                let _ = this.update(cx, |this, cx| {
                    this.banner = Some("Reconnecting to the Space server…".into());
                    cx.notify();
                });
                loop {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    let Ok(back) = this.update(cx, |this, _| this.host.server_answers()) else { return };
                    if back {
                        break;
                    }
                }
                tracing::info!("the server is back; starting again on it");
                let _ = this.update(cx, |this, cx| {
                    let exe = this.host.relaunch_into();
                    this.relaunch_from(exe, cx);
                });
            })
            .detach();
        }

        // Drafts are kept beside the settings file.
        let drafts = crate::drafts::Drafts::load(options.settings_path.as_ref().and_then(|p| Some(p.parent()?.join("drafts.json"))));
        // Back from System Settings (or anywhere): the notification permission may have changed.
        // Either way, re-render so the host knows whether you're watching a thread.
        let settings = SettingsStore::load(options.settings_path);
        let pane_width = settings.settings.pane_width.unwrap_or(crate::terminal::WIDTH_DEFAULT);

        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_permission(cx);
            }
            cx.notify();
        });

        // Narrowing the window makes room for the chat: the right pane closes, then the sidebar.
        let resize = cx.observe_window_bounds(window, |this, window, cx| this.window_resized(window, cx));
        // A window can open already parked off screen (AeroSpace, another workspace).
        crate::fit::out_of_sight_check(window, cx);

        // A ⌘ shortcut that isn't a thread number (⌘J, ⌘N…): the sidebar's numbers go at once,
        // before the shortcut runs (bindings run before the window's key listeners see it).
        let shortcuts = {
            let this = cx.entity().downgrade();
            cx.intercept_keystrokes(move |e, _, cx| {
                if e.keystroke.modifiers.platform && !crate::jump::is_number_key(&e.keystroke) {
                    let _ = this.update(cx, |this, cx| this.cmd_shortcut(cx));
                }
            })
        };

        cx.spawn(async move |this, cx| {
            while let Some(first) = events.recv().await {
                let mut batch = vec![first];
                while let Ok(e) = events.try_recv() {
                    batch.push(e);
                }
                let alive = this.update(cx, |this, cx| this.host_events(batch, cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        let plugins = host.plugins();
        let agents: Vec<_> = plugins.iter().filter(|p| p.manifest.is_agent()).collect();
        let wanted = options.agent.clone().unwrap_or_else(|| DEFAULT_AGENT.to_string());
        let agent_plugin = agents.iter().find(|p| p.id() == wanted).or(agents.first()).copied();
        let banner = match (&agent_plugin, &options.agent) {
            (None, _) => Some("No agent plugin found. Build plugins/claude-agent (just build) or set SPACE_PLUGIN_DIRS.".into()),
            (Some(p), Some(w)) if p.id() != w => Some(format!("Agent plugin `{w}` not found; using `{}`.", p.id())),
            _ => None,
        };

        let host_for_terminals = host.clone();
        let mut this = Self {
            window_handle: window.window_handle(),
            agent_id: agent_plugin.map(|p| p.id().to_string()),
            notify: options.notify,
            host,
            regions: None,
            project_dir: options.project_dir.clone(),
            last_folder: options.last_folder,
            agent: None,
            agent_status: PluginStatus::Stopped,
            threads: Vec::new(),
            next_key: 1,
            selected: None,
            back: Vec::new(),
            forward: Vec::new(),
            session_threads: HashMap::new(),
            orphans: HashMap::new(),
            trajectories: crate::trajectory::Trajectories::new(window, cx),
            input,
            focus: cx.focus_handle(),
            viewer: None,
            viewer_focus: cx.focus_handle(),
            paste_view: None,
            asking_to_quit: false,
            open_in_apps: Vec::new(),
            open_in_icons: Default::default(),
            open_in_menu: false,
            shares: Default::default(),
            file_trees: HashMap::new(),
            file_tabs: HashMap::new(),
            recent_files: HashMap::new(),
            launcher: crate::pane::Launcher::new(window, cx),
            pane_focus: cx.focus_handle(),
            files: crate::files_view::FilesView::new(window, cx),
            branch_menu: None,
            changes: HashMap::new(),
            changes_focus: cx.focus_handle(),
            changes_watch: None,
            quote_offer: None,
            transcript_area: Default::default(),
            next_image_id: 0,
            copied: None,
            stream_reveal: Default::default(),
            usage_open: None,
            transcript_scroll: FollowList::new(),
            transcript_streaming: None,
            transcript_list_ids: Default::default(),
            sidebar_open: true,
            window_width: f32::from(window.viewport_size().width),
            auto_closed: Vec::new(),
            sidebar_shown: space_ui::theme::motion::Spring::new(1.),
            terminal_shown: space_ui::theme::motion::Spring::new(0.),
            terminal_shown_for: None,
            pane_max: space_ui::theme::motion::Spring::new(0.),
            pane_max_for: None,
            banner,
            update_closed: None,
            done_threads: Vec::new(),
            done_view: false,
            marks: Default::default(),
            project_cache: Default::default(),
            branch_cache: Default::default(),
            composer_reopens: false,
            sidebar_list: ListState::new(0, ListAlignment::Top, px(400.)),
            sidebar_ids: Default::default(),
            cmd_alone: false,
            cmd_numbers: false,
            cmd_press: 0,
            cmd_digits: String::new(),
            cmd_other: false,
            find: None,
            search: None,
            replies: Default::default(),
            kept_replies: Vec::new(),
            settings,
            show_settings: false,
            settings_tab: Default::default(),
            agent_models: None,
            agent_levels: None,
            agent_commands: None,
            permission: NotificationPermission::Checking,
            permission_modes: Vec::new(),
            plugin_settings: BTreeMap::new(),
            plugin_status: HashMap::new(),
            setting_inputs: HashMap::new(),
            field_checks: HashMap::new(),
            pending_confirm: None,
            agent_activity: std::time::Instant::now(),
            agent_asleep: false,
            claude_cli: claude_cli_installed(),
            _subscriptions: vec![sub, activation, resize, quit, shortcuts],
            terminals: crate::terminal::Terminals::new(&host_for_terminals, pane_width),
            rewind: Default::default(),
            cmd_held: false,
            slash: Default::default(),
            swipe: Default::default(),
            side_chats: HashMap::new(),
            saved_sides: Default::default(),
            deleted_side: None,
            drafts,
            restore_shown: None,
        };
        this.watch_agent_idle(cx);
        this.refresh_open_in(cx);
        #[cfg(feature = "dev")]
        crate::reload::start(cx);
        let just_a_new_thread = options.seed.is_empty();
        this.seed_threads(options.seed, options.select, window, cx);
        if just_a_new_thread {
            this.open_new_draft(window, cx);
            // The saved thread shown last time comes back once the saved threads are listed.
            this.restore_shown = this.drafts.take_shown().zip(this.selected);
        }
        this.start_services(cx);
        this.load_saved_threads(window, cx);
        // Searching when Space last quit: the same search, run again.
        if let Some(query) = this.drafts.take_search() {
            this.open_search(Some(query), window, cx);
        }
        // And the Done view, if it was shown.
        if this.drafts.take_done_view() {
            this.open_done_view(window, cx);
        }
        this.load_shares(cx);
        this.ensure_agent(cx);
        this.refresh_permission(cx);
        if options.open_trajectory
            && let Some(key) = this.selected
        {
            this.trajectories.open.insert(key);
        }
        if options.open_settings {
            this.open_settings(window, cx);
        } else {
            this.focus_composer(window, cx);
        }
        if options.open_files {
            this.show_pane_view(space_ui::components::right_pane::PaneView::Files, window, cx);
        }
        if options.open_terminal {
            this.show_pane_view(space_ui::components::right_pane::PaneView::Terminal, window, cx);
        }
        if options.open_changes {
            this.show_pane_view(space_ui::components::right_pane::PaneView::Changes, window, cx);
        }
        this
    }

    // ----- lookup -----------------------------------------------------------------------

    /// Thread `key`: one on the sidebar, or a side chat.
    pub(crate) fn thread(&self, key: u64) -> Option<&Thread> {
        self.threads.iter().find(|t| t.key == key).or_else(|| self.side_chats.values().map(|s| &s.thread).find(|t| t.key == key))
    }

    pub(crate) fn thread_mut(&mut self, key: u64) -> Option<&mut Thread> {
        match self.threads.iter().position(|t| t.key == key) {
            Some(ix) => self.threads.get_mut(ix),
            None => self.side_chats.values_mut().map(|s| &mut s.thread).find(|t| t.key == key),
        }
    }

    pub(crate) fn current(&self) -> Option<&Thread> {
        self.thread(self.selected?)
    }

    pub(crate) fn agent_running(&self) -> bool {
        self.agent.as_ref().is_some_and(AgentHandle::is_running)
    }

    /// The agent requires something `plugin_id` provides.
    fn agent_requires(&self, plugin_id: &str) -> bool {
        let (Some(agent), Some(plugin)) = (self.agent_id.as_deref().and_then(|id| self.host.plugin(id)), self.host.plugin(plugin_id))
        else {
            return false;
        };
        agent.manifest.requires.iter().any(|c| plugin.manifest.provides(c))
    }

    /// Project directories seen so far (for the folder menu), project dir first.
    pub(crate) fn recent_dirs(&self) -> Vec<PathBuf> {
        let mut seen = std::collections::HashSet::new();
        std::iter::once(&self.project_dir)
            .chain(self.threads.iter().rev().map(|t| &t.cwd))
            .filter(|dir| seen.insert(*dir))
            .cloned()
            .collect()
    }

    // ----- host events ------------------------------------------------------------------

    /// A batch of the host's events, applied in order, then one notification for what they
    /// changed: only the transcript for the shown thread's streamed content (a reply, a
    /// thought, a tool call), nothing for another thread's, only the terminal for output on
    /// screen, and the whole app for anything else (docs/performance.md, Views and notify).
    pub(crate) fn host_events(&mut self, batch: Vec<HostEvent>, cx: &mut Context<Self>) {
        let mut scope = Scope::Nothing;
        for e in batch {
            match e {
                // Output of a terminal on screen redraws just that terminal.
                HostEvent::TerminalOutput { terminal_id } => {
                    if self.terminal_output(&terminal_id, cx) {
                        scope = Scope::All;
                    }
                }
                e => {
                    scope = scope.max(self.event_scope(&e));
                    self.on_host_event(e, cx);
                }
            }
        }
        match scope {
            Scope::Nothing => {}
            Scope::Transcript => self.regions().transcript_changed(cx),
            Scope::All => cx.notify(),
        }
    }

    /// What `event` changes on screen, before it's applied.
    fn event_scope(&self, event: &HostEvent) -> Scope {
        let HostEvent::Session { session_id, event } = event else { return Scope::All };
        let content = matches!(event, SessionEvent::AgentText { .. } | SessionEvent::AgentThought { .. } | SessionEvent::ToolCall(_) | SessionEvent::ToolCallUpdate(_));
        // A side chat's (it isn't among the threads) or a session not known yet: everything.
        let Some(&key) = self.session_threads.get(session_id).filter(|k| self.threads.iter().any(|t| t.key == **k)) else { return Scope::All };
        match (content, self.selected == Some(key) && !self.show_settings) {
            (true, true) => Scope::Transcript,
            (true, false) => Scope::Nothing,
            (false, _) => Scope::All,
        }
    }

    fn on_host_event(&mut self, event: HostEvent, cx: &mut Context<Self>) {
        match event {
            HostEvent::ThreadOpened { .. } => {}
            HostEvent::ThreadMetaChanged { meta } => self.phone_meta(meta, cx),
            HostEvent::SessionOpened { live, agent, new_conversation } => self.phone_session(live, agent, new_conversation, cx),
            HostEvent::QueueChanged { session_id, queued } => self.phone_queue(session_id, queued, cx),
            // Settings ▸ Mobile shows it.
            HostEvent::MobileChanged => cx.notify(),
            HostEvent::OpenRequested { request } => self.cli_open(request, cx),
            HostEvent::UpdateChanged => self.update_changed(cx),
            HostEvent::SaveFailed { message, .. } => {
                self.banner = Some(format!("Couldn't save a thread (Space keeps trying): {message}"));
                cx.notify();
            }
            HostEvent::PluginStatus { plugin_id, status } => {
                if self.host.terminal_plugin().as_deref() == Some(plugin_id.as_str()) {
                    match status {
                        PluginStatus::Running => self.terminal_plugin_status(true, cx),
                        PluginStatus::Stopped | PluginStatus::Crashed(_) | PluginStatus::NotStarted(_) => self.terminal_plugin_status(false, cx),
                        PluginStatus::Starting => {}
                    }
                }
                if Some(&plugin_id) != self.agent_id.as_ref() {
                    // The agent was waiting for this plugin (`requires`): start it now.
                    if status == PluginStatus::Running
                        && matches!(self.agent_status, PluginStatus::NotStarted(_))
                        && self.agent_requires(&plugin_id)
                    {
                        self.ensure_agent(cx);
                    }
                    self.plugin_status.insert(plugin_id, status);
                    return;
                }
                if matches!(status, PluginStatus::Stopped | PluginStatus::Crashed(_) | PluginStatus::NotStarted(_)) {
                    self.agent = None;
                }
                // The agent failing may be the Claude CLI gone missing: look again.
                if matches!(status, PluginStatus::Crashed(_)) {
                    self.claude_cli = claude_cli_installed();
                }
                self.agent_status = status;
            }
            // Plugins' stderr isn't shown in the window; the host keeps a tail for error messages.
            HostEvent::PluginLog { plugin_id, line } => tracing::debug!(plugin = %plugin_id, "{line}"),
            HostEvent::Catalog { name, entries } => {
                if name == CATALOG_PERMISSION_MODES {
                    self.permission_modes = entries;
                    self.sync_session_modes();
                }
            }
            HostEvent::PluginSettings { plugin_id, settings } => {
                self.plugin_settings.insert(plugin_id, settings);
            }
            HostEvent::Notify { notify: n, .. } => {
                if !self.notify {
                    return;
                }
                let thread = n.session_id.as_ref().and_then(|sid| self.session_threads.get(sid)).and_then(|k| self.thread(*k));
                // A side chat answers while you watch it.
                if thread.is_some_and(|t| t.side_of.is_some()) {
                    return;
                }
                let body = n.body.clone().or_else(|| thread.map(Thread::title)).unwrap_or_default();
                notify::post(thread.map(|t| t.key), &n.title, &body, n.banner, n.sound);
            }
            HostEvent::OpenUrl { url, .. } => open_url(url),
            // The trajectory view isn't wired yet.
            HostEvent::TrajectoryChanged { thread_id, .. } => self.trajectory_changed(thread_id, cx),
            // Handled before the batch (see the event loop); here only when it needs the app.
            HostEvent::TerminalOutput { .. } => {}
            HostEvent::TerminalTitle { terminal_id, title } => self.terminal_title(&terminal_id, title),
            HostEvent::TerminalExited { terminal_id, exit_code } => self.terminal_exited(&terminal_id, exit_code, cx),
            HostEvent::Steered { session_id, steer_id } => self.steered(&session_id, &steer_id, cx),
            HostEvent::Session { session_id, event } => {
                self.touch_agent();
                let Some(&key) = self.session_threads.get(&session_id) else {
                    // Arrived before `new_session` returned; applied once the thread knows its id.
                    self.orphans.entry(session_id).or_default().push(event);
                    return;
                };
                self.apply_session_event(key, &event, cx);
            }
        }
    }

    // ----- user actions -----------------------------------------------------------------

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some(session) = self.current().and_then(|t| t.session.clone())
            && let Err(e) = session.cancel()
        {
            self.banner = Some(format!("{e:#}"));
        }
        cx.notify();
    }

    pub(crate) fn answer_permission(&mut self, request_id: u64, decision: PermissionDecision, cx: &mut Context<Self>) {
        self.touch_agent();
        if let Some(session) = self.current().and_then(|t| t.session.clone())
            && let Err(e) = session.resolve_permission(request_id, decision)
        {
            self.banner = Some(format!("{e:#}"));
        }
        cx.notify();
    }

    pub(crate) fn select_thread(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_marks(cx);
        self.select_inner(key, true, window, cx);
    }

    pub(crate) fn select_inner(&mut self, key: u64, record: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.thread(key).is_none() {
            return;
        }
        self.show_settings = false;
        // Its project shows, expanded, wherever it was chosen from (Pinned, Back, a notification).
        self.reveal_thread(key);
        if self.selected != Some(key) {
            self.close_find(false, window, cx);
            let left = self.selected;
            let draft = self.input.read(cx).value().to_string();
            if let Some(prev) = self.selected {
                if let Some(t) = self.thread_mut(prev) {
                    t.draft = draft;
                }
                if record {
                    self.back.push(prev);
                    self.forward.clear();
                }
            }
            self.selected = Some(key);
            // Panels and menus belong to the thread they were opened on (the context ring's isn't
            // there at all on a new thread).
            self.usage_open = None;
            self.left_branch_page(window, cx);
            let draft = self.thread(key).map(|t| t.draft.clone()).unwrap_or_default();
            self.input.update(cx, |s, cx| s.set_value(draft, window, cx));
            // A new thread left untouched (nothing typed, attached or open in a terminal) goes:
            // it isn't listed, so nothing would lead back to it.
            if let Some(prev) = left
                && self.thread(prev).is_some_and(|t| t.is_empty() && !t.has_draft())
                && !self.has_terminals(prev)
            {
                self.drop_thread(prev, cx);
            }
            // So does a done thread opened to read: it's still under Done, to open again.
            if let Some(prev) = left
                && self.thread(prev).is_some_and(|t| t.done_ms.is_some())
            {
                self.drop_thread(prev, cx);
            }
            self.save_drafts(cx);
        }
        if let Some(t) = self.thread_mut(key) {
            t.unread = 0;
        }
        self.ensure_loaded(key, cx);
        self.thread_selected_for_trajectory(cx);
        self.transcript_scroll.jump_to_bottom();
        self.focus_composer(window, cx);
        cx.notify();
    }

    pub(crate) fn go_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Settings sit on top of the current thread: Back just leaves them.
        if self.show_settings {
            self.close_settings(window, cx);
            return;
        }
        while let Some(key) = self.back.pop() {
            if self.thread(key).is_some() {
                if let Some(cur) = self.selected {
                    self.forward.push(cur);
                }
                self.select_inner(key, false, window, cx);
                return;
            }
        }
    }

    pub(crate) fn go_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(key) = self.forward.pop() {
            if self.thread(key).is_some() {
                if let Some(cur) = self.selected {
                    self.back.push(cur);
                }
                self.select_inner(key, false, window, cx);
                return;
            }
        }
    }

    /// New thread in `dir` (default: the current thread's folder). An empty current
    /// thread in the same folder is reused instead of piling up blank threads.
    pub(crate) fn new_thread(&mut self, dir: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let dir = dir.or_else(|| self.current().map(|t| t.cwd.clone())).unwrap_or_else(|| self.project_dir.clone());
        if let Some(t) = self.current()
            && t.is_empty()
            && t.cwd == dir
        {
            if self.show_settings {
                self.close_settings(window, cx);
            }
            self.focus_composer(window, cx);
            return;
        }
        // A new thread in this folder you started typing in and left: back to it.
        if let Some(key) = self.threads.iter().rev().find(|t| t.is_empty() && t.cwd == dir).map(|t| t.key) {
            self.select_thread(key, window, cx);
            return;
        }
        let key = self.add_thread(dir);
        self.select_thread(key, window, cx);
        self.create_session(key, cx);
    }

    /// ⌘W: close what's in view. Settings close; a thread leaves view for a new one (as ⌘N),
    /// recorded in Back so ⌘[ returns to it. Nothing else happens to it: a turn keeps running,
    /// its draft is kept, and it stays in the sidebar. On a new thread there's nothing to close.
    pub(crate) fn close_current_thread(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_settings {
            self.close_settings(window, cx);
            return;
        }
        self.new_thread(None, window, cx);
    }

    /// Move the selected (still empty) thread to another folder: its session is replaced.
    pub(crate) fn set_thread_dir(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.selected else { return };
        let Some(thread) = self.thread_mut(key) else { return };
        if !thread.is_empty() {
            self.new_thread(Some(dir), window, cx);
            return;
        }
        if self.move_empty_thread(key, dir, cx) {
            self.focus_composer(window, cx);
        }
    }

    /// Start an empty thread over in `dir` (a new session there), keeping its draft and mode.
    /// False when it's already there.
    pub(crate) fn move_empty_thread(&mut self, key: u64, dir: PathBuf, cx: &mut Context<Self>) -> bool {
        let Some(thread) = self.thread_mut(key).filter(|t| t.is_empty() && t.cwd != dir) else { return false };
        if let Some(old) = thread.session.take() {
            self.session_threads.remove(old.id());
        }
        let fresh = self.make_thread(key, dir);
        let thread = self.thread_mut(key).expect("thread exists");
        let draft = std::mem::take(&mut thread.draft);
        let (attachments, images, pastes, quote) = (std::mem::take(&mut thread.attachments), std::mem::take(&mut thread.images), std::mem::take(&mut thread.pastes), thread.quote.take());
        let (mode, confirmed) = (thread.mode.take(), std::mem::take(&mut thread.confirmed));
        *thread = fresh;
        (thread.draft, thread.attachments, thread.images, thread.pastes, thread.quote) = (draft, attachments, images, pastes, quote);
        thread.mode = mode;
        thread.confirmed = confirmed;
        self.create_session(key, cx);
        true
    }

    pub(crate) fn choose_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose project folder".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(mut paths))) = paths.await
                && let Some(dir) = paths.pop()
            {
                let _ = this.update_in(cx, |this, window, cx| this.set_thread_dir(dir, window, cx));
            }
        })
        .detach();
    }

    pub(crate) fn attach_files(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| this.add_files(paths, cx));
            }
        })
        .detach();
    }

    pub(crate) fn remove_attachment(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(key) = self.selected
            && let Some(t) = self.thread_mut(key)
            && ix < t.attachments.len()
        {
            t.attachments.remove(ix);
        }
        cx.notify();
    }

    /// Switch the selected thread's model and/or effort (new threads use Settings' defaults).
    pub(crate) fn configure(&mut self, request: ConfigureSession, cx: &mut Context<Self>) {
        self.touch_agent();
        // No live session (a saved thread not loaded yet, or the agent sleeps): keep the choice on
        // the thread; its session is switched to it when it's loaded (`session_defaults`).
        if self.current().is_some_and(|t| t.live_session().is_none()) {
            if let Some(t) = self.selected.and_then(|k| self.thread_mut(k)) {
                let s = &mut t.state.status;
                if request.model.is_some() {
                    s.provider = request.provider.clone().or(s.provider.take());
                    s.model = request.model.clone();
                }
                if request.thinking_level.is_some() {
                    s.thinking_level = request.thinking_level.clone();
                }
            }
            if self.agent_asleep {
                self.wake_agent(cx);
            }
            cx.notify();
            return;
        }
        let Some(session) = self.current().and_then(|t| t.live_session().cloned()) else { return };
        cx.spawn(async move |this, cx| {
            if let Err(e) = session.configure(request).await {
                let _ = this.update(cx, |this, cx| {
                    this.banner = Some(format!("{e:#}"));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Open or fold a work section by hand (it stays so); the row stays where it is on screen.
    pub(crate) fn toggle_section(&mut self, start: usize, open: bool, cx: &mut Context<Self>) {
        if let Some(key) = self.selected
            && let Some(t) = self.thread_mut(key)
        {
            t.sections.insert(start, open);
        }
        self.transcript_scroll.hold();
        cx.notify();
    }

    pub(crate) fn toggle_expanded(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.transcript_scroll.hold();
        if let Some(key) = self.selected
            && let Some(t) = self.thread_mut(key)
            && !t.expanded.remove(&ix)
        {
            t.expanded.insert(ix);
        }
        cx.notify();
    }

    // ----- permission modes -------------------------------------------------------------

    /// The thread's permission mode: its own choice, else the default for new threads (if the
    /// catalog has it), else the catalog's default. `None` while there is no catalog.
    pub(crate) fn effective_mode(&self, thread: &Thread) -> Option<String> {
        let default = self.settings.settings.new_threads.permission_mode.as_deref();
        resolve_mode(&self.permission_modes, thread.mode.as_deref(), default)
    }

    pub(crate) fn mode_entry(&self, thread: &Thread) -> Option<&CatalogEntry> {
        let id = self.effective_mode(thread)?;
        self.permission_modes.iter().find(|e| e.id == id)
    }

    /// Why the thread can't send right now (a plugin waits for your approval, or the thread's
    /// mode isn't set up), if so.
    pub(crate) fn blocker(&self, thread: &Thread) -> Option<space_core::protocol::service::Blocker> {
        let waiting = self.awaiting_approval();
        if let Some(first) = waiting.first() {
            let text = match waiting.len() {
                1 => format!("{} needs your approval to run.", first.manifest.name),
                n => format!("{n} plugins need your approval to run."),
            };
            let review = BlockerAction::new("Review in Settings", format!("open-settings:{}", first.id()));
            return Some(space_core::protocol::service::Blocker { text, actions: vec![review], ..Default::default() });
        }
        if !thread.images.is_empty()
            && let Some(agent) = self.agent.as_ref().filter(|a| a.is_running() && !a.accepts_images())
        {
            let name = self.host.plugin(agent.plugin_id()).map_or_else(|| agent.plugin_id().to_string(), |p| p.manifest.name);
            let text = format!("{name} can't read images. Remove them to send.");
            return Some(space_core::protocol::service::Blocker { text, ..Default::default() });
        }
        let entry = self.mode_entry(thread).filter(|e| !e.ready)?;
        Some(entry.blocker.clone().unwrap_or_else(|| space_core::protocol::service::Blocker {
            text: format!("{} isn't ready yet.", entry.name),
            ..Default::default()
        }))
    }

    /// Plugins (turned on) that wait for you to approve or deny them.
    pub(crate) fn awaiting_approval(&self) -> Vec<DiscoveredPlugin> {
        let pending = |p: &DiscoveredPlugin| self.host.approval(p.id()) == Approval::Pending && !self.host.is_disabled(p.id());
        self.host.plugins().into_iter().filter(pending).collect()
    }

    /// Tell the host each live session's permission mode.
    pub(crate) fn sync_session_modes(&self) {
        for t in &self.threads {
            if let (Some(session), Some(mode)) = (&t.session, self.effective_mode(t)) {
                session.set_permission_mode(mode);
            }
        }
    }

    /// Switch the selected thread to mode `id`. A mode that asks for confirmation does so once
    /// per thread first. Applies from the agent's next tool call.
    pub(crate) fn set_mode(&mut self, id: String, cx: &mut Context<Self>) {
        self.touch_agent();
        let Some(key) = self.selected else { return };
        let Some(entry) = self.permission_modes.iter().find(|e| e.id == id).cloned() else { return };
        let Some(thread) = self.thread(key) else { return };
        if entry.confirm.is_some() && !thread.confirmed.contains(&id) && self.effective_mode(thread).as_ref() != Some(&id) {
            self.pending_confirm = Some((key, id));
            cx.notify();
            return;
        }
        self.apply_mode(key, id, cx);
    }

    fn apply_mode(&mut self, key: u64, id: String, cx: &mut Context<Self>) {
        self.pending_confirm = None;
        let Some(thread) = self.thread_mut(key) else { return };
        thread.mode = Some(id);
        let saved = thread.meta.is_some();
        self.sync_session_modes();
        if saved {
            self.save_thread(key, cx);
        }
        cx.notify();
    }

    /// The confirmation's answer.
    pub(crate) fn confirm_mode(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        let Some((key, id)) = self.pending_confirm.take() else { return };
        if confirmed {
            if let Some(t) = self.thread_mut(key) {
                t.confirmed.insert(id.clone());
            }
            self.apply_mode(key, id, cx);
        }
        cx.notify();
    }

    /// ⇧⌘R: the selected thread's next mode, in catalog order.
    pub(crate) fn cycle_mode(&mut self, cx: &mut Context<Self>) {
        if self.show_settings || self.permission_modes.is_empty() {
            return;
        }
        let Some(current) = self.current().and_then(|t| self.effective_mode(t)) else { return };
        let ix = self.permission_modes.iter().position(|e| e.id == current).map_or(0, |i| i + 1);
        let next = self.permission_modes[ix % self.permission_modes.len()].id.clone();
        self.set_mode(next, cx);
    }

    /// A blocker link: `open-settings:<plugin>`, `open-url:<url>`, `retry:<plugin>` or
    /// `use-mode:<mode>`.
    pub(crate) fn blocker_action(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (verb, arg) = action.split_once(':').unwrap_or((action, ""));
        match verb {
            "open-settings" => {
                self.settings_tab = self.settings_tab_for(arg);
                self.open_settings(window, cx);
            }
            "open-url" if arg.starts_with("https://") => open_url(arg.to_string()),
            "retry" => {
                let (host, id) = (self.host.clone(), arg.to_string());
                cx.spawn(async move |_, _| host.retry_plugin(&id).await).detach();
            }
            "use-mode" => self.set_mode(arg.to_string(), cx),
            _ => tracing::warn!("unknown blocker action {action:?}"),
        }
    }

    /// How a plugin's saved settings are doing, for its Settings section: the blocker of a
    /// catalog it publishes (with retry times), or "Working." when nothing blocks.
    pub(crate) fn plugin_health(&self, plugin_id: &str) -> Option<(SharedString, bool)> {
        let plugin = self.host.plugin(plugin_id)?;
        if !plugin.manifest.catalogs().any(|c| c == CATALOG_PERMISSION_MODES) || self.permission_modes.is_empty() {
            return None;
        }
        Some(match self.permission_modes.iter().find_map(|e| e.blocker.as_ref()) {
            Some(b) => {
                let times = format::attempt_times(b.last_attempt_ms, b.next_attempt_ms, now_ms());
                (times.map_or_else(|| b.text.clone(), |t| format!("{} {t}", b.text)).into(), false)
            }
            None => ("Working.".into(), true),
        })
    }

    pub(crate) fn restart_agent(&mut self, cx: &mut Context<Self>) {
        self.claude_cli = claude_cli_installed();
        if let Some(agent) = self.agent.take() {
            agent.stop();
        }
        self.agent_status = PluginStatus::Stopped;
        for t in &mut self.threads {
            t.error = None;
        }
        self.ensure_agent(cx);
    }

    /// Focus the main column: the composer, or the trajectory while it shows in the chat's place
    /// (the composer isn't drawn then, and keys would go nowhere).
    pub(crate) fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.trajectory_shown() {
            let focus = self.trajectories.focus.clone();
            window.focus(&focus, cx);
            return;
        }
        self.input.update(cx, |s, cx| s.focus(window, cx));
    }

    /// ⌘↓ or the button: glide the transcript to the bottom and follow again.
    pub(crate) fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        if self.show_settings {
            return;
        }
        self.transcript_scroll.glide_to_bottom();
        cx.notify();
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        let target = if self.sidebar_open { 1. } else { 0. };
        slide(&mut self.sidebar_shown, target, space_ui::theme::size::SIDEBAR_W, cx);
        cx.notify();
    }

}

/// Now, in Unix milliseconds (for blockers' retry times).
pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// A thread's permission mode: its own choice, else the default for new threads, else the
/// catalog's default entry, else its first; ids the catalog doesn't have are skipped. Before
/// the catalog has arrived, the choices are taken as they are (so a thread is never sent off in
/// the default mode while the plugin that publishes the modes starts).
pub(crate) fn resolve_mode(entries: &[CatalogEntry], thread: Option<&str>, default: Option<&str>) -> Option<String> {
    if entries.is_empty() {
        return thread.or(default).map(str::to_string);
    }
    let known = |id: &&str| entries.iter().any(|e| e.id == *id);
    thread
        .filter(known)
        .or(default.filter(known))
        .map(str::to_string)
        .or_else(|| entries.iter().find(|e| e.default).or(entries.first()).map(|e| e.id.clone()))
}


/// Open a URL in the browser (on a thread, so the `open` child is reaped).
pub(crate) fn open_url(url: String) {
    std::thread::spawn(move || {
        if let Err(e) = std::process::Command::new("open").arg(&url).status() {
            tracing::warn!("opening {url}: {e}");
        }
    });
}

impl Render for SpaceApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Whatever changed what's on screen re-renders, so this is where the host learns which
        // thread you're watching (Settings and other apps: none).
        let watching = self.current().and_then(|t| t.session.as_ref()).map(|s| s.id().to_string());
        self.host.set_watching(watching.filter(|_| !self.show_settings && window.is_window_active()));
        // And where a changed draft is noticed, to be written.
        self.save_drafts_soon(cx);
        crate::view::render_root(self, window, cx)
    }
}

/// Whether the Claude CLI is installed where claude-agent looks for it: on `PATH`, or in the usual
/// install folders (a GUI app gets a minimal `PATH`).
pub(crate) fn claude_cli_installed() -> bool {
    let home = dirs_home();
    let fallbacks = [home.join(".local/bin"), home.join(".claude/local"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .chain(fallbacks)
        .any(|dir| dir.join("claude").is_file())
}

fn dirs_home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// Move a panel's `spring` to `target`, a whole move covering `distance`, timed like every
/// panel (`motion::panel_duration`); a jump under reduced motion.
pub(crate) fn slide(spring: &mut space_ui::theme::motion::Spring, target: f32, distance: Pixels, cx: &App) {
    if cx.reduce_motion() {
        spring.snap(target);
    } else {
        let clock = space_ui::clock::AnimationClock::global(cx);
        spring.slide_to(target, distance, clock.now(), clock.pinned());
    }
}

/// Start this app again in place (same process, same arguments), from `exe` (a new build) or
/// this executable: its windows and state are rebuilt from what's saved and what the server holds.
pub(crate) fn relaunch(exe: Option<std::path::PathBuf>) {
    use std::os::unix::process::CommandExt as _;
    let Some(exe) = exe.or_else(|| std::env::current_exe().ok()) else { return };
    let mut command = std::process::Command::new(exe);
    command.args(std::env::args_os().skip(1));
    // A script that relaunched goes on where it was.
    #[cfg(feature = "dev")]
    if let Some((key, value)) = crate::devscript::relaunch_env() {
        command.env(key, value);
    }
    let error = command.exec();
    tracing::error!("couldn't start again: {error}");
}

#[cfg(test)]
mod tests {
    use super::{CatalogEntry, resolve_mode};

    #[test]
    fn mode_resolution() {
        let e = |id: &str, default: bool| CatalogEntry { id: id.into(), name: id.into(), default, ..Default::default() };
        let modes = vec![e("locked", false), e("guarded", true), e("trusted", false)];
        assert_eq!(resolve_mode(&[], None, None), None);
        assert_eq!(resolve_mode(&[], Some("locked"), None).as_deref(), Some("locked"));
        assert_eq!(resolve_mode(&[], None, Some("trusted")).as_deref(), Some("trusted"));
        assert_eq!(resolve_mode(&modes, None, None).as_deref(), Some("guarded"));
        assert_eq!(resolve_mode(&modes, None, Some("locked")).as_deref(), Some("locked"));
        assert_eq!(resolve_mode(&modes, Some("trusted"), Some("locked")).as_deref(), Some("trusted"));
        // Unknown ids fall through.
        assert_eq!(resolve_mode(&modes, Some("gone"), Some("also-gone")).as_deref(), Some("guarded"));
        let no_default = vec![e("a", false), e("b", false)];
        assert_eq!(resolve_mode(&no_default, None, None).as_deref(), Some("a"));
    }
}

/// What a batch of host events changed on screen, least to most (`SpaceApp::host_events`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    Nothing,
    Transcript,
    All,
}

/// The transcript list's blocks as last given to it: whose thread, and each block's kind and
/// first item (`SpaceApp::sync_transcript_list`).
pub(crate) type ListIds = (Option<u64>, Vec<(space_ui::components::transcript::BlockKind, usize)>);
