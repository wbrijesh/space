//! Design tokens. Every color, size, radius, font and timing in the UI comes from here;
//! components never use raw literals for these.
//!
//! * [`color`] — palette as functions (`color::text()`), plus [`color::ALL`] for the gallery.
//! * [`space`] — spacing for computed layout. Plain layout spacing uses GPUI's 4px scale
//!   helpers (`gap_2` = 8px, `px_3` = 12px), which is the same scale.
//! * [`size`] — control heights, icon sizes, layout widths.
//! * [`radius`], [`text`] (type scale + font families), [`motion`] (durations and easings).
//!
//! [`install`] maps the tokens onto gpui-component's theme so stock widgets (textarea,
//! popup menus, tooltips, scrollbars) match.

pub mod motion;

use gpui::component::Theme;
use gpui::{App, FontWeight, Hsla, Pixels, StyleRefinement, Styled as _, px, rgba};

macro_rules! colors {
    ($($(#[doc = $doc:literal])* $name:ident = $hex:literal;)*) => {
        $(
            $(#[doc = $doc])*
            pub fn $name() -> Hsla {
                rgba($hex).into()
            }
        )*
        /// Every color token as (name, `0xRRGGBBAA`, doc), for the gallery's Tokens page.
        pub const ALL: &[(&str, u32, &str)] = &[$((stringify!($name), $hex, concat!($($doc),*))),*];
    };
}

/// Color tokens (`0xRRGGBBAA`).
pub mod color {
    use super::*;

    colors! {
        /// Window / main column background.
        bg = 0x101010ff;
        /// The window's chrome (title bar, around the panels), the lightest. Also code blocks'
        /// headers.
        bg_sidebar = 0x1a1a1aff;
        /// The side panels (the left panel, the right pane): halfway between the chrome and the
        /// chat's panel, which is the darkest, where the work is.
        bg_side = 0x151515ff;
        /// Raised surfaces: cards, quiet hover on rows.
        surface = 0x1f1f1fff;
        /// The composer's card: a step brighter than other cards, so the input stands out.
        composer = 0x242424ff;
        /// User bubbles, muted fills.
        surface_2 = 0x262626ff;
        /// Hover fill for buttons.
        hover = 0x262626ff;
        /// Pressed / selected fill.
        pressed = 0x2e2e2eff;
        /// The item under the pointer in a menu (every menu: the composer's, right-click,
        /// Settings' dropdowns): clearly lighter than the menu's card.
        menu_highlight = 0x3a3a3aff;
        /// Code blocks in replies: a little darker than the thread, so they stand apart from
        /// your messages' bubbles; with a lighter border (and the rule under their top bar).
        code_bg = 0x0b0b0bff;
        code_border = 0x222222ff;
        /// Links in replies (softer than the accent; no underline).
        md_link = 0x58a6ffff;
        /// Inline code in replies: a fill a step above the thread, with a hairline.
        md_code_bg = 0x222222ff;
        md_code_border = 0x2e2e2eff;
        /// The bar beside a quote in a reply.
        md_quote_bar = 0x4a4a4aff;
        /// `<mark>` in a reply: a faint highlight.
        md_mark = 0xbb800926;
        /// 1px hairlines.
        border = 0x2a2a2aff;
        /// Focused borders, tracks.
        border_strong = 0x3a3a3aff;
        /// Primary text.
        text = 0xecececff;
        /// Secondary text.
        text_2 = 0x9a9a9aff;
        /// Muted text, icons.
        text_3 = 0x6b6b6bff;
        /// Accent: selection, primary buttons, progress.
        accent = 0x2f7cf6ff;
        accent_hover = 0x3d86f7ff;
        /// Text on accent fills.
        on_accent = 0xffffffff;
        /// Text selection.
        selection = 0x2f7cf655;
        /// Find in thread: every match, and the current one.
        find_match = 0xd2992238;
        find_current = 0xd2992299;
        /// Status: success / done.
        green = 0x3fb950ff;
        /// Status: needs attention / waiting.
        yellow = 0xd29922ff;
        /// Status: error.
        red = 0xf85149ff;
        /// Status: new output (unread).
        blue = 0x2f7cf6ff;
        /// Assistant records (Trajectory).
        violet = 0xa371f7ff;
        red_bg = 0xf851491a;
        red_border = 0xf8514955;
        yellow_bg = 0xd299221a;
        yellow_border = 0xd2992266;
        scrollbar_thumb_hover = 0x4a4a4aff;
        /// Trajectory view background: the panel's own, like every other view in it.
        trajectory_bg = 0x101010ff;
        /// Row hover on the Trajectory background.
        trajectory_hover = 0x1a1a1aff;
        /// Selected row on the Trajectory background.
        trajectory_selected = 0x262626ff;
        /// Terminal colors: GitHub Dark's ANSI palette (Space's accents are its values). The
        /// terminal's background is `bg_side`, the right pane's; its text is `text`.
        term_black = 0x484f58ff;
        term_red = 0xff7b72ff;
        term_green = 0x3fb950ff;
        term_yellow = 0xd29922ff;
        term_blue = 0x58a6ffff;
        term_magenta = 0xbc8cffff;
        term_cyan = 0x39c5cfff;
        term_white = 0xb1bac4ff;
        term_bright_black = 0x6e7681ff;
        term_bright_red = 0xffa198ff;
        term_bright_green = 0x56d364ff;
        term_bright_yellow = 0xe3b341ff;
        term_bright_blue = 0x79c0ffff;
        term_bright_magenta = 0xd2a8ffff;
        term_bright_cyan = 0x56d4ddff;
        term_bright_white = 0xffffffff;
    }
}

/// The terminal's palette (`0xRRGGBB`), from the tokens: the background is the right pane's.
pub fn terminal_palette() -> space_terminal::Palette {
    let hex = |name: &str| ALL_COLORS.iter().find(|(n, _, _)| *n == name).map_or(0, |(_, v, _)| v >> 8);
    let ansi = [
        "term_black", "term_red", "term_green", "term_yellow", "term_blue", "term_magenta", "term_cyan", "term_white",
        "term_bright_black", "term_bright_red", "term_bright_green", "term_bright_yellow", "term_bright_blue",
        "term_bright_magenta", "term_bright_cyan", "term_bright_white",
    ]
    .map(hex);
    space_terminal::Palette { ansi, foreground: hex("text"), background: hex("bg_side"), cursor: hex("text") }
}

use color::ALL as ALL_COLORS;

/// Spacing scale (4px base) for computed layout values.
pub mod space {
    pub const XXS: f32 = 2.;
    pub const XS: f32 = 4.;
    pub const SM: f32 = 6.;
    pub const MD: f32 = 8.;
    pub const LG: f32 = 12.;
    pub const XL: f32 = 16.;
    pub const XXL: f32 = 24.;
    /// Gallery listing.
    pub const ALL: &[(&str, f32)] = &[("XXS", XXS), ("XS", XS), ("SM", SM), ("MD", MD), ("LG", LG), ("XL", XL), ("XXL", XXL)];
}

/// Corner radii.
pub mod radius {
    use super::*;
    pub const XS: Pixels = px(4.);
    pub const SM: Pixels = px(6.);
    /// Buttons, rows.
    pub const MD: Pixels = px(7.);
    pub const LG: Pixels = px(8.);
    /// Cards, banners.
    pub const XL: Pixels = px(10.);
    pub const XXL: Pixels = px(12.);
    /// Message bubbles, the find bar.
    pub const CARD: Pixels = px(18.);
    pub const ALL: &[(&str, Pixels)] =
        &[("XS", XS), ("SM", SM), ("MD", MD), ("LG", LG), ("XL", XL), ("XXL", XXL), ("CARD", CARD)];
}

/// Control heights, icon sizes and layout widths.
pub mod size {
    use super::*;
    pub const TITLE_BAR_H: Pixels = px(36.);
    /// The content panel's distance from the window's edges and the sidebar.
    pub const PANEL_INSET: Pixels = px(4.);
    /// Between two panels: two-thirds of the inset, since two borders face each other there
    /// and the same space reads wider than at the window's edge.
    pub const PANEL_GAP: Pixels = px(8. / 3.);
    /// The bars along the top of a pane (Chat | Trajectory, the terminal's tabs), the same
    /// height so they line up side by side. Includes the bottom border.
    pub const PANE_BAR_H: Pixels = px(33.);
    /// The folder tree's column beside open files in the right pane.
    pub const PANE_TREE_W: Pixels = px(240.);
    pub const SIDEBAR_W: Pixels = px(316.);
    /// Width reserved for the macOS traffic lights (at x=13, 60px wide) plus a gap before
    /// the first title-bar button, while the window shows them (not in fullscreen).
    pub const TRAFFIC_LIGHTS_W: Pixels = px(76.);
    /// The title bar's left inset in fullscreen, where macOS hides the traffic lights (they come
    /// down with the menu bar): the sidebar toggle, the first button, sits over the sidebar's
    /// column of icons, its icon centered over the Settings gear at the sidebar's foot (the panel's
    /// inset and border, the list's 6 px and a row's 10 px, then half the 14 px icon: 28).
    pub const FULLSCREEN_INSET: Pixels = px(14.);
    pub const CONTENT_MAX_W: Pixels = px(760.);
    /// The chat's narrowest: a narrowing window closes the right pane, then the sidebar, to keep it.
    pub const CHAT_MIN_W: Pixels = px(600.);
    /// Your messages' bubbles take at most 82% of the column, and never more than this.
    pub const USER_BUBBLE_MAX_W: Pixels = px(560.);

    pub const ICON_XS: Pixels = px(11.);
    pub const ICON_SM: Pixels = px(12.);
    pub const ICON: Pixels = px(14.);
    pub const ICON_MD: Pixels = px(16.);

    pub const DOT: Pixels = px(7.);
    /// Small chips (attachments).
    pub const CHIP_H: Pixels = px(24.);
    /// Square icon buttons.
    pub const ICON_BUTTON: Pixels = px(28.);
    /// Context menus (right-click) are at least this wide, like macOS menus.
    pub const CONTEXT_MENU_W: Pixels = px(220.);
    /// A context menu's rows: compact, like macOS menus.
    pub const CONTEXT_ROW_H: Pixels = px(26.);
    /// Transcript rows (thought, tool, working).
    pub const ROW_H: Pixels = px(30.);
    /// Sidebar thread rows.
    pub const THREAD_ROW_H: Pixels = px(32.);
    /// A section header in the sidebar's thread list (Pinned, Today…), and the space above one
    /// that follows another section (none below: its rows start right under it).
    pub const SIDEBAR_SECTION_H: Pixels = px(24.);
    pub const SIDEBAR_SECTION_GAP: Pixels = px(10.);
    /// Round composer buttons (+, send).
    pub const ROUND_BUTTON: f32 = 32.;
    /// Activity spinners.
    pub const SPINNER_SM: f32 = 14.;
    pub const SPINNER_MD: f32 = 16.;
    pub const SPINNER_LG: f32 = 18.;
    pub const CONTEXT_RING: f32 = 16.;
    /// Fade at the bottom of the transcript, above the composer; also the space left under the
    /// last item, so it clears the fade when scrolled to the end.
    pub const SCROLL_FADE_H: Pixels = px(43.);
    /// A scroll area follows its bottom while the user is within this distance of it.
    pub const FOLLOW_SLOP: f32 = 24.;
    /// Gap between the scroll-to-bottom button and the bottom of its scroll area (the top of
    /// the composer card).
    pub const SCROLL_BUTTON_INSET: Pixels = px(12.);
    /// Settings rows (label + description on the left, a control on the right): a one-line
    /// row's height; a description makes it taller.
    pub const SETTINGS_ROW_H: Pixels = px(40.);
    /// Settings dropdowns, so a section's controls line up.
    pub const SETTINGS_SELECT_W: Pixels = px(200.);
}

/// Type scale and font families.
pub mod text {
    use super::*;
    /// IBM Plex Sans, embedded ([`FONTS`]). Static faces, not the system's SF Pro: SF is a variable
    /// font, and CoreText applies its variations to every glyph it shapes, about a fifth of the
    /// main thread while a reply streams (docs/performance.md, Known costs).
    pub const UI_FONT: &str = "IBM Plex Sans";
    /// The UI font's faces: the weights Space uses (regular, medium, semibold, bold), upright and
    /// italic. Licensed under the SIL Open Font License (`crates/space-ui/fonts/OFL.txt`).
    pub const FONTS: &[&[u8]] = &[
        include_bytes!("../../fonts/IBMPlexSans-Regular.ttf"),
        include_bytes!("../../fonts/IBMPlexSans-Italic.ttf"),
        include_bytes!("../../fonts/IBMPlexSans-Medium.ttf"),
        include_bytes!("../../fonts/IBMPlexSans-MediumItalic.ttf"),
        include_bytes!("../../fonts/IBMPlexSans-SemiBold.ttf"),
        include_bytes!("../../fonts/IBMPlexSans-SemiBoldItalic.ttf"),
        include_bytes!("../../fonts/IBMPlexSans-Bold.ttf"),
        include_bytes!("../../fonts/IBMPlexSans-BoldItalic.ttf"),
    ];
    pub const MONO_FONT: &str = "Menlo";

    pub const XS: Pixels = px(11.);
    pub const CODE: Pixels = px(12.);
    pub const SM: Pixels = px(12.5);
    pub const MD: Pixels = px(13.5);
    pub const BODY: Pixels = px(14.5);
    /// Page headings (Settings).
    pub const HEADING: Pixels = px(22.);
    pub const TITLE: Pixels = px(26.);
    /// Line height multipliers.
    pub const LEADING_TIGHT: f32 = 1.4;
    pub const LEADING: f32 = 1.5;
    pub const LEADING_PROSE: f32 = 1.6;

    pub const ALL: &[(&str, Pixels)] =
        &[("XS", XS), ("CODE", CODE), ("SM", SM), ("MD", MD), ("BODY", BODY), ("HEADING", HEADING), ("TITLE", TITLE)];
}

/// Map the tokens onto gpui-component's theme (call after `Theme::change`).
pub fn install(cx: &mut App) {
    use color::*;
    Theme::update(cx, |t| {
        t.font_family = text::UI_FONT.into();
        t.mono_font_family = text::MONO_FONT.into();
        t.font_size = px(14.);
        t.radius = radius::LG;
        t.radius_lg = radius::XXL;
        t.shadow = true;
        t.background = bg();
        t.foreground = text();
        t.muted = surface_2();
        // Inputs' placeholders (and code views' line numbers): the faintest text.
        t.muted_foreground = text_3();
        t.border = border();
        t.input = border_strong();
        t.ring = accent();
        t.caret = text();
        // The caret stops blinking (visible) 10 s after the last key, click or focus, as GTK's
        // does: each blink redraws the window (docs/performance.md, Energy).
        t.cursor_blink = gpui::component::input::CursorBlink::default().with_idle_timeout(std::time::Duration::from_secs(10));
        t.selection = selection();
        // Popup menus' hovered item (Settings' dropdowns), as in Space's own menus.
        t.accent = menu_highlight();
        t.accent_foreground = text();
        t.popover = surface();
        t.popover_foreground = text();
        // gpui-component's `primary`: of its widgets Space uses only the switch, as the track of
        // one that's on (and the gallery's slider).
        t.primary = accent();
        t.primary_hover = accent_hover();
        t.primary_active = accent();
        t.primary_foreground = on_accent();
        t.secondary = surface_2();
        t.secondary_hover = pressed();
        t.secondary_active = pressed();
        t.secondary_foreground = text();
        t.list_active = hover();
        t.list_hover = hover();
        t.link = accent_hover();
        // No track: only the thumb shows, over whatever surface scrolls (the composer card too).
        t.scrollbar = gpui::transparent_black();
        t.scrollbar_thumb = border_strong();
        t.scrollbar_thumb_hover = scrollbar_thumb_hover();
        // Switches: accent track when on (`primary`), a quiet track when off, white thumb.
        t.switch = border_strong();
        t.switch_thumb = on_accent();
        t.highlight_theme = syntax_theme();
    });
    markdown_style(cx);
}

/// How replies' markdown looks (code blocks, headings, lists, quotes, tables, links, inline
/// code), on top of the text style gpui-component installs. Replies use it through
/// `TextViewDefaults`, so every text view gets the same look.
fn markdown_style(cx: &mut App) {
    use gpui::base::text::TextViewDefaults;
    let defaults = TextViewDefaults::global(cx);
    let Some(style) = defaults.style().cloned() else { return };
    let mut block = style.code_block().clone();
    block.border_color = Some(color::code_border());
    let style = style
        .with_code_background(color::code_bg())
        .with_code_block(block)
        .with_paragraph_gap(gpui::rems(0.75))
        .with_heading(heading_style)
        // Bullets and numbers step back behind the text; done tasks' boxes use it too.
        .with_list_style(StyleRefinement::default().text_color(color::text_3()))
        // Links: a softer blue, medium weight, no underline (they're clickable anyway).
        .with_link(color::md_link())
        .with_link_underline(false)
        .with_link_weight(FontWeight::MEDIUM)
        // Inline code: a quiet chip a step above the thread, a little smaller than the text.
        .with_inline_code(gpui::HighlightStyle { background_color: Some(color::md_code_bg()), ..Default::default() })
        // Rules, table lines and frames: the code blocks' soft border.
        .with_border(color::code_border())
        // Quotes: a visible bar, the text a step back.
        .with_blockquote_style(
            StyleRefinement::default().border_color(color::md_quote_bar()).text_color(color::text_2()).pl(px(12.)),
        )
        // Tables: on the thread, framed like code blocks; the header in medium weight, a step back.
        .with_table(StyleRefinement::default().bg(gpui::transparent_black()).border_color(color::code_border()))
        .with_table_head(
            StyleRefinement::default()
                .bg(gpui::transparent_black())
                .text_color(color::text_2())
                .font_weight(FontWeight::MEDIUM),
        )
        .with_inline_code_style(
            StyleRefinement::default()
                .text_size(px(13.))
                .bg(color::md_code_bg())
                .border_1()
                .border_color(color::md_code_border())
                .rounded(px(4.))
                .px(px(4.)),
        );
    defaults.with_style(style).install(cx);
}

/// Headings in replies: three sizes for the levels that organize a reply, then body-sized
/// bold text for the rest, all in the text color.
fn heading_style(level: u8) -> StyleRefinement {
    let (scale, weight) = match level {
        1 => (1.45, FontWeight::SEMIBOLD),
        2 => (1.25, FontWeight::SEMIBOLD),
        3 => (1.1, FontWeight::SEMIBOLD),
        4 => (1., FontWeight::SEMIBOLD),
        _ => (1., FontWeight::MEDIUM),
    };
    StyleRefinement::default().text_size(text::BODY * scale).font_weight(weight).text_color(color::text())
}

/// Code blocks' syntax colors: GitHub Dark, as the terminal uses.
fn syntax_theme() -> std::sync::Arc<gpui::component::highlighter::HighlightTheme> {
    use gpui::component::highlighter::HighlightTheme;
    let c = |hex: &str| serde_json::json!({ "color": hex });
    let (red, blue, light_blue, purple, orange, green, gray) =
        ("#ff7b72", "#79c0ff", "#a5d6ff", "#d2a8ff", "#ffa657", "#7ee787", "#8b949e");
    let style = serde_json::json!({
        "editor.background": "#262626",
        "editor.foreground": "#ececec",
        // The Files view's line numbers: opaque, as the pane, so scrolled code doesn't show through.
        "editor.gutter.background": "#141414",
        "syntax": {
            "attribute": c(blue),
            "boolean": c(blue),
            "comment": c(gray),
            "comment.doc": c(gray),
            "constant": c(blue),
            "constructor": c(purple),
            "embedded": c("#ececec"),
            "enum": c(orange),
            "function": c(purple),
            "keyword": c(red),
            "label": c(blue),
            "link_text": c(light_blue),
            "link_uri": c(light_blue),
            "number": c(blue),
            "operator": c(red),
            "preproc": c(red),
            "property": c(blue),
            "punctuation.special": c(red),
            "string": c(light_blue),
            "string.escape": c(blue),
            "string.regex": c(light_blue),
            "string.special": c(light_blue),
            "string.special.symbol": c(blue),
            "tag": c(green),
            "tag.doctype": c(gray),
            "text.literal": c(light_blue),
            "title": c(blue),
            "type": c(orange),
            "variable.special": c(blue),
            "variant": c(blue),
        },
    });
    let theme = serde_json::json!({ "name": "Space", "appearance": "dark", "style": style });
    match serde_json::from_value::<HighlightTheme>(theme) {
        Ok(theme) => std::sync::Arc::new(theme),
        Err(e) => {
            eprintln!("syntax theme: {e}");
            HighlightTheme::default_dark()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn syntax_theme_parses() {
        let theme = super::syntax_theme();
        assert_eq!(theme.name, "Space", "fell back to the default theme");
        assert!(theme.keyword.is_some() && theme.string.is_some());
    }

    #[test]
    fn fullscreen_toggle_sits_over_the_settings_gear() {
        use super::size::*;
        // The gear's center: the panel's inset and border, the list's and a row's padding, half the icon.
        let gear = PANEL_INSET + gpui::px(1. + 6. + 10.) + ICON / 2.;
        assert_eq!(FULLSCREEN_INSET + ICON_BUTTON / 2., gear);
    }
}
