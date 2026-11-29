//! The server's menu bar item: what the server is doing, Keep Mac Awake (a switch), Open Space,
//! Quit Server…. It runs on the
//! process's main thread (AppKit's), redrawn each second from a [`Menu`] the server keeps current;
//! choices go back to the server as [`Action`]s.

use std::sync::{Arc, Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationActivationPolicy, NSControlSize, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSSwitch, NSTextField, NSVariableStatusItemLength, NSView,
};
use objc2_foundation::{NSData, NSPoint, NSRect, NSSize, NSString, NSTimer};
use tokio::sync::mpsc;

/// What the menu shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Menu {
    /// Lines about the server (not clickable).
    pub lines: Vec<String>,
    /// What can be done about an update, under the lines.
    pub update: Vec<(String, Action)>,
    /// What Quit Server would stop, for its confirmation ("2 threads working and 3 terminals").
    pub stops: Option<String>,
    /// Keep Mac Awake is on.
    pub keep_awake: bool,
}

/// A choice in the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenSpace,
    /// Switch to the ready update once no thread is working.
    UpdateWhenIdle,
    /// Switch now.
    UpdateNow,
    QuitServer,
    /// Keep Mac Awake turned on (`true`) or off.
    KeepAwake(bool),
}

/// The app icon's S alone, black on transparent (from `scripts/make_app_icon.py`), drawn as a
/// template image: macOS tints it to match the menu bar.
const ICON: &[u8] = include_bytes!("../resources/MenuBarIcon.png");

static ACTIONS: OnceLock<mpsc::UnboundedSender<Action>> = OnceLock::new();
static MODEL: OnceLock<Arc<Mutex<Menu>>> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SpaceServerMenuTarget"]
    struct Target;

    impl Target {
        #[unsafe(method(openSpace:))]
        fn open_space(&self, _sender: &AnyObject) {
            send(Action::OpenSpace);
        }

        #[unsafe(method(updateWhenIdle:))]
        fn update_when_idle(&self, _sender: &AnyObject) {
            send(Action::UpdateWhenIdle);
        }

        #[unsafe(method(updateNow:))]
        fn update_now(&self, _sender: &AnyObject) {
            send(Action::UpdateNow);
        }

        #[unsafe(method(keepAwake:))]
        fn keep_awake(&self, sender: &NSSwitch) {
            send(Action::KeepAwake(sender.state() == NSControlStateValueOn));
        }

        #[unsafe(method(quitServer:))]
        fn quit_server(&self, _sender: &AnyObject) {
            let stops = MODEL.get().and_then(|m| m.lock().unwrap().stops.clone());
            if confirm_quit(stops.as_deref()) {
                send(Action::QuitServer);
            }
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![Self::alloc(mtm), init] }
    }
}

fn send(action: Action) {
    if let Some(tx) = ACTIONS.get() {
        let _ = tx.send(action);
    }
}

/// Quit Server…: ask when something would stop.
fn confirm_quit(stops: Option<&str>) -> bool {
    let Some(stops) = stops else { return true };
    let Some(mtm) = MainThreadMarker::new() else { return false };
    let app = NSApplication::sharedApplication(mtm);
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str("Quit the Space server?"));
    alert.setInformativeText(&NSString::from_str(&format!("{stops} will stop.")));
    alert.addButtonWithTitle(&NSString::from_str("Quit Server"));
    alert.addButtonWithTitle(&NSString::from_str("Cancel"));
    // The first button.
    alert.runModal() == 1000
}

/// Show the menu bar item and run AppKit's loop on this (the main) thread. Never returns.
pub fn run(model: Arc<Mutex<Menu>>, actions: mpsc::UnboundedSender<Action>) -> ! {
    let mtm = MainThreadMarker::new().expect("the menu bar runs on the main thread");
    let _ = ACTIONS.set(actions);
    let _ = MODEL.set(model.clone());
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let item: Retained<NSStatusItem> = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        match NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(ICON)) {
            Some(image) => {
                image.setSize(NSSize::new(18.0, 18.0));
                image.setTemplate(true);
                button.setImage(Some(&image));
            }
            None => button.setTitle(&NSString::from_str("Space")),
        }
    }
    let target = Target::new(mtm);
    let menu = NSMenu::new(mtm);
    item.setMenu(Some(&menu));
    let shown: Mutex<Option<Menu>> = Mutex::new(None);
    let refresh = {
        let (menu, target) = (menu.clone(), target.clone());
        move || {
            let now = model.lock().unwrap().clone();
            let mut last = shown.lock().unwrap();
            if last.as_ref() == Some(&now) {
                return;
            }
            fill(&menu, &target, &now, mtm);
            *last = Some(now);
        }
    };
    refresh();
    let block = block2::RcBlock::new(move |_timer: std::ptr::NonNull<NSTimer>| refresh());
    let _timer = unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0, true, &block) };
    app.run();
    std::process::exit(0)
}

fn fill(menu: &NSMenu, target: &Target, model: &Menu, mtm: MainThreadMarker) {
    menu.removeAllItems();
    let add = |title: &str, action: Option<objc2::runtime::Sel>| {
        let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), action, &NSString::from_str("")) };
        match action {
            Some(_) => unsafe { item.setTarget(Some(target)) },
            None => item.setEnabled(false),
        }
        menu.addItem(&item);
    };
    for line in &model.lines {
        add(line, None);
    }
    for (title, action) in &model.update {
        let selector = match action {
            Action::UpdateWhenIdle => sel!(updateWhenIdle:),
            Action::UpdateNow => sel!(updateNow:),
            Action::OpenSpace => sel!(openSpace:),
            Action::QuitServer => sel!(quitServer:),
            Action::KeepAwake(_) => sel!(keepAwake:),
        };
        add(title, Some(selector));
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&switch_item("Keep Mac Awake", model.keep_awake, sel!(keepAwake:), target, mtm));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add("Open Space", Some(sel!(openSpace:)));
    add("Quit Server…", Some(sel!(quitServer:)));
}

/// A menu item that's a label and a switch, as Tailscale's item has: flipping the switch sends
/// `action` (with the switch) and leaves the menu open.
fn switch_item(title: &str, on: bool, action: objc2::runtime::Sel, target: &Target, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    // Menu items' text starts 14 pt in; the switch ends as far from the right.
    const WIDTH: f64 = 240.0;
    const HEIGHT: f64 = 30.0;
    const INSET: f64 = 14.0;
    let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT)));
    let label = NSTextField::labelWithString(&NSString::from_str(title), mtm);
    label.setFont(Some(&NSFont::menuFontOfSize(0.0)));
    label.sizeToFit();
    let size = label.frame().size;
    label.setFrameOrigin(NSPoint::new(INSET, ((HEIGHT - size.height) / 2.0).round()));
    view.addSubview(&label);
    let switch = NSSwitch::initWithFrame(NSSwitch::alloc(mtm), NSRect::ZERO);
    switch.setControlSize(NSControlSize::Small);
    switch.sizeToFit();
    let ss = switch.frame().size;
    switch.setFrameOrigin(NSPoint::new(WIDTH - INSET - ss.width, ((HEIGHT - ss.height) / 2.0).round()));
    switch.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
    unsafe {
        switch.setTarget(Some(target));
        switch.setAction(Some(action));
    }
    view.addSubview(&switch);
    let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), None, &NSString::from_str("")) };
    item.setView(Some(&view));
    item.setToolTip(Some(&NSString::from_str("Your Mac doesn't sleep on its own while this is on, so agents keep working and your phone can reach it. The display may still sleep; closing the lid still sleeps the Mac.")));
    item
}
