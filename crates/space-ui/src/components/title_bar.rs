//! The app's own title bar (the window title bar is transparent), one row across the window
//! above the panels: the window's buttons, the sidebar toggle, back and forward, a new thread
//! over the sidebar's edge, the title over the content, then the thread's tools. All of it but
//! the controls drags the window.

use std::rc::Rc;

use gpui::assets::IconName as Lucide;
use gpui::component::IconName;
use gpui::prelude::FluentBuilder as _;
use gpui::*;

use super::tip::TipExt as _;
use super::widgets::icon_button;
use crate::ClickHandler;
use crate::actions::{GoBack, GoForward, NewThread, ToggleDoneView, ToggleRightPane, ToggleSearch, ToggleSidebar, ToggleTrajectory};
use crate::theme::{color, size, text};

/// Makes `el` a window drag region: dragging moves the window, a double click zooms or
/// minimizes (per the macOS setting). Controls inside stop mouse-down propagation.
pub fn drag_region(el: Stateful<Div>, key: &'static str, window: &mut Window, cx: &mut App) -> Stateful<Div> {
    let pending = window.use_keyed_state(SharedString::from(format!("drag-{key}")), cx, |_, _| false);
    let (down, up, moved) = (pending.clone(), pending.clone(), pending);
    el.on_mouse_down(MouseButton::Left, move |e, window, cx| {
        cx.stop_propagation();
        let double = e.click_count >= 2;
        down.update(cx, |p, _| *p = !double);
        if double {
            window.titlebar_double_click();
        }
    })
    .on_mouse_up(MouseButton::Left, move |_, _, cx| up.update(cx, |p, _| *p = false))
    .on_mouse_move(move |e, window, cx| {
        if *moved.read(cx) {
            moved.update(cx, |p, _| *p = false);
            if e.pressed_button == Some(MouseButton::Left) {
                window.start_window_move();
            }
        }
    })
}

/// The sidebar toggle, back and forward through the threads you've been to (and from Settings
/// back to the thread), Done, thread search, and a new thread.
#[derive(Clone)]
pub struct TitleBarNav {
    pub sidebar_open: bool,
    pub can_back: bool,
    pub can_forward: bool,
    pub on_toggle_sidebar: ClickHandler,
    pub on_back: ClickHandler,
    pub on_forward: ClickHandler,
    pub on_new_thread: ClickHandler,
    /// The current thread is a new one (nothing sent yet): the button shows it's where you are.
    pub new_thread_active: bool,
    pub on_search: ClickHandler,
    /// The sidebar shows thread search: its button is filled.
    pub search_active: bool,
    pub on_done: ClickHandler,
    /// The sidebar shows the Done view: its button is filled.
    pub done_active: bool,
}

impl TitleBarNav {
    /// No-op handlers (previews).
    pub fn inert(sidebar_open: bool, can_back: bool, can_forward: bool) -> Self {
        let noop: ClickHandler = Rc::new(|_, _, _| {});
        Self {
            sidebar_open,
            can_back,
            can_forward,
            on_toggle_sidebar: noop.clone(),
            on_back: noop.clone(),
            on_forward: noop.clone(),
            on_new_thread: noop.clone(),
            new_thread_active: false,
            on_search: noop.clone(),
            search_active: false,
            on_done: noop,
            done_active: false,
        }
    }

    fn buttons(&self) -> Div {
        let (toggle, back, fwd) = (self.on_toggle_sidebar.clone(), self.on_back.clone(), self.on_forward.clone());
        let toggle_tip = if self.sidebar_open { "Hide sidebar" } else { "Show sidebar" };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_0p5()
            .child(
                icon_button("toggle-sidebar", IconName::PanelLeft, true, false)
                    .tip_action(toggle_tip, &ToggleSidebar)
                    .on_click(move |e, w, cx| toggle(e, w, cx)),
            )
            .child(
                icon_button("go-back", IconName::ArrowLeft, self.can_back, false)
                    .when(self.can_back, |b| b.tip_action("Back", &GoBack).on_click(move |e, w, cx| back(e, w, cx))),
            )
            .child(
                icon_button("go-forward", IconName::ArrowRight, self.can_forward, false)
                    .when(self.can_forward, |b| b.tip_action("Forward", &GoForward).on_click(move |e, w, cx| fwd(e, w, cx))),
            )
    }

