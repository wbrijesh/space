//! Transcript items (user bubble, markdown reply, thought, tool call, permission card, plan,
//! error, divider, working row) and [`transcript_items`], which lays out a session's items.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::assets::IconName as Lucide;
use gpui::component::input::{Textarea, TextareaState};
use gpui::component::text::{TextView, TextViewMotion, TextViewState};
use gpui::component::{Icon, IconName, Sizable as _};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use space_core::protocol::{RetryState, TurnUsage};
use space_core::{PermissionDecision, PermissionRequest, PlanEntry, SessionState, TextRef, ToolCallInfo, ToolStatus, TranscriptItem};

use super::images::{OpenPicsHandler, Pic, message_images};
use super::pastes::{self, OpenTextHandler, paste_chip};
use super::quote::SentQuote;
use gpui::base::SelectableText;
use super::message_actions::{ActionHandlers, MessageActions, message_actions};
use super::turns::{SectionOverrides, SectionToggleHandler, WorkSection, is_blank_reply, section_row, work_sections};
use super::loaders::Spinner;
use super::tip::TipExt as _;
use super::widgets::{pill_button, status_dot};
use crate::format;
use crate::theme::{color, radius, size, text};

pub type ToggleHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub type AnswerHandler = Rc<dyn Fn(u64, PermissionDecision, &mut Window, &mut App)>;
/// Scroll the transcript so this (window coordinates) is in view.
pub type RevealHandler = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App)>;

/// Find's matches in one message bubble: byte ranges of its trimmed text, the current one, and
/// (for the current match) the flag asking to scroll to it once it's laid out, with the scroll.
#[derive(Clone)]
pub struct BubbleMarks {
    pub ranges: Vec<Range<usize>>,
    pub current: Option<Range<usize>>,
    pub reveal: Option<(Rc<Cell<bool>>, RevealHandler)>,
}

/// Find's matches in your messages: by item index, ranges of the trimmed text; the current
/// match; and whether to scroll to it (done by its bubble once laid out). Matches in replies
/// are highlighted by their [`TextViewState`]s.
pub struct FindMarks<'a> {
    pub user: &'a HashMap<usize, Vec<Range<usize>>>,
    pub current: Option<(usize, Range<usize>)>,
    pub reveal: Rc<Cell<bool>>,
}

/// Gap between transcript items; tool calls and thoughts stack tightly.
const GAP: Pixels = px(18.);
const GAP_TIGHT: Pixels = px(2.);
/// Max tool-output lines shown when a tool row is expanded.
const TOOL_MAX_LINES: usize = 40;

/// A user message: its pictures (right-aligned, above), then the bubble with any file chips and
/// the text. `id` is unique in the thread (element ids of the pictures).
/// A message longer than this many lines is shown cut to [`FOLD_SHOWN`] lines, with Show more.
const FOLD_ABOVE: usize = 20;
const FOLD_SHOWN: usize = 12;
/// The bubble's side padding (`px_4`), taken off its width for the text.
const BUBBLE_PAD_X: Pixels = px(16.);

/// A long message's fold: its transcript index, whether it's open, and the toggle.
pub type UserFold = (usize, bool, ToggleHandler);

/// What a user message carries besides its text: files, pictures and pasted texts, and what a
/// click on a picture or a pasted text opens.
#[derive(Default, Clone)]
pub struct UserExtras<'a> {
    pub attachments: &'a [PathBuf],
    pub pics: Vec<Pic>,
    pub on_open: Option<OpenPicsHandler>,
    /// Pasted texts: saved ones open on click; a message not sent yet has only their sizes.
    pub texts: &'a [TextRef],
    pub unsaved_texts: Vec<u64>,
    pub on_open_text: Option<OpenTextHandler>,
    /// Text it quotes from the transcript.
    pub quote: Option<&'a str>,
    /// Picked from the keyboard to go back to (rewind mode): its bubble is highlighted.
    pub picked: bool,
}

pub fn user_message(id: impl Into<SharedString>, text_: &str, extras: UserExtras<'_>, fold: Option<UserFold>, marks: Option<BubbleMarks>) -> Div {
    let id = id.into();
    let UserExtras { attachments, pics, on_open, texts, unsaved_texts, on_open_text, quote, picked } = extras;
    let pastes: Vec<Stateful<Div>> = texts
        .iter()
        .enumerate()
        .map(|(ix, t)| {
            let open = on_open_text.clone().map(|open| {
                let t = t.clone();
                Rc::new(move |w: &mut Window, cx: &mut App| open(t.clone(), w, cx)) as pastes::Handler
            });
            paste_chip(format!("{id}-text-{ix}"), t.chars, open, None)
        })
        .chain(unsaved_texts.iter().enumerate().map(|(ix, chars)| paste_chip(format!("{id}-draft-text-{ix}"), *chars, None, None)))
        .collect();
    let has_bubble = !text_.trim().is_empty() || !attachments.is_empty() || !pastes.is_empty();
    let quote = quote.map(str::trim).filter(|q| !q.is_empty()).map(|q| div().px_1().child(SentQuote::new(format!("{id}-quote"), q.to_string())));
    // Over a bubble, the quote takes its width (shortened to fit); over pictures alone, as wide
    // as a bubble could be.
    let (over_bubble, alone) = if has_bubble && pics.is_empty() { (quote, None) } else { (None, quote) };
    let alone = alone.map(|q| div().flex().justify_end().child(div().w(relative(BUBBLE_SHARE)).flex().justify_end().child(div().max_w(size::USER_BUBBLE_MAX_W).child(q))));
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .children(alone)
        .when(!pics.is_empty(), |d| d.child(message_images(id.clone(), pics, on_open)))
        .when(has_bubble, |d| {
            let (quote, bubble) = bubble_with(id, text_, attachments, pastes, fold, marks, over_bubble, picked);
            d.children(quote).child(bubble)
        })
}

/// One of your messages being edited in place: its bubble holds a text field (⏎ sends it again
/// in the message's place, Esc leaves it as it was), with its pictures, pasted texts and files as
/// they were sent.
pub fn editing_message(id: impl Into<SharedString>, input: &Entity<TextareaState>, extras: UserExtras<'_>) -> Div {
    let id = id.into();
    let UserExtras { attachments, pics, on_open, texts, .. } = extras;
    let chips: Vec<AnyElement> = texts
        .iter()
        .enumerate()
        .map(|(ix, t)| paste_chip(format!("{id}-text-{ix}"), t.chars, None, None).into_any_element())
        .chain(attachments.iter().map(|p| attachment_chip(p).into_any_element()))
        .collect();
    let field = Textarea::new(input).appearance(false).xsmall().text_size(text::BODY);
    let bubble = div()
        .w(relative(BUBBLE_SHARE))
        .max_w(size::USER_BUBBLE_MAX_W)
        .flex()
        .flex_col()
        .gap_2()
        .px(BUBBLE_PAD_X - px(4.))
        .py_2()
        .rounded(radius::CARD)
        .bg(color::surface_2())
        .border_1()
        .border_color(color::border_strong())
        .line_height(relative(text::LEADING))
        .when(!chips.is_empty(), |d| d.child(div().px_1().flex().flex_wrap().gap_1p5().children(chips)))
        .child(field);
    let hint = div()
        .h(super::message_actions::ROW_H)
        .flex()
        .items_center()
        .justify_end()
        .gap_3()
        .px_1()
        .text_size(text::SM)
        .text_color(color::text_3())
        .child("Esc to cancel")
        .child(div().text_color(color::text_2()).child("⏎ to send"));
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .when(!pics.is_empty(), |d| d.child(message_images(id.clone(), pics, on_open)))
        .child(div().flex().justify_end().child(bubble))
        .child(hint)
}

/// Share of the column a bubble may take (and never more than [`size::USER_BUBBLE_MAX_W`]).
const BUBBLE_SHARE: f32 = 0.82;

thread_local! {
    /// Quoted bubbles' widths as last laid out, by their text's id: the quote over each takes it.
    static QUOTED_WIDTHS: std::cell::RefCell<std::collections::HashMap<SharedString, Pixels>> = std::cell::RefCell::default();
    /// The widest a bubble can be right now (82% of the column, as last laid out); until the
    /// first layout, the cap.
    static BUBBLE_ROOM: std::cell::Cell<Pixels> = const { std::cell::Cell::new(size::USER_BUBBLE_MAX_W) };
}

/// The width a full bubble's text wraps at.
fn bubble_text_width() -> Pixels {
    BUBBLE_ROOM.with(|r| r.get()).min(size::USER_BUBBLE_MAX_W) - BUBBLE_PAD_X * 2.
}

