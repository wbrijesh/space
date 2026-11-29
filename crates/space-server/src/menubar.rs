//! The server's menu bar item: what the server is doing, Stay Awake (a switch), Open Space,
//! Quit Server…. It runs on the
//! process's main thread (AppKit's), redrawn each second from a [`Menu`] the server keeps current;
//! choices go back to the server as [`Action`]s.

use std::sync::{Arc, Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AllocAnyThread, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use std::cell::Cell;

use objc2::DefinedClass;
use objc2_app_kit::{
    NSAlert, NSApplication, NSApplicationActivationPolicy, NSBezierPath, NSColor, NSFont, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSTextField,
    NSVariableStatusItemLength, NSView,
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
    /// Stay Awake is on.
    pub stay_awake: bool,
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
    /// Stay Awake turned on (`true`) or off.
    StayAwake(bool),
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
            Action::StayAwake(_) => continue,
        };
        add(title, Some(selector));
    }
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&switch_item("Stay Awake", model.stay_awake, mtm));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    add("Open Space", Some(sel!(openSpace:)));
    add("Quit Server…", Some(sel!(quitServer:)));
}

// ----- the switch ------------------------------------------------------------------------------

define_class!(
    /// A switch drawn here, blue when on: AppKit's draws gray in a menu (the app is never the
    /// active one), and it has no colour of its own to set. A click flips it and leaves the menu
    /// open; Stay Awake is the only one, so it sends [`Action::StayAwake`].
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Cell<bool>]
    #[name = "SpaceServerSwitch"]
    struct Switch;

    impl Switch {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let on = self.ivars().get();
            let b = self.bounds();
            let track = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(b, b.size.height / 2.0, b.size.height / 2.0);
            let fill = if on { NSColor::systemBlueColor() } else { NSColor::colorWithWhite_alpha(0.5, 0.35) };
            fill.setFill();
            track.fill();
            let inset = 2.0;
            let d = b.size.height - inset * 2.0;
            let x = if on { b.size.width - inset - d } else { inset };
            let knob = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(x, inset), NSSize::new(d, d)));
            NSColor::whiteColor().setFill();
            knob.fill();
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &AnyObject) {
            let on = !self.ivars().get();
            self.ivars().set(on);
            self.setNeedsDisplay(true);
            send(Action::StayAwake(on));
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &AnyObject) {}

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&AnyObject>) -> bool {
            true
        }
    }
);

impl Switch {
    fn new(frame: NSRect, on: bool, mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Cell::new(on));
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// A menu item that's a label and a switch, as Tailscale's item has.
fn switch_item(title: &str, on: bool, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    // Menu items' text starts 14 pt in; the switch ends as far from the right.
    const WIDTH: f64 = 240.0;
    const HEIGHT: f64 = 30.0;
    const INSET: f64 = 14.0;
    const SWITCH: NSSize = NSSize::new(32.0, 18.0);
    let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT)));
    let label = NSTextField::labelWithString(&NSString::from_str(title), mtm);
    label.setFont(Some(&NSFont::menuFontOfSize(0.0)));
    label.sizeToFit();
    let size = label.frame().size;
    label.setFrameOrigin(NSPoint::new(INSET, ((HEIGHT - size.height) / 2.0).round()));
    view.addSubview(&label);
    let origin = NSPoint::new(WIDTH - INSET - SWITCH.width, ((HEIGHT - SWITCH.height) / 2.0).round());
    view.addSubview(&Switch::new(NSRect::new(origin, SWITCH), on, mtm));
    let item = unsafe { NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm), &NSString::from_str(title), None, &NSString::from_str("")) };
    item.setView(Some(&view));
    item.setToolTip(Some(&NSString::from_str(
        "This computer doesn't sleep on its own while this is on, so agents keep working and your phone can reach it. The display may still sleep, and closing a laptop's lid still sleeps it.",
    )));
    item
}