    /// Done, thread search, then a new thread.
    fn new_thread(&self) -> Div {
        let (new, search, done) = (self.on_new_thread.clone(), self.on_search.clone(), self.on_done.clone());
        div()
            .flex()
            .items_center()
            .gap_0p5()
            .child(
                icon_button("done-threads", Lucide::Archive, true, self.done_active)
                    .tip_action("Done threads", &ToggleDoneView)
                    .on_click(move |e, w, cx| done(e, w, cx)),
            )
            .child(
                icon_button("search-threads", Lucide::Search, true, self.search_active)
                    .tip_action("Search threads", &ToggleSearch)
                    .on_click(move |e, w, cx| search(e, w, cx)),
            )
            .child(icon_button("new-thread", Lucide::SquarePen, true, self.new_thread_active).tip_action("New thread", &NewThread).on_click(move |e, w, cx| new(e, w, cx)))
    }
}

/// The sidebar toggle, back and forward's width (three buttons and the gaps between them).
const NAV_W: f32 = 3. * 28. + 2. * 2.;
/// The title's inset from the content's left edge.
const TITLE_INSET: f32 = 8.;

/// The window's title bar: the traffic lights' room (while the window shows them), the sidebar
/// toggle, back and forward, a new thread over the sidebar's right edge, the title over the
/// content (it glides with the sidebar, but never under the buttons), then Open in, the
/// trajectory, Share and the right pane.
#[derive(IntoElement)]
pub struct TitleBar {
    title: SharedString,
    nav: TitleBarNav,
    /// How far the sidebar is shown (0 hidden … 1 shown): where the content starts, which the
    /// title lines up just inside, and how much of the new-thread button is uncovered.
    sidebar: f32,
    /// The window is fullscreen: macOS hides the traffic lights (they come down with the menu
    /// bar, over this bar), so their room goes too.
    fullscreen: bool,
    /// The right pane's button: whether the pane is open, and the toggle.
    right_pane: Option<(bool, ClickHandler)>,
    /// Share the thread by link.
    share: Option<super::share::ShareButton>,
    /// Open the thread's folder in an app.
    open_in: Option<super::open_in::OpenIn>,
    /// The trajectory's button: whether the thread shows it in place of the chat, and the toggle.
    trajectory: Option<(bool, ClickHandler)>,
}

impl TitleBar {
    pub fn new(title: impl Into<SharedString>, nav: TitleBarNav, sidebar: f32) -> Self {
        Self { title: title.into(), nav, sidebar: sidebar.clamp(0., 1.), fullscreen: false, right_pane: None, share: None, open_in: None, trajectory: None }
    }

    /// In a fullscreen window: no room for the traffic lights.
    pub fn fullscreen(mut self, fullscreen: bool) -> Self {
        self.fullscreen = fullscreen;
        self
    }

    /// The share button, between the trajectory's and the right pane's.
    pub fn share(mut self, share: super::share::ShareButton) -> Self {
        self.share = Some(share);
        self
    }

    /// The "Open in" control at the right, left of the trajectory's button.
    pub fn open_in(mut self, open_in: super::open_in::OpenIn) -> Self {
        self.open_in = Some(open_in);
        self
    }

    /// The trajectory's button, left of the right pane's (filled while it shows).
    pub fn trajectory(mut self, shown: bool, on_toggle: ClickHandler) -> Self {
        self.trajectory = Some((shown, on_toggle));
        self
    }

    /// The right pane's button at the right (filled while the pane is open).
    pub fn right_pane(mut self, open: bool, on_toggle: ClickHandler) -> Self {
        self.right_pane = Some((open, on_toggle));
        self
    }
}

