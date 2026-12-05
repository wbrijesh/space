//! Thread search (⇧⌘F, or 🔍 in the title bar): it takes the sidebar's place over its threads.
//! At the top, the search field and whether done threads are searched too; below, the threads
//! that match, grouped by project as the sidebar groups them (the app lays them out), each with
//! the line it matched in when that isn't its title.

use gpui::component::input::{Input, InputState};
use gpui::component::{Icon, IconName, Sizable as _};
use gpui::*;

use super::settings::{ToggleHandler, toggle};
use crate::theme::{color, size, text};

/// The key context of the search field (↑, ↓ and Esc in it).
pub const CONTEXT: &str = "ThreadSearch";

/// The top of the search sidebar: the field, and Include Done with its switch.
pub fn search_header(input: &Entity<InputState>, include_done: bool, on_include_done: ToggleHandler, window: &Window) -> Div {
    div()
        .key_context(CONTEXT)
        .flex_none()
        .flex()
        .flex_col()
        .gap_1()
        .px_1p5()
        .pt_1()
        .pb_1p5()
        .child(
            div()
                .h(size::THREAD_ROW_H)
                .flex()
                .items_center()
                .px_1()
                .rounded(crate::theme::radius::MD)
                .bg(color::surface())
                .border_1()
                .border_color(color::border())
                // Clicks on the field stay on it (the window's focus sink would take its focus).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(input)
                            .small()
                            .appearance(false)
                            .prefix(Icon::new(IconName::Search).size(size::ICON_SM).text_color(color::text_3())),
                    ),
                ),
        )
        .child(
            div()
                .h(size::SIDEBAR_SECTION_H)
                .flex()
                .items_center()
                .px_2p5()
                .text_size(text::XS)
                .text_color(color::text_2())
                .child(div().flex_1().child("Include Done"))
                .child(toggle("search-include-done", include_done, on_include_done, window)),
        )
}

/// What the results say when there are none to show: `searching`, the threads are still being
/// read; `query`, what was typed (empty: nothing yet).
pub fn search_hint(query: &str, searching: bool) -> Div {
    let label = match () {
        _ if query.trim().is_empty() => "Search titles, projects and what was said".to_string(),
        _ if searching => "Searching…".to_string(),
        _ => "No threads match".to_string(),
    };
    div().px_2p5().py_2().text_size(text::SM).text_color(color::text_3()).child(label)
}