/// Whether a message is long enough to fold: more than [`FOLD_ABOVE`] lines as the bubble wraps
/// it at the width it has now.
pub fn is_long_message(text_: &str, window: &Window) -> bool {
    let text_ = text_.trim();
    let width = bubble_text_width();
    // Too short to wrap that far (the widest glyphs are well over 4px).
    let per_line = (width / px(4.)).max(1.) as usize;
    if text_.lines().map(|l| l.len() / per_line + 1).sum::<usize>() <= FOLD_ABOVE {
        return false;
    }
    let run = TextRun {
        len: text_.len(),
        font: window.text_style().font(),
        color: color::text(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    match window.text_system().shape_text(text_.to_string().into(), text::BODY, &[run], Some(width), None) {
        Ok(lines) => lines.iter().map(|l| l.wrap_boundaries().len() + 1).sum::<usize>() > FOLD_ABOVE,
        Err(_) => text_.lines().count() > FOLD_ABOVE,
    }
}

/// A bubble's text: selectable (one selection can run on into the replies, and be quoted), with
/// find's matches highlighted (and the current one scrolled to when asked).
fn bubble_text(id: SharedString, body: String, marks: Option<BubbleMarks>) -> AnyElement {
    let text = SelectableText::new(ElementId::Name(id), body).in_paint_order();
    let Some(marks) = marks.filter(|m| !m.ranges.is_empty()) else { return text.into_any_element() };
    let style = |bg: Hsla| HighlightStyle { background_color: Some(bg), ..Default::default() };
    let highlights = marks
        .ranges
        .iter()
        .map(|r| (r.clone(), style(if marks.current.as_ref() == Some(r) { color::find_current() } else { color::find_match() })))
        .collect::<Vec<_>>();
    let styled = text.highlights(highlights);
    let (Some(current), Some((pending, on_reveal))) = (marks.current, marks.reveal) else { return styled.into_any_element() };
    // After the text is laid out: scroll to the current match's line.
    let layout = styled.layout().clone();
    let reveal = canvas(
        move |_, window, cx| {
            if !pending.get() {
                return;
            }
            if let Some(at) = layout.position_for_index(current.start) {
                pending.set(false);
                let line = layout.line_height();
                on_reveal(Bounds::new(at, size(px(1.), line)), window, cx);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0();
    div().relative().child(styled).child(reveal).into_any_element()
}

pub fn user_bubble(
    id: impl Into<SharedString>,
    text_: &str,
    attachments: &[PathBuf],
    pastes: Vec<Stateful<Div>>,
    fold: Option<UserFold>,
    marks: Option<BubbleMarks>,
) -> Div {
    bubble_with(id, text_, attachments, pastes, fold, marks, None, false).1
}

/// [`user_bubble`], with `quote` over it at its width: the bubble's width is measured as it's
/// laid out and the quote takes it (its text shortened to fit), so the two line up.
#[allow(clippy::too_many_arguments)]
fn bubble_with(
    id: impl Into<SharedString>,
    text_: &str,
    attachments: &[PathBuf],
    pastes: Vec<Stateful<Div>>,
    fold: Option<UserFold>,
    marks: Option<BubbleMarks>,
    quote: Option<Div>,
    picked: bool,
) -> (Option<Div>, Div) {
    let text_id: SharedString = format!("{}-text", id.into()).into();
    let quote_key = text_id.clone();
    let mut bubble = div()
        .min_w_0()
        .max_w(size::USER_BUBBLE_MAX_W)
        .flex()
        .flex_col()
        .gap_2()
        .px(BUBBLE_PAD_X)
        .py_2p5()
        .rounded(radius::CARD)
        .bg(if picked { color::menu_highlight() } else { color::surface_2() })
        .text_size(text::BODY)
        .line_height(relative(text::LEADING));
    if !attachments.is_empty() || !pastes.is_empty() {
        let files = attachments.iter().map(|p| attachment_chip(p).into_any_element());
        let chips = pastes.into_iter().map(IntoElement::into_any_element).chain(files);
        bubble = bubble.child(div().flex().flex_wrap().gap_1p5().children(chips));
    }
    if !text_.is_empty() {
        let body = text_.trim().to_string();
        bubble = match fold {
            None => bubble.child(bubble_text(text_id, body, marks)),
            Some((ix, open, on_toggle)) => {
                let line = text::BODY * text::LEADING;
                let body = bubble_text(text_id, body, marks);
                let text_el = if open {
                    div().child(body)
                } else {
                    // The first lines, fading out at the bottom.
                    let bg = color::surface_2();
                    div().relative().max_h(line * FOLD_SHOWN as f32).overflow_hidden().child(body).child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(line * 1.5)
                            .bg(linear_gradient(180., linear_color_stop(bg.opacity(0.), 0.), linear_color_stop(bg, 1.))),
                    )
                };
                let toggle = div()
                    .id(("user-fold", ix))
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(text::SM)
                    .text_color(color::text_3())
                    .cursor_pointer()
                    .hover(|s| s.text_color(color::text_2()))
                    .child(if open { "Show less" } else { "Show more" })
                    .child(Icon::new(if open { IconName::ChevronUp } else { IconName::ChevronDown }).size(size::ICON_SM))
                    .on_click(move |_, w, cx| on_toggle(ix, w, cx));
                bubble.child(div().flex().flex_col().gap_1().child(text_el).child(toggle))
            }
        };
    }
    // 82% of the column, right-aligned; the bubble fits its text within that and the cap. The
    // canvas keeps the room up to date for measuring folds.
    let room = canvas(
        |bounds, _, _| {
            // Read by the next render (asking for a frame here would ping-pong between bubbles).
            let width = bounds.size.width;
            if width > px(0.) {
                BUBBLE_ROOM.with(|r| r.set(width));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    let bubble = match quote {
        None => (None, bubble),
        Some(quote) => {
            let key = quote_key;
            let width = QUOTED_WIDTHS.with(|w| w.borrow().get(&key).copied());
            let measure = canvas(
                move |bounds, _, _| {
                    // Read by the next render, like the bubble's room above.
                    let width = bounds.size.width;
                    if width > px(0.) {
                        QUOTED_WIDTHS.with(|w| w.borrow_mut().insert(key.clone(), width));
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full();
            let quote = match width {
                Some(w) => div().flex_none().w(w).child(quote),
                None => div().max_w(size::USER_BUBBLE_MAX_W).child(quote),
            };
            let quote = div().flex().justify_end().child(div().w(relative(BUBBLE_SHARE)).flex().justify_end().child(quote));
            (Some(quote), bubble.relative().child(measure))
        }
    };
    (bubble.0, div().flex().justify_end().child(div().relative().w(relative(BUBBLE_SHARE)).flex().justify_end().child(room).child(bubble.1)))
}

pub fn attachment_chip(path: &Path) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .h(size::CHIP_H)
        .px_2()
        .rounded(radius::SM)
        .bg(color::pressed())
        .font_family(text::MONO_FONT)
        .text_size(text::XS)
        .text_color(color::text_2())
        .child(Icon::new(if path.is_dir() { IconName::Folder } else { IconName::File }).size(size::ICON_SM))
        .child(format::dir_name(path))
}

pub fn agent_message(id: impl Into<ElementId>, markdown: &str) -> Div {
    agent_message_streaming(id, markdown, false)
}

/// An agent reply; `fade`: it's streaming, so text it gains fades in (word by word).
pub fn agent_message_streaming(id: impl Into<ElementId>, markdown: &str, fade: bool) -> Div {
    let view = TextView::markdown(id, markdown.trim().to_string()).selectable(true).code_block_actions(code_block_header).image_source(reply_image_source);
    let view = if fade {
        view.motion(
            TextViewMotion::default()
                .with_stream_fade(std::time::Duration::from_millis(180))
                .with_stream_fade_stagger(std::time::Duration::from_millis(12)),
        )
    } else {
        view
    };
    div().text_size(text::BODY).line_height(relative(text::LEADING_PROSE)).text_color(color::text()).child(view)
}

/// How a code block's language is written (`typescript` → TypeScript, `rs` → Rust); a block
/// with none is "Plain text". Unknown ones keep what the fence says, with a capital first letter.
pub fn language_name(lang: &str) -> String {
    let known = match lang.trim().to_ascii_lowercase().as_str() {
        "" => "Plain text",
        "rust" | "rs" => "Rust",
        "typescript" | "ts" => "TypeScript",
        "tsx" => "TSX",
        "javascript" | "js" | "mjs" | "cjs" => "JavaScript",
        "jsx" => "JSX",
        "python" | "py" => "Python",
        "go" | "golang" => "Go",
        "c" => "C",
        "cpp" | "c++" | "cc" | "cxx" | "hpp" => "C++",
        "csharp" | "c#" | "cs" => "C#",
        "objective-c" | "objc" => "Objective-C",
        "java" => "Java",
        "kotlin" | "kt" => "Kotlin",
        "swift" => "Swift",
        "ruby" | "rb" => "Ruby",
        "php" => "PHP",
        "lua" => "Lua",
        "zig" => "Zig",
        "elixir" | "ex" | "exs" => "Elixir",
        "haskell" | "hs" => "Haskell",
        "scala" => "Scala",
        "dart" => "Dart",
        "r" => "R",
        "bash" => "Bash",
        "sh" | "shell" => "Shell",
        "zsh" => "Zsh",
        "fish" => "Fish",
        "powershell" | "ps1" => "PowerShell",
        "console" | "terminal" => "Terminal",
        "html" => "HTML",
        "xml" => "XML",
        "svg" => "SVG",
        "css" => "CSS",
        "scss" => "SCSS",
        "json" => "JSON",
        "jsonc" => "JSONC",
        "json5" => "JSON5",
        "yaml" | "yml" => "YAML",
        "toml" => "TOML",
        "ini" => "INI",
        "sql" => "SQL",
        "graphql" | "gql" => "GraphQL",
        "markdown" | "md" => "Markdown",
        "diff" | "patch" => "Diff",
        "dockerfile" | "docker" => "Dockerfile",
        "makefile" | "make" => "Makefile",
        "nix" => "Nix",
        "proto" | "protobuf" => "Protocol Buffers",
        "text" | "txt" | "plaintext" | "plain" => "Plain text",
        _ => "",
    };
    if !known.is_empty() {
        return known.to_string();
    }
    let mut chars = lang.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A code block's top bar: its language on the left, a Copy icon on the right (a check for a
/// moment after a click), over a rule. Drawn by the text view above the code.
pub fn code_block_header(block: &gpui::base::text::CodeBlock, window: &mut Window, cx: &mut App) -> AnyElement {
    const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1500);
    let code = block.code();
    let lang = block.lang().unwrap_or_default();
    // One "copied" moment per block, known by its text.
    let key = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (lang.as_ref(), code.as_ref()).hash(&mut h);
        h.finish()
    };
    let copied_at = window.use_keyed_state(SharedString::from(format!("code-copied-{key}")), cx, |_, _| None::<std::time::Instant>);
    let copied = copied_at.read(cx).is_some_and(|at| at.elapsed() < COPIED_FOR);
    let copy = div()
        .id("copy")
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(radius::SM)
        .text_color(if copied { color::text() } else { color::text_2() })
        .cursor_pointer()
        .hover(|s| s.bg(color::hover()).text_color(color::text()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(Icon::new(if copied { Lucide::Check } else { Lucide::Copy }).size(size::ICON_SM))
        .when(!copied, |d| d.tip("Copy"))
        .on_click(move |_, window, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(code.trim_end_matches('\n').to_string()));
            copied_at.update(cx, |at, cx| {
                *at = Some(std::time::Instant::now());
                cx.notify();
            });
            // Back to the copy icon: the keyed state notifies the view it's shown in.
            let copied_at = copied_at.clone();
            window
                .spawn(cx, async move |cx| {
                    cx.background_executor().timer(COPIED_FOR).await;
                    copied_at.update(cx, |_, cx| cx.notify());
                })
                .detach();
        });
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(34.))
        .pl_4()
        .pr_1p5()
        .border_b_1()
        .border_color(color::code_border())
        .font_family(text::UI_FONT)
        .child(div().text_size(text::XS).text_color(color::text_3()).child(language_name(&lang)))
        .child(copy)
        .into_any_element()
}

/// Where an image in a reply loads from: a file on this Mac (an absolute path or `file://`) or
/// the web over https. Anything else (plain http, relative paths) isn't loaded and shows its
/// alt text.
pub fn reply_image_source(url: &SharedUri) -> ImageSource {
    let url = url.as_ref();
    let path = url.strip_prefix("file://").unwrap_or(url);
    if path.starts_with('/') {
        return ImageSource::Resource(Resource::Path(std::path::Path::new(path).into()));
    }
    if url.starts_with("https://") {
        return SharedUri::from(url.to_string()).into();
    }
    ImageSource::Resource(Resource::Path(std::path::Path::new("").into()))
}

/// An agent reply drawn from its own [`TextViewState`] (kept by the app, so find can read its
/// text and highlight it); `fade`: it's streaming. `on_reveal` scrolls the transcript to a
/// line the state was asked to reveal.
pub fn agent_reply(state: &Entity<TextViewState>, fade: bool, on_reveal: Option<RevealHandler>) -> Div {
    let mut view = TextView::new(state).selectable(true).code_block_actions(code_block_header).image_source(reply_image_source);
    if fade {
        view = view.motion(
            TextViewMotion::default()
                .with_stream_fade(std::time::Duration::from_millis(180))
                .with_stream_fade_stagger(std::time::Duration::from_millis(12)),
        );
    }
    if let Some(on_reveal) = on_reveal {
        view = view.on_reveal(move |bounds, window, cx| on_reveal(bounds, window, cx));
    }
    div().text_size(text::BODY).line_height(relative(text::LEADING_PROSE)).text_color(color::text()).child(view)
}

/// "Thinking…" while live, else "Thought for Ns"; expands to the text. `spin`: a live thought
/// shows a spinner in its icon's place, unless it's in a section, whose header has the spinner.
pub fn thought_row(ix: usize, text_: &str, live: bool, spin: bool, secs: Option<u64>, open: bool, on_toggle: ToggleHandler) -> Div {
    let label = if live {
        "Thinking…".to_string()
    } else {
        match secs {
            Some(0) | None => "Thought briefly".to_string(),
            Some(1) => "Thought for 1s".to_string(),
            Some(n) => format!("Thought for {n}s"),
        }
    };
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .id(("thought", ix))
                .flex()
                .items_center()
                .gap_1p5()
                .h(size::ROW_H)
                .px_2()
                .rounded(radius::LG)
                .text_size(text::SM)
                .text_color(color::text_3())
                .cursor_pointer()
                .hover(|s| s.text_color(color::text_2()).bg(color::surface()))
                .map(|d| {
                    if live && spin {
                        d.child(Spinner::new(size::SPINNER_MD))
                    } else {
                        d.child(Icon::new(Lucide::Brain).size(size::ICON))
                    }
                })
                .child(label)
                .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(size::ICON_SM))
                .on_click(move |_, w, cx| on_toggle(ix, w, cx)),
        )
        .when(open, |d| {
            d.child(
                div()
                    .ml(px(15.))
                    .mt_1()
                    .mb_1()
                    .pl_3()
                    .border_l_1()
                    .border_color(color::border_strong())
                    .text_size(text::SM)
                    .line_height(relative(text::LEADING))
                    .text_color(color::text_3())
                    .child(text_.trim().to_string()),
            )
        })
}

fn tool_icon(kind: &str) -> Icon {
    match kind {
        "execute" => Icon::new(Lucide::Terminal),
        "read" => Icon::new(IconName::FileText),
        "edit" | "delete" | "move" => Icon::new(Lucide::Pencil),
        "search" => Icon::new(IconName::Search),
        "fetch" => Icon::new(IconName::Globe),
        "think" => Icon::new(Lucide::Brain),
        _ => Icon::new(Lucide::Wrench),
    }
}

/// Compact tool-call row (icon, name, detail, status); expands to its output.
pub fn tool_row(ix: usize, call: &ToolCallInfo, open: bool, on_toggle: ToggleHandler) -> Div {
    let title = if call.title.is_empty() { call.id.clone() } else { call.title.clone() };
    let (name, detail) = format::tool_parts(&title);
    let has_body = !call.output.trim().is_empty() || !call.locations.is_empty();
    let status: AnyElement = match call.status {
        // Waiting for the guardrail (fail closed): paused, not failed.
        _ if call.held.is_some() => div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(text::XS)
            .text_color(color::yellow())
            .child("Paused")
            .child(Icon::new(Lucide::CirclePause).size(size::ICON_SM))
            .into_any_element(),
        // Stopped by the tool pipeline: a calm shield, not an error.
        _ if call.blocked.is_some() => div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(text::XS)
            .text_color(color::yellow())
            .child("Blocked")
            .child(Icon::new(Lucide::ShieldAlert).size(size::ICON_SM))
            .into_any_element(),
        ToolStatus::InProgress => Spinner::new(size::SPINNER_SM).into_any_element(),
        ToolStatus::Pending => status_dot(color::text_3()).into_any_element(),
        ToolStatus::Completed => status_dot(color::green()).into_any_element(),
        ToolStatus::Failed => div()
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(text::XS)
            .text_color(color::red())
            .child("Failed")
            .child(status_dot(color::red()))
            .into_any_element(),
    };

    let header = div()
        .id(("tool", ix))
        .flex()
        .items_center()
        .gap_2()
        .h(size::ROW_H)
        .px_2()
        .rounded(radius::LG)
        .when(has_body, |d| d.cursor_pointer().hover(|s| s.bg(color::surface())))
        .child(tool_icon(&call.kind).size(size::ICON).text_color(color::text_3()))
        // The name gives way only after the detail has; the status and chevron never do.
        .child(div().flex_shrink(1.).min_w_0().truncate().text_size(text::SM).font_weight(FontWeight::MEDIUM).text_color(color::text_2()).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(text::MONO_FONT)
                .text_size(text::CODE)
                .text_color(color::text_3())
                .child(detail),
        )
        .child(div().flex_none().child(status))
        .when(has_body, |d| {
            d.child(
                Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                    .size(size::ICON_SM)
                    .text_color(color::text_3())
                    .flex_none(),
            )
            .on_click(move |_, w, cx| on_toggle(ix, w, cx))
        });

    let body = open.then(|| {
        let lines: Vec<&str> = call.output.lines().collect();
        let shown = lines.iter().take(TOOL_MAX_LINES).copied().collect::<Vec<_>>().join("\n");
        let more = lines.len().saturating_sub(TOOL_MAX_LINES);
        div()
            .ml(px(30.))
            .mt_1()
            .mb_1()
            .p_3()
            .rounded(radius::LG)
            .bg(color::bg_sidebar())
            .border_1()
            .border_color(color::border())
            .font_family(text::MONO_FONT)
            .text_size(text::CODE)
            .line_height(relative(text::LEADING))
            .text_color(color::text_2())
            .flex()
            .flex_col()
            .gap_1()
            .when(!call.locations.is_empty(), |d| d.child(div().text_color(color::text_3()).child(call.locations.join("\n"))))
            .when(!shown.is_empty(), |d| d.child(shown))
            .when(more > 0, |d| d.child(div().text_color(color::text_3()).child(format!("… {more} more lines"))))
    });

    // Why it waits or was stopped, without opening the row.
    let reason = match (&call.held, &call.blocked) {
        (Some(r), _) => Some(format!("Waiting for the guardrail: {r}")),
        (None, Some(r)) => Some(r.clone()),
        (None, None) => None,
    };
    let reason = reason.map(|r| div().ml(px(30.)).mb_1().text_size(text::SM).text_color(color::text_2()).line_clamp(2).child(r));
    div().flex().flex_col().child(header).children(reason).children(body)
}

/// Pending permission request (Allow/Reject buttons), or a one-line record once answered.
pub fn permission_card(request: &PermissionRequest, resolved: Option<&PermissionDecision>, on_answer: AnswerHandler) -> Div {
    let title = request.tool_call.title.clone().unwrap_or_else(|| request.tool_call.id.clone());
    let (name, detail) = format::tool_parts(&title);
    if let Some(decision) = resolved {
        let (line, allowed) = format::permission_answer(request, decision);
        let icon = if allowed { IconName::Check } else { IconName::Close };
        return div()
            .flex()
            .items_center()
            .gap_2()
            .h(size::ROW_H)
            .px_2()
            .text_size(text::SM)
            .text_color(color::text_3())
            .child(Icon::new(icon).size(size::ICON))
            .child(div().min_w_0().truncate().child(line));
    }

    let mut buttons = div().flex().gap_2();
    for (n, opt) in request.options.iter().enumerate() {
        let (rid, oid, answer) = (request.request_id, opt.id.clone(), on_answer.clone());
        buttons = buttons.child(
            pill_button(SharedString::from(format!("perm-{rid}-{n}")), opt.name.clone(), opt.kind.is_allow())
                .on_click(move |_, w, cx| answer(rid, PermissionDecision::Selected(oid.clone()), w, cx)),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded(radius::XXL)
        .bg(color::surface())
        .border_1()
        .border_color(color::yellow_border())
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::SM)
                .text_color(color::yellow())
                .child(if request.reason.is_some() {
                    Icon::new(Lucide::ShieldAlert).size(size::ICON)
                } else {
                    Icon::new(IconName::TriangleAlert).size(size::ICON)
                })
                .child(format::permission_heading(request)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .child(div().flex_shrink(1.).min_w_0().truncate().text_size(text::MD).font_weight(FontWeight::MEDIUM).child(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(text::MONO_FONT)
                        .text_size(text::CODE)
                        .text_color(color::text_2())
                        .child(detail),
                ),
        )
        .when_some(request.reason.clone(), |d, reason| {
            d.child(div().text_size(text::SM).text_color(color::text_2()).child(reason))
        })
        .child(buttons)
}

/// A plan step's icon, its colour and the text's colour, by its status: done (a tick, the text
/// dimmed), being done (an arrow) or to do (a dash).
pub fn plan_step_style(status: &str) -> (Icon, Hsla, Hsla) {
    match status {
        "completed" => (Icon::new(IconName::Check), color::green(), color::text_3()),
        "in_progress" => (Icon::new(IconName::ArrowRight), color::accent_hover(), color::text()),
        _ => (Icon::new(IconName::Dash), color::text_3(), color::text_2()),
    }
}

pub fn plan_card(entries: &[PlanEntry]) -> Div {
    let mut card = div()
        .flex()
        .flex_col()
        .gap_1p5()
        .p_4()
        .rounded(radius::XXL)
        .bg(color::surface())
        .border_1()
        .border_color(color::border())
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_size(text::SM)
                .text_color(color::text_2())
                .child(Icon::new(Lucide::ListChecks).size(size::ICON))
                .child("Plan"),
        );
    for e in entries {
        let (icon, icon_color, text_color) = plan_step_style(&e.status);
        card = card.child(
            div()
                .flex()
                .items_start()
                .gap_2()
                .text_size(text::MD)
                .child(icon.size(size::ICON).text_color(icon_color).mt(px(2.)))
                .child(div().flex_1().text_color(text_color).child(e.content.clone())),
        );
    }
    card
}

pub fn error_card(message: &str) -> Div {
    error_card_with(message, None)
}

/// [`error_card`], with a Continue button when `on_continue` is given (the turn's last error).
pub fn error_card_with(message: &str, on_continue: Option<ContinueHandler>) -> Div {
    div()
        .flex()
        .items_start()
        .gap_2p5()
        .p_3()
        .rounded(radius::XL)
        .bg(color::red_bg())
        .border_1()
        .border_color(color::red_border())
        .child(Icon::new(IconName::CircleAlert).size(size::ICON_MD).text_color(color::red()).mt(px(1.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(text::SM)
                .line_height(relative(text::LEADING))
                .text_color(color::text())
                .child(format::clean_error(message)),
        )
        .when_some(on_continue, |d, f| {
            d.child(pill_button("error-continue", "Continue", false).tip("Send \u{201c}Continue\u{201d} to pick up where it stopped").on_click(move |_, w, cx| f(w, cx)))
        })
}

/// Sends "Continue" after a failed turn.
pub type ContinueHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub use space_core::format::retry_label;

/// The working row while a request waits: its label, and the last error on hover.
pub fn retry_row(retry: &RetryState) -> Stateful<Div> {
    working_row(&retry_label(retry)).id("retry-row").tip(format::clean_error(&retry.reason))
}

/// Centered hairline divider with a note (stopped turn, new session, …).
pub fn turn_divider(reason: &str) -> Div {
    let note = format::divider_note(reason);
    div()
        .flex()
        .items_center()
        .gap_3()
        .text_size(text::XS)
        .text_color(color::text_3())
        .child(div().flex_1().h(px(1.)).bg(color::border()))
        .child(note)
        .child(div().flex_1().h(px(1.)).bg(color::border()))
}

/// Spinner + label at the end of a transcript while the agent works.
/// Laid out exactly like a live [`thought_row`] (height, padding, spinner, gap, text), so
/// "Working…" turning into "Thinking…" moves nothing.
pub fn working_row(label: &str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .h(size::ROW_H)
        .px_2()
        .text_size(text::SM)
        .text_color(color::text_3())
        .child(Spinner::new(size::SPINNER_MD))
        .child(label.to_string())
}

/// Everything [`transcript_items`] needs besides the session state.
pub struct TranscriptView<'a> {
    pub state: &'a SessionState,
    /// Unique per thread (element ids of markdown views).
    pub key: u64,
    pub expanded: &'a HashSet<usize>,
    pub thought_secs: &'a HashMap<usize, u64>,
    /// A message waiting for the session to start (its text, files and pictures).
    /// A message waiting for the session: its text and what goes with it.
    pub queued: Option<(&'a str, UserExtras<'a>)>,
    pub on_toggle: ToggleHandler,
    pub on_answer: AnswerHandler,
    /// A message's picture was clicked.
    pub on_open_image: Option<OpenPicsHandler>,
    /// Opens a sent message's pasted text.
    pub on_open_text: Option<OpenTextHandler>,
    /// For the rows under messages: now (Unix ms), the row showing "Copied", the row whose
    /// usage panel is open, and what their buttons do.
    pub now_ms: u64,
    pub copied: Option<&'a str>,
    pub usage_open: Option<&'a str>,
    pub actions: ActionHandlers,
    /// Work sections opened or folded by hand, and what does it.
    pub sections: &'a SectionOverrides,
    pub on_toggle_section: SectionToggleHandler,
    /// The streaming reply: its index and how many bytes of it to show (the rest is still to
    /// be revealed); it fades in as it grows.
    pub streaming: Option<(usize, usize)>,
    /// The replies' text views, by item index (a reply without one renders on its own).
    pub replies: &'a HashMap<usize, Entity<TextViewState>>,
    /// Find's matches while the find bar is open.
    pub find: Option<FindMarks<'a>>,
    /// Scrolls the transcript (to show a match).
    pub on_reveal: Option<RevealHandler>,
    /// Continue after a failed turn (on its last error card), when no turn runs.
    pub on_continue: Option<ContinueHandler>,
    /// Going back to an earlier message.
    pub rewind: RewindMarks<'a>,
}

/// Going back to one of your messages: which can be edited and rewound to, the one being edited
/// (its field in the bubble's place) and the one picked from the keyboard. What comes after
/// either is dimmed: it's what would go.
#[derive(Default)]
pub struct RewindMarks<'a> {
    /// Transcript indices of your messages that can be gone back to.
    pub can: HashSet<usize>,
    pub editing: Option<(usize, &'a Entity<TextareaState>)>,
    pub picked: Option<usize>,
}

/// The transcript's elements, spaced, with a trailing working row while a turn runs. Each
/// message of yours, and each agent turn (from after your message to its end), is one hover
/// area with its row of actions under it. Each run of work between two pieces of text is one
/// section, open or folded (see [`super::turns`]).
///
/// Every element is laid out; a long transcript should go in a `list()` instead, one
/// [`transcript_block`] per [`Block`] of [`transcript_blocks`], so only the shown ones are.
pub fn transcript_items(view: TranscriptView<'_>, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    walk(&view, 0, Entry::default(), None, Some((window, cx))).into_iter().filter_map(|(_, el)| el).collect()
}

/// What one element of the transcript is: a message of yours, an agent turn (with its row of
/// actions), the message waiting for the agent and its "Starting agent…" row, or the working
/// row at the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    User,
    Turn,
    Queued,
    Starting,
    Working,
}

/// One element of the transcript, without building it: its kind, the items it's laid out from
/// (and from where its spacing follows), so a list can build only those on screen
/// ([`transcript_block`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    /// The items it's laid out from (empty for the trailing rows).
    pub items: Range<usize>,
    /// What the layout knew when it got to `items.start` (spacing after what came before).
    entry: Entry,
    /// Which of the elements laid out from `items.start` it is (the queued message's row
    /// follows the message from the same place).
    nth: usize,
}

/// The layout's state between elements: what came before (for spacing) and when the turn
/// started (for how long it took).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Entry {
    prev: Option<Prev>,
    after_row: bool,
    turn_started: Option<u64>,
}

/// The element before, for spacing: an item, or a section's row (spaced like a thought).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prev {
    Item(usize),
    Section,
}

/// The transcript's elements as [`Block`]s, in order, building none of them.
pub fn transcript_blocks(view: &TranscriptView<'_>) -> Vec<Block> {
    walk(view, 0, Entry::default(), None, None).into_iter().map(|(b, _)| b).collect()
}

/// The element of `block` (one of [`transcript_blocks`] for the same view).
pub fn transcript_block(view: &TranscriptView<'_>, block: &Block, window: &mut Window, cx: &mut App) -> AnyElement {
    walk(view, block.items.start, block.entry, Some(block.nth + 1), Some((window, cx)))
        .into_iter()
        .nth(block.nth)
        .and_then(|(_, el)| el)
        .unwrap_or_else(|| div().into_any_element())
}

/// Lay out the transcript from item `start` (the layout's state there being `entry`): its
/// blocks, and with `build` their elements. Stops after `limit` blocks.
fn walk(view: &TranscriptView<'_>, start: usize, entry: Entry, limit: Option<usize>, mut build: Option<(&mut Window, &mut App)>) -> Vec<(Block, Option<AnyElement>)> {
    let TranscriptView {
        state,
        key,
        expanded,
        thought_secs,
        queued,
        on_toggle,
        on_answer,
        on_open_image,
        on_open_text,
        now_ms,
        copied,
        usage_open,
        actions,
        sections: section_overrides,
        on_toggle_section,
        streaming,
        replies,
        find,
        on_reveal,
        on_continue,
        rewind,
    } = view;
    let (key, now_ms, streaming) = (*key, *now_ms, *streaming);
    // What comes after the message being edited or picked: dimmed (it's what would go).
    let dim_after = rewind.editing.map(|(ix, _)| ix).or(rewind.picked);
    let dimmed = |ix: usize| dim_after.is_some_and(|at| ix > at);
    const DIM: f32 = 0.35;
    // Only the last error, at the end of the transcript, offers to continue.
    let continue_at = on_continue.as_ref().and(state.items.iter().rposition(|i| !matches!(i, TranscriptItem::TurnEnd { .. }))).filter(|&ix| matches!(state.items[ix], TranscriptItem::Error(_)));
    let items = &state.items;
    let sections: HashMap<usize, WorkSection> = work_sections(items, state.running).into_iter().map(|s| (s.start, s)).collect();
    // The section being laid out, whether it's open, and its items' elements while it is.
    let mut section: Option<(WorkSection, bool)> = None;
    let mut section_items: Vec<AnyElement> = Vec::new();
    // An open section's items, under its row, along a line from its icon.
    let section_body = |children: Vec<AnyElement>| div().ml(px(14.)).pl_3().border_l_1().border_color(color::border()).flex().flex_col().children(children).into_any_element();
    // Stands for a section's row when spacing what follows it (spaced like a thought row).
    let summary_marker = TranscriptItem::Thought(String::new());
    // One-line rows, spaced tightly among themselves: tool calls, thoughts, and a permission
    // once answered (its card shrinks to a line like a tool row's).
    let compact = |i: &TranscriptItem| {
        matches!(i, TranscriptItem::Tool(_) | TranscriptItem::Thought(_) | TranscriptItem::Permission { resolved: Some(_), .. })
    };
    let row = |id: String, group: &SharedString, copy: Option<&str>, at_ms: Option<u64>, took_ms: Option<u64>, usage: Option<&TurnUsage>, end: bool, rewind_ix: Option<usize>| {
        message_actions(
            MessageActions {
                copied: *copied == Some(id.as_str()),
                usage_open: *usage_open == Some(id.as_str()),
                id: id.into(),
                group: group.clone(),
                copy_text: copy.map(str::trim).filter(|t| !t.is_empty()).map(|t| SharedString::from(t.to_string())),
                at_ms,
                took_ms,
                now_ms,
                usage: usage.cloned(),
                end,
                shown: rewind_ix.is_some_and(|ix| rewind.picked == Some(ix)),
                rewind: rewind_ix.filter(|ix| rewind.can.contains(ix)),
            },
            actions,
        )
    };
    let prev_item = |p: Option<Prev>| -> Option<&TranscriptItem> {
        match p? {
            Prev::Item(ix) => items.get(ix),
            Prev::Section => Some(&summary_marker),
        }
    };
    let gap_before = |prev: Option<&TranscriptItem>, after_row: bool, item: &TranscriptItem| match prev {
        None => px(0.),
        _ if after_row => px(6.),
        Some(p) if compact(p) && compact(item) => GAP_TIGHT,
        _ => GAP,
    };

    let mut out: Vec<(Block, Option<AnyElement>)> = Vec::new();
    // The agent turn being laid out: its elements (while building), whether it has any, and its
    // last reply's text.
    let mut turn: Vec<AnyElement> = Vec::new();
    let mut turn_any = false;
    let mut reply: Option<&str> = None;
    let mut prev = entry.prev;
    let mut after_row = entry.after_row;
    let mut turn_started = entry.turn_started;
    // Where the next block starts, and the layout's state there.
    let mut block_start = start;
    let mut block_entry = entry;
    let mut nth = 0;
    let done = |out: &Vec<(Block, Option<AnyElement>)>| limit.is_some_and(|n| out.len() >= n);
    macro_rules! emit {
        ($kind:expr, $end:expr, $el:expr) => {{
            let el = if build.is_some() { Some($el) } else { None };
            out.push((Block { kind: $kind, items: block_start..$end, entry: block_entry, nth }, el));
            if done(&out) {
                return out;
            }
        }};
    }
    macro_rules! next_block_at {
        ($at:expr) => {{
            if $at == block_start {
                nth += 1;
            } else {
                block_start = $at;
                block_entry = Entry { prev, after_row, turn_started };
                nth = 0;
            }
        }};
    }

    for ix in start..items.len() {
        let item = &items[ix];
        // Past the section being laid out: its open items go under its row.
        if let Some((s, open)) = section
            && ix >= s.end
        {
            if open && build.is_some() {
                turn.push(section_body(std::mem::take(&mut section_items)));
            }
            section = None;
        }
        // Text with nothing in it shows nothing (and doesn't split a section).
        if is_blank_reply(item) {
            continue;
        }
        // A section of one row has no header: the row stands in its place.
        if let Some(s) = sections.get(&ix).copied().filter(|s| s.single(items).is_none()) {
            let open = s.open(section_overrides);
            if let Some((window, cx)) = build.as_mut() {
                let el = section_row(s, items, open, window, cx, on_toggle_section.clone());
                turn.push(div().mt(gap_before(prev_item(prev), after_row, &summary_marker)).child(el).when(dimmed(ix), |d| d.opacity(DIM)).into_any_element());
            }
            turn_any = true;
            section = Some((s, open));
            (prev, after_row) = (Some(Prev::Section), false);
        }
        let in_section = section.map(|(_, open)| open);
        if in_section == Some(false) {
            continue;
        }
        let gap = gap_before(prev_item(prev), after_row, item);
        let last = ix + 1 == items.len();
        match item {
            TranscriptItem::User { text, quote, attachments, images, texts, at_ms, .. } => {
                // An unfinished turn before it (no end): as it is, without a row.
                if turn_any {
                    emit!(BlockKind::Turn, ix, div().flex().flex_col().children(std::mem::take(&mut turn)).into_any_element());
                    turn_any = false;
                    next_block_at!(ix);
                }
                let el = build.as_mut().map(|(window, _)| {
                    let group = SharedString::from(format!("user-{key}-{ix}"));
                    let fold = is_long_message(text, window).then(|| (ix, expanded.contains(&ix), on_toggle.clone()));
                    let marks = find.as_ref().and_then(|f| {
                        let ranges = f.user.get(&ix)?.clone();
                        let current = f.current.as_ref().filter(|(at, _)| *at == ix).map(|(_, r)| r.clone());
                        let reveal = current.is_some().then(|| on_reveal.clone()).flatten().map(|h| (f.reveal.clone(), h));
                        Some(BubbleMarks { ranges, current, reveal })
                    });
                    let extras = UserExtras {
                        attachments,
                        pics: images.iter().map(Pic::file).collect(),
                        on_open: on_open_image.clone(),
                        texts,
                        on_open_text: on_open_text.clone(),
                        quote: quote.as_deref(),
                        picked: rewind.picked == Some(ix),
                        ..Default::default()
                    };
                    let el = match rewind.editing.filter(|(at, _)| *at == ix) {
                        Some((_, input)) => div().mt(gap).child(editing_message(format!("pics-{key}-{ix}"), input, extras)),
                        None => {
                            let message = user_message(format!("pics-{key}-{ix}"), text, extras, fold, marks);
                            div()
                                .group(group.clone())
                                .mt(gap)
                                .child(message)
                                .child(row(format!("user-{key}-{ix}"), &group, Some(text), *at_ms, None, None, true, Some(ix)))
                        }
                    };
                    el.when(dimmed(ix), |d| d.opacity(DIM)).into_any_element()
                });
                emit!(BlockKind::User, ix + 1, el.expect("built"));
                (prev, after_row, reply, turn_started) = (Some(Prev::Item(ix)), true, None, *at_ms);
                next_block_at!(ix + 1);
                continue;
            }
            TranscriptItem::TurnEnd { reason, at_ms, usage } => {
                let divider = !matches!(reason.as_str(), "end_turn" | "error");
                if divider {
                    if build.is_some() {
                        turn.push(div().mt(gap).child(turn_divider(reason)).when(dimmed(ix), |d| d.opacity(DIM)).into_any_element());
                    }
                    turn_any = true;
                }
                let has_row = reply.is_some() || at_ms.is_some() || usage.is_some();
                let took = turn_started.zip(*at_ms).map(|(s, e)| e.saturating_sub(s));
                if turn_any {
                    let group = SharedString::from(format!("turn-{key}-{ix}"));
                    emit!(
                        BlockKind::Turn,
                        ix + 1,
                        div()
                            .group(group.clone())
                            .flex()
                            .flex_col()
                            .children(std::mem::take(&mut turn))
                            .when(has_row, |d| {
                                d.child(row(format!("turn-{key}-{ix}"), &group, reply, *at_ms, took, usage.as_ref(), false, None).when(dimmed(ix), |r| r.opacity(DIM)))
                            })
                            .into_any_element()
                    );
                    turn_any = false;
                }
                after_row = has_row || (after_row && !divider);
                prev = Some(Prev::Item(ix));
                reply = None;
                next_block_at!(ix + 1);
                continue;
            }
            TranscriptItem::Agent(md) => {
                reply = Some(md);
            }
            _ => {}
        }
        if let Some((_, cx)) = build.as_mut() {
            let el = match item {
                TranscriptItem::Agent(md) => {
                    let id = SharedString::from(format!("md-{key}-{ix}"));
                    let live = streaming.is_some_and(|(at, _)| at == ix);
                    match (replies.get(&ix), streaming) {
                        (Some(state), _) => agent_reply(state, live && !cx.reduce_motion(), on_reveal.clone()),
                        (None, Some((at, shown))) if at == ix => agent_message_streaming(id, &md[..shown.min(md.len())], !cx.reduce_motion()),
                        _ => agent_message(id, md),
                    }
                }
                TranscriptItem::Thought(t) => thought_row(
                    ix,
                    t,
                    last && state.running,
                    in_section.is_none(),
                    thought_secs.get(&ix).copied(),
                    expanded.contains(&ix),
                    on_toggle.clone(),
                ),
                TranscriptItem::Tool(call) => tool_row(ix, call, expanded.contains(&ix), on_toggle.clone()),
                TranscriptItem::Permission { request, resolved } => permission_card(request, resolved.as_ref(), on_answer.clone()),
                TranscriptItem::Plan(entries) => plan_card(entries),
                TranscriptItem::Error(msg) => error_card_with(msg, if continue_at == Some(ix) { on_continue.clone() } else { None }),
                TranscriptItem::User { .. } | TranscriptItem::TurnEnd { .. } => unreachable!("handled above"),
            };
            let el = div().mt(gap).child(el).when(dimmed(ix), |d| d.opacity(DIM)).into_any_element();
            if in_section == Some(true) { section_items.push(el) } else { turn.push(el) }
        }
        turn_any = true;
        (prev, after_row) = (Some(Prev::Item(ix)), false);
    }
    if section.is_some_and(|(_, open)| open) && build.is_some() {
        turn.push(section_body(std::mem::take(&mut section_items)));
    }
    // The running turn: no row until it ends.
    if turn_any {
        emit!(BlockKind::Turn, items.len(), div().flex().flex_col().children(std::mem::take(&mut turn)).into_any_element());
        next_block_at!(items.len());
    }
    if let Some((text_, extras)) = queued {
        let extras = extras.clone();
        emit!(BlockKind::Queued, items.len(), div().mt(GAP).child(user_message(format!("pics-{key}-queued"), text_, extras, None, None)).into_any_element());
        next_block_at!(items.len());
        emit!(BlockKind::Starting, items.len(), div().mt(GAP).child(working_row("Starting agent…")).into_any_element());
    } else if space_core::sections::shows_working_row(state, sections.values()) {
        // Spaced as a thought in its place would be.
        let gap = match prev_item(prev) {
            None => px(0.),
            _ if after_row => px(6.),
            Some(p) if compact(p) => GAP_TIGHT,
            _ => GAP,
        };
        let row = match &state.retry {
            Some(retry) => retry_row(retry).into_any_element(),
            None => working_row("Working…").into_any_element(),
        };
        emit!(BlockKind::Working, items.len(), div().mt(gap).child(row).when(dim_after.is_some(), |d| d.opacity(DIM)).into_any_element());
    }
    out
}

/// Fixture data shared by previews (and scenarios' expectations).
#[cfg(feature = "dev")]
pub mod fixtures {
    use space_core::{PermissionKind, PermissionOption, ToolCallPatch};

    use super::*;

    pub const LONG_MESSAGE: &str = "Here's the plan for the release, step by step:\n\n\
1. Bump the version in Cargo.toml.\n2. Write the release notes.\n3. Build the release app and check every plugin starts.\n\
4. Tag the commit.\n5. Upload the zip to a GitHub release.\n6. Update the cask in the tap.\n7. Install it on the other Mac.\n\
8. Check the update command works.\n9. Check Spotlight finds it.\n10. Tell the team.\n\
11. Watch the crash reports for a day.\n12. Answer questions in the channel.\n13. Note what went wrong.\n\
14. Fix the release script where it was slow.\n15. Plan the next release.\n\n\
Before any of that, make sure the tests pass and lint is clean, and that the terminal plugin is in the bundle.";

    pub const MARKDOWN: &str = "Plugin discovery scans three roots in order: the bundled `plugins/` directory, \
`~/.space/plugins` and the project's `.space/plugins`. Later roots win on duplicate ids.\n\n\
**What happens on start**\n\n\
- The manifest's `run.command` is resolved on `PATH` and spawned with piped stdio.\n\
- The harness performs the ACP `initialize` handshake.\n\
- stderr lines are kept in a ring buffer for error messages.\n\n\
```rust\nlet agent = host.start_agent(\"claude-agent\").await?;\nlet session = agent.new_session(dir).await?;\n```\n\n\
Invalid manifests are reported, not fatal.";

    /// Every markdown element a reply can have, for styling them together.
    pub const MARKDOWN_ALL: &str = concat!(
        "# Heading 1\n\nA paragraph under it, then the smaller headings.\n\n",
        "## Heading 2\n\nA paragraph under heading 2.\n\n### Heading 3\n\n#### Heading 4\n\n##### Heading 5\n\n###### Heading 6\n\n",
        "Text with **bold**, *italic*, ***both***, ~~struck~~, `inline code`, a [link](https://example.com), ",
        "an autolink https://example.com and a **bold `code` span**.\nA second line of the same paragraph (soft break).\n\n",
        "- A bullet\n- Another, with a nested list:\n  - nested bullet\n  - another nested\n    - third level\n- Back out\n\n",
        "1. First\n2. Second\n   1. Nested number\n   2. Nested again\n3. Third\n\n",
        "- [x] A done task\n- [ ] An open task\n\n",
        "1. A list item with two paragraphs.\n\n   Its second paragraph.\n\n   > A quote inside the item.\n2. The next item\n\n",
        "> A quote with **bold** and `code`.\n>\n> > A nested quote.\n\n",
        "| Left | Center | Right |\n|:---|:---:|---:|\n| `cell` | text | 1,234 |\n| a longer cell that wraps onto more lines | **bold** | 5 |\n\n",
        "---\n\nAfter a rule. A footnote reference[^1].\n\n",
        "Inline HTML: press <kbd>Ctrl</kbd>+<kbd>C</kbd>, H<sub>2</sub>O, x<sup>2</sup>, <mark>marked</mark> and <u>underlined</u>.\n\n",
        "<details>\n<summary>Click to expand</summary>\n\nHidden content inside a details block.\n\n</details>\n\n",
        "An image from this Mac and one from the web:\n\n![Space's icon](",
        env!("CARGO_MANIFEST_DIR"),
        "/../space-app/resources/AppIcon.png)\n\n",
        "![The Rust logo](https://www.rust-lang.org/logos/rust-logo-512x512.png)\n\n",
        "![A missing image](https://example.invalid/missing.png)\n\n",
        "```rust\nfn main() {}\n```\n\n[^1]: The footnote's text.\n",
    );

    pub const CODE_BLOCKS: &str = "Here are three:\n\n\
```rust\nfn main() {\n    // Greet the world.\n    println!(\"Hello, world! {}\", 42);\n}\n```\n\n\
```typescript\nconst greet = (name: string): string => `Hello, ${name}!`;\nconsole.log(greet(\"world\"));\n```\n\n\
```python\ndef main() -> None:\n    print(\"Hello, world!\")\n\nif __name__ == \"__main__\":\n    main()\n```\n\n\
```\nno language: plain text\n```\n\n\
Long lines wrap only at spaces, and wrapped rows hang past their line:\n\n\
```bash\ncargo clippy -p space-app --no-default-features --all-targets -- -D warnings && ls crates/space-ui/src/components/transcript.rs vendor/gpui-base/src/text/inline_flow.rs plugins/terminal/src/main.rs\n```\n\n\
```rust\nfn main() {\n    if let Some(session) = host.sessions().find(|s| s.id() == wanted && s.agent().can_steer() && !s.is_closed()) {\n        session.steer(\"queued-1\".into(), text, attachments, images).await?;\n    }\n}\n```";

    pub fn tool(status: ToolStatus, output: &str) -> ToolCallInfo {
        ToolCallInfo {
            id: "t1".into(),
            title: "bash: cargo test --workspace".into(),
            kind: "execute".into(),
            status,
            output: output.into(),
            locations: vec![],
            blocked: None,
            held: None,
            subagent: false,
        }
    }

    /// A call the guardrail stopped.
    pub fn blocked_tool() -> ToolCallInfo {
        ToolCallInfo {
            id: "t2".into(),
            title: "bash: rm -rf ~/Library/Caches/space-old".into(),
            kind: "execute".into(),
            status: ToolStatus::Failed,
            output: "Blocked by guardrail: it changes files outside the project folder.".into(),
            locations: vec![],
            blocked: Some("Blocked by guardrail: it changes files outside the project folder.".into()),
            held: None,
            subagent: false,
        }
    }

    /// A call held while the guardrail can't be used.
    pub fn held_tool() -> ToolCallInfo {
        ToolCallInfo {
            id: "t3".into(),
            title: "bash: cargo build --release".into(),
            kind: "execute".into(),
            status: ToolStatus::Pending,
            output: String::new(),
            locations: vec![],
            blocked: None,
            held: Some("The guard can't decide right now, so actions are paused.".into()),
            subagent: false,
        }
    }

    /// The pipeline asking the user, with the guardrail's reason.
    pub fn guardrail_ask() -> PermissionRequest {
        PermissionRequest {
            reason: Some(
                "The guardrail isn't sure about this call: it changes the system outside the project."
                    .into(),
            ),
            tool_call: space_core::ToolCallPatch {
                id: "t3".into(),
                title: Some("bash: brew upgrade node".into()),
                ..Default::default()
            },
            options: vec![
                PermissionOption { id: "allow".into(), name: "Allow once".into(), kind: PermissionKind::AllowOnce },
                PermissionOption { id: "reject".into(), name: "Reject".into(), kind: PermissionKind::RejectOnce },
            ],
            request_id: 2,
        }
    }

    pub fn permission() -> PermissionRequest {
        PermissionRequest {
            request_id: 1,
            tool_call: ToolCallPatch { id: "t2".into(), title: Some("bash: rm -rf target/debug/incremental".into()), ..Default::default() },
            options: vec![
                PermissionOption { id: "allow".into(), name: "Allow".into(), kind: PermissionKind::AllowOnce },
                PermissionOption { id: "reject".into(), name: "Reject".into(), kind: PermissionKind::RejectOnce },
            ],
            reason: None,
        }
    }

    pub const TEST_OUTPUT: &str = "running 6 tests\ntest configure_switches_model_and_thinking ... ok\n\
test crash_is_reported ... ok\ntest full_turn_streams_and_ends ... ok\ntest result: ok. 6 passed; 0 failed";
}

#[cfg(feature = "dev")]
pub fn previews() -> Vec<crate::preview::ComponentPreview> {
    use space_core::SessionEvent;
    use space_core::protocol::RetryKind;

    use crate::preview::{Area, ComponentPreview, Example};
    use fixtures::*;

    let w = size::CONTENT_MAX_W;
    let toggle: ToggleHandler = Rc::new(|_, _, _| {});
    let answer: AnswerHandler = Rc::new(|_, _, _, _| {});
    let t = toggle.clone();
    fn retry_state(kind: RetryKind) -> RetryState {
        RetryState { kind, attempt: 2, reason: "API Error: Connection dropped (ECONNRESET).".into() }
    }
    let ex = |name: &'static str, f: Rc<dyn Fn() -> Div>| Example::new(name, move |_, _| f().into_any_element()).width(w);

    // A turn laid out by transcript_items from session events; `open`: the user opened it.
    let turn = {
        let (toggle, answer) = (toggle.clone(), answer.clone());
        move |name: &'static str, events: Vec<SessionEvent>, open: bool, streaming: Option<(usize, usize)>| {
            let (toggle, answer) = (toggle.clone(), answer.clone());
            Example::new(name, move |window, cx| {
                let mut s = SessionState::new("preview");
                for e in &events {
                    s.apply(e);
                }
                // The work section starts after the message.
                let sections: SectionOverrides = if open { HashMap::from([(1, true)]) } else { HashMap::new() };
                let view = TranscriptView {
                    rewind: Default::default(),
                    state: &s,
                    key: 0,
                    expanded: &HashSet::new(),
                    thought_secs: &HashMap::from([(1, 3)]),
                    queued: None,
                    on_toggle: toggle.clone(),
                    on_answer: answer.clone(),
                    on_open_image: None,
                    on_open_text: None,
                    now_ms: 0,
                    copied: None,
                    usage_open: None,
                    actions: ActionHandlers::default(),
                    sections: &sections,
                    on_toggle_section: Rc::new(|_, _, _, _| {}),
                    streaming,
                    replies: &HashMap::new(),
                    find: None,
                    on_reveal: None,
                    on_continue: Some(Rc::new(|_, _| {})),
                };
                div().flex().flex_col().children(transcript_items(view, window, cx)).into_any_element()
            })
            .width(w)
        }
    };
    let work = |at: Option<u64>| {
        vec![
            SessionEvent::UserMessage { text: "Run the tests and fix what fails".into(), quote: None, attachments: vec![], images: vec![], texts: vec![], at_ms: at, id: None, steered: false },
            SessionEvent::TurnStarted,
            SessionEvent::AgentThought { text: "Run the suite first.".into() },
            SessionEvent::ToolCall(tool(ToolStatus::Completed, TEST_OUTPUT)),
            SessionEvent::AgentText { text: "All 6 tests pass. Now checking clippy…".into() },
        ]
    };
    let finished = |at: Option<u64>, reason: &str| {
        let mut events = work(at);
        events.push(SessionEvent::AgentText { text: "Clippy is clean too; nothing to fix.".into() });
        events.push(SessionEvent::TurnEnded { stop_reason: reason.into(), at_ms: at.map(|t| t + 123_000), usage: None });
        events
    };
    let full = turn("tool turn, working", work(None), false, None);
    let collapsed = turn("finished: work folded", finished(Some(1_000), "end_turn"), false, None);
    let expanded = turn("finished: opened", finished(Some(1_000), "end_turn"), true, None);
    let failed = turn("stopped: stays open", finished(Some(1_000), "cancelled"), false, None);
    let no_times = turn("finished, saved before times were kept", finished(None, "end_turn"), false, None);
    let streaming = turn("streaming: the reply's first part shown so far", work(None), false, Some((3, 14)));
    // An answered permission between tool calls: spaced like the rows around it.
    let answered = {
        let mut events = work(None);
        events.truncate(4);
        let ask = fixtures::guardrail_ask();
        let id = ask.request_id;
        events.push(SessionEvent::PermissionRequested(ask));
        events.push(SessionEvent::PermissionResolved { request_id: id, decision: PermissionDecision::Selected("allow".into()) });
        events.push(SessionEvent::ToolCall(tool(ToolStatus::Completed, TEST_OUTPUT)));
        turn("permission answered between tool calls", events, false, None)
    };

    // A live turn's first steps: one thought (its own row), then a call after it (a header).
    let thinking = {
        let mut events = work(None);
        events.truncate(3);
        turn("thinking: one thought, its own row", events, false, None)
    };
    let thought_then_call = {
        let mut events = work(None);
        events.truncate(3);
        events.push(SessionEvent::ToolCall(tool(ToolStatus::InProgress, "")));
        turn("a thought, then a call running: one header", events, false, None)
    };
    let (t1, t2, t3, t4, t5, t6, t7, t8, t9) =
        (t.clone(), t.clone(), t.clone(), t.clone(), t.clone(), t.clone(), t.clone(), t.clone(), t);
    let (a1, a2, a3) = (answer.clone(), answer.clone(), answer);
    let (t10, t11): (ToggleHandler, ToggleHandler) = (Rc::new(|_, _, _| {}), Rc::new(|_, _, _| {}));
    vec![
        ComponentPreview::new(Area::Transcript, "Messages", "User bubble and markdown reply.").stacked().examples([
            ex("user", Rc::new(|| user_bubble("pv-user", "Explain how plugin discovery works", &[], vec![], None, None))),
            ex(
                "user with attachments",
                Rc::new(|| user_bubble("pv-files", "Review these", &[PathBuf::from("Cargo.toml"), PathBuf::from("crates")], vec![], None, None)),
            ),
            ex(
                "user with images",
                Rc::new(|| {
                    let pics = vec![super::images::sample(1600, 900), super::images::sample(1024, 1024)];
                    user_message("preview-pics", "Why does the sidebar look like this?", UserExtras { pics, ..Default::default() }, None, None)
                }),
            ),
            ex(
                "user with a quote",
                Rc::new(|| {
                    let quote = "The guardrail asks when it isn't sure, so an unclear call still comes to you.";
                    user_message("preview-quote", "Why 80%? Can it be lower for read-only commands?", UserExtras { quote: Some(quote), ..Default::default() }, None, None)
                }),
            ),
            ex(
                "user with pasted text",
                Rc::new(|| {
                    let texts = [TextRef { path: PathBuf::from("/nonexistent/abc.txt"), mime: "text/plain".into(), chars: 5_230 }];
                    let open: OpenTextHandler = Rc::new(|_, _, _| {});
                    let extras = UserExtras { texts: &texts, on_open_text: Some(open), ..Default::default() };
                    user_message("preview-paste", "What is failing here?", extras, None, None)
                }),
            ),
            ex("long, folded", Rc::new(move || user_bubble("pv-long-0", LONG_MESSAGE, &[], vec![], Some((0, false, t10.clone())), None))),
            ex("long, shown in full", Rc::new(move || user_bubble("pv-long-1", LONG_MESSAGE, &[], vec![], Some((1, true, t11.clone())), None))),
            ex(
                "user, with find matches",
                Rc::new(|| {
                    let text_ = "Explain how plugin discovery works, and which plugin wins";
                    let ranges = super::find::find_matches(text_, "plugin");
                    let current = ranges.get(1).cloned();
                    user_bubble("pv-find", text_, &[], vec![], None, Some(BubbleMarks { ranges, current, reveal: None }))
                }),
            ),
            ex("assistant markdown", Rc::new(|| agent_message("preview-md", MARKDOWN))),
            ex("code blocks", Rc::new(|| agent_message("preview-code", CODE_BLOCKS))),
            ex("every markdown element", Rc::new(|| agent_message("preview-md-all", MARKDOWN_ALL))),
            Example::new("every markdown element, narrow", |_, _| agent_message("preview-md-all-narrow", MARKDOWN_ALL).into_any_element())
                .width(px(380.)),
            Example::new("code blocks, narrow", |_, _| agent_message("preview-code-narrow", CODE_BLOCKS).into_any_element())
                .width(px(380.)),
        ]),
        ComponentPreview::new(Area::Transcript, "Thought", "Collapsed by default; expands to the reasoning.")
            .stacked()
            .examples([
                ex("collapsed", Rc::new(move || thought_row(0, "Check the manifest first.", false, true, Some(4), false, t1.clone()))),
                ex("expanded", Rc::new(move || thought_row(1, "Check the manifest first, then the stub.", false, true, Some(4), true, t2.clone()))),
                ex("thinking (live)", Rc::new(move || thought_row(2, "", true, true, None, false, t3.clone()))),
            ]),
        ComponentPreview::new(Area::Transcript, "Tool call", "Compact row; expands to the output.").stacked().examples([
            ex("running", Rc::new(move || tool_row(0, &tool(ToolStatus::InProgress, ""), false, t4.clone()))),
            ex("done", Rc::new(move || tool_row(1, &tool(ToolStatus::Completed, TEST_OUTPUT), false, t5.clone()))),
            ex("failed", Rc::new(move || tool_row(2, &tool(ToolStatus::Failed, "error: could not compile"), false, t6.clone()))),
            ex("expanded", Rc::new(move || tool_row(3, &tool(ToolStatus::Completed, TEST_OUTPUT), true, t7.clone()))),
            ex("blocked by the guardrail", Rc::new(move || tool_row(4, &blocked_tool(), false, t8.clone()))),
            ex("paused for the guardrail", Rc::new(move || tool_row(5, &held_tool(), false, t9.clone()))),
        ]),
        ComponentPreview::new(Area::Transcript, "Permission", "Allow/Reject; a one-line record once answered.")
            .stacked()
            .examples([
                ex("pending", Rc::new(move || permission_card(&permission(), None, a1.clone()))),
                ex(
                    "allowed",
                    Rc::new(move || permission_card(&permission(), Some(&PermissionDecision::Selected("allow".into())), a2.clone())),
                ),
                ex("guardrail asks (with its reason)", Rc::new(move || permission_card(&guardrail_ask(), None, a3.clone()))),
            ]),
        ComponentPreview::new(Area::Transcript, "Status items", "Plan, error, divider, working row.").stacked().examples([
            ex(
                "plan",
                Rc::new(|| {
                    plan_card(&[
                        PlanEntry { content: "Reproduce the failure".into(), status: "completed".into() },
                        PlanEntry { content: "Fix the retry logic".into(), status: "in_progress".into() },
                        PlanEntry { content: "Add a regression test".into(), status: "pending".into() },
                    ])
                }),
            ),
            ex("error", Rc::new(|| error_card("session/prompt failed: The model request failed: overloaded"))),
            ex("stopped divider", Rc::new(|| turn_divider("cancelled"))),
            ex("working", Rc::new(|| working_row("Working…"))),
            ex("waiting for the network", Rc::new(|| div().child(retry_row(&retry_state(RetryKind::Offline))))),
            ex("reconnecting", Rc::new(|| div().child(retry_row(&retry_state(RetryKind::Retrying))))),
            ex("Claude busy", Rc::new(|| div().child(retry_row(&retry_state(RetryKind::Busy))))),
            ex("error, with Continue", Rc::new(|| error_card_with("Couldn't reach Claude for 30 minutes (ECONNRESET).", Some(Rc::new(|_, _| {}))))),
        ]),
        ComponentPreview::new(Area::Transcript, "Transcript", "A whole turn laid out by transcript_items.")
            .stacked()
            .examples([thinking, thought_then_call, full, streaming, answered]),
        ComponentPreview::new(
            Area::Transcript,
            "Finished turns",
            "Each run of work between replies folds into a section in its place; replies stay.",
        )
        .stacked()
        .examples([collapsed, expanded, failed, no_times]),
    ]
}

#[cfg(test)]
mod tests {
    use super::language_name;

    #[test]
    fn language_names() {
        assert_eq!(language_name("typescript"), "TypeScript");
        assert_eq!(language_name("rust"), "Rust");
        assert_eq!(language_name("RS"), "Rust");
        assert_eq!(language_name("json"), "JSON");
        assert_eq!(language_name("elm"), "Elm");
        assert_eq!(language_name(""), "Plain text");
        assert_eq!(language_name("text"), "Plain text");
    }
}