impl RenderOnce for TitleBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let inset = if self.fullscreen { size::FULLSCREEN_INSET } else { size::TRAFFIC_LIGHTS_W };
        let nav_end = f32::from(inset) + NAV_W;
        // The content starts after the sidebar's panel and the gap beside it, as far as it's shown.
        let content_x = f32::from(size::PANEL_INSET + (size::SIDEBAR_W + size::PANEL_GAP) * self.sidebar);
        let title_x = (content_x + TITLE_INSET).max(nav_end + TITLE_INSET);
        // A new thread, over the sidebar's right edge. It holds still as the sidebar does, and the
        // content's edge covers it as the sidebar hides (its box ends there); it fades too, gone
        // before the title glides over its place.
        let fade = ((self.sidebar - 0.7) / 0.3).clamp(0., 1.);
        let new_thread = (fade > 0.).then(|| {
            // Done, search and new thread: three buttons and the gaps between them.
            let x = size::PANEL_INSET + size::SIDEBAR_W - size::ICON_BUTTON * 3. - px(2.) * 2. - px(4.);
            div()
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .w(px(content_x))
                .overflow_hidden()
                .child(div().absolute().left(x).h_full().flex().items_center().opacity(fade).child(self.nav.new_thread()))
        });
        drag_region(div().id("titlebar"), "titlebar", window, cx)
            .relative()
            .h(size::TITLE_BAR_H)
            .flex_none()
            .flex()
            .items_center()
            .pl(inset)
            .pr(size::PANEL_INSET)
            .children(new_thread)
            .child(self.nav.buttons())
            .child(div().flex_none().w(px(title_x - nav_end)))
            .child(div().min_w_0().flex_1().truncate().text_size(text::MD).text_color(color::text_2()).child(self.title))
            .when_some(self.open_in, |d, o| d.child(div().mr_1().child(super::open_in::open_in_control(o))))
            .when_some(self.trajectory, |d, (shown, toggle)| {
                d.child(
                    icon_button("toggle-trajectory", Lucide::TextSearch, true, shown)
                        .mr_0p5()
                        .tip_action("Trajectory", &ToggleTrajectory)
                        .on_click(move |e, w, cx| toggle(e, w, cx)),
                )
            })
            .when_some(self.share, |d, s| d.child(div().mr_0p5().child(super::share::share_control(s))))
            .when_some(self.right_pane, |d, (open, toggle)| {
                d.child(
                    icon_button("toggle-right-pane", Lucide::PanelRight, true, open)
                        .tip_action("Right Pane", &ToggleRightPane)
                        .on_click(move |e, w, cx| toggle(e, w, cx)),
                )
            })
    }
}

#[cfg(feature = "dev")]
pub fn previews() -> Vec<crate::preview::ComponentPreview> {
    use crate::preview::{Area, ComponentPreview, Example};
    let title = "Fix the failing smoke test in space-core";
    let tools = move |shown: bool| {
        TitleBar::new(title, TitleBarNav::inert(true, true, false), 1.)
            .share(super::share::fixture(super::share::ShareState::Off, false))
            .open_in(super::open_in::fixture())
            .trajectory(shown, Rc::new(|_, _, _| {}))
            .right_pane(false, Rc::new(|_, _, _| {}))
    };
    vec![
        ComponentPreview::new(Area::Shell, "Title bar", "Across the window; the traffic lights sit in its left inset (none in fullscreen).")
            .stacked()
            .example(Example::new("with sidebar", move |_, _| tools(false).into_any_element()).width(px(1100.)))
            .example(Example::new("fullscreen", move |_, _| tools(false).fullscreen(true).into_any_element()).width(px(1100.)))
            .example(
                Example::new("fullscreen, sidebar hidden", move |_, _| {
                    TitleBar::new(title, TitleBarNav::inert(false, true, true), 0.).fullscreen(true).into_any_element()
                })
                .width(px(1100.)),
            )
            .example(Example::new("trajectory shown", move |_, _| tools(true).into_any_element()).width(px(1100.)))
            .example(
                Example::new("sidebar hidden", move |_, _| {
                    TitleBar::new(title, TitleBarNav::inert(false, true, true), 0.).into_any_element()
                })
                .width(px(1100.)),
            )
            .example(
                Example::new("shared", move |_, _| {
                    TitleBar::new(title, TitleBarNav::inert(true, true, false), 1.)
                        .share(super::share::fixture(super::share::ShareState::Shared, false))
                        .open_in(super::open_in::fixture())
                        .right_pane(false, Rc::new(|_, _, _| {}))
                        .into_any_element()
                })
                .width(px(1100.)),
            )
            .example(
                Example::new("sharing", move |_, _| {
                    TitleBar::new(title, TitleBarNav::inert(true, true, false), 1.)
                        .share(super::share::fixture(super::share::ShareState::Busy, false))
                        .open_in(super::open_in::fixture())
                        .right_pane(false, Rc::new(|_, _, _| {}))
                        .into_any_element()
                })
                .width(px(1100.)),
            )
            .example(
                Example::new("shared, menu", move |_, _| {
                    let s = super::share::fixture(super::share::ShareState::Shared, true);
                    let menu = super::share::share_menu(s.on_menu, s.on_copy, s.on_open, s.on_stop);
                    div().flex().justify_end().child(menu).into_any_element()
                })
                .width(px(900.)),
            )
            .example(
                Example::new("open in, menu", move |_, _| {
                    let o = super::open_in::fixture();
                    let menu = super::open_in::open_in_menu(&o.apps, o.on_pick.clone(), o.on_copy_path.clone());
                    div().flex().justify_end().child(menu).into_any_element()
                })
                .width(px(900.)),
            ),
    ]
}
