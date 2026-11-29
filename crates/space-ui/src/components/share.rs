//! The title bar's share button, between the trajectory's and the right pane's. Not shared: a click shares the thread and copies its link
//! (what happened is told in the window's notice). While that runs: a spinner. Shared: the icon
//! in the accent, and a click opens a menu: Copy Link (bringing what the link shows up to date
//! first), Open in Browser, Stop Sharing… (which asks first).

use std::rc::Rc;

use gpui::assets::IconName as Lucide;
use gpui::component::Icon;
use gpui::prelude::FluentBuilder as _;
use gpui::*;

use super::loaders::Spinner;
use super::menu;
use super::tip::TipExt as _;
use super::widgets::icon_button;
use crate::theme::{color, radius, size};

pub type Handler = Rc<dyn Fn(&mut Window, &mut App)>;
pub type BoolHandler = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareState {
    /// Not shared: a click shares it.
    Off,
    /// Being shared (or its link updated, or taken down).
    Busy,
    /// Shared: a click opens the menu.
    Shared,
}

pub struct ShareButton {
    pub state: ShareState,
    pub menu_open: bool,
    /// Share the thread (from [`ShareState::Off`]).
    pub on_share: Handler,
    /// Open (`true`) or close the menu (from [`ShareState::Shared`]).
    pub on_menu: BoolHandler,
    pub on_copy: Handler,
    pub on_open: Handler,
    pub on_stop: Handler,
}

/// The button, and its menu when open.
pub fn share_control(b: ShareButton) -> Div {
    let ShareButton { state, menu_open, on_share, on_menu, on_copy, on_open, on_stop } = b;
    let button: AnyElement = match state {
        ShareState::Busy => div()
            .id("share")
            .size(size::ICON_BUTTON)
            .flex()
            .items_center()
            .justify_center()
            .child(Spinner::new(size::SPINNER_SM))
            .tip("Sharing…")
            .into_any_element(),
        ShareState::Off => icon_button("share", Lucide::Share2, true, false)
            .tip("Share")
            .on_click(move |_, w, cx| on_share(w, cx))
            .into_any_element(),
        ShareState::Shared => {
            let toggle = on_menu.clone();
            // As an icon button, in the accent: it stays blue under the pointer and while its menu is open.
            div()
                .id("share")
                .size(size::ICON_BUTTON)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(radius::MD)
                .text_color(color::accent_hover())
                .when(menu_open, |d| d.bg(color::hover()))
                .hover(|s| s.bg(color::hover()))
                .active(|s| s.bg(color::pressed()))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(Icon::new(Lucide::Share2).size(size::ICON_MD))
                .tip("Shared")
                .on_click(move |_, w, cx| toggle(!menu_open, w, cx))
                .into_any_element()
        }
    };
    div().relative().child(button).when(state == ShareState::Shared && menu_open, |d| {
        let close = on_menu.clone();
        d.child(menu::dropdown(true, share_menu(on_menu, on_copy, on_open, on_stop), move |w, cx| close(false, w, cx)))
    })
}

/// The shared thread's menu. Each pick closes it.
pub fn share_menu(on_menu: BoolHandler, on_copy: Handler, on_open: Handler, on_stop: Handler) -> Div {
    let item = |id: &'static str, label: &'static str, pick: Handler| {
        let close = on_menu.clone();
        menu::row(id).child(div().flex_1().child(label)).on_click(move |_, w, cx| {
            close(false, w, cx);
            pick(w, cx);
        })
    };
    menu::surface()
        .min_w(px(200.))
        .child(item("share-copy", "Copy Link", on_copy))
        .child(item("share-open", "Open in Browser", on_open))
        .child(menu::separator())
        .child(item("share-stop", "Stop Sharing…", on_stop))
}

/// Fixture handlers for previews.
#[cfg(feature = "dev")]
pub fn fixture(state: ShareState, menu_open: bool) -> ShareButton {
    ShareButton {
        state,
        menu_open,
        on_share: Rc::new(|_, _| {}),
        on_menu: Rc::new(|_, _, _| {}),
        on_copy: Rc::new(|_, _| {}),
        on_open: Rc::new(|_, _| {}),
        on_stop: Rc::new(|_, _| {}),
    }
}
