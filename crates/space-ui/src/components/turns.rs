//! A turn's work folds into sections: each run of work between two pieces of text (thinking,
//! tool calls, plan updates, answered permissions) is one row, summarising what it did ("Read 4
//! files, ran 3 commands"), in its place among the replies. Text splits sections and is always
//! shown; text with nothing visible in it doesn't count. Errors and a permission still waiting
//! split them too, and stay shown.
//!
//! A section is open while it's live (its turn runs and nothing but a waiting permission came
//! after it), and the last one of a stopped or failed turn stays open; the rest are folded.
//! Opening or folding one by hand sticks (see [`SectionOverrides`]).
//!
//! A section of one row (a thought, a tool call, an answered permission) has nothing to
//! summarise: that row stands in its place, with no header (see [`WorkSection::single`]). When a
//! second item comes, the header takes the row's place and the rows go under it. A live section
//! has one spinner, on its header, and says what's going on in the present tense ("Thought,
//! reading 2 files…").
//!
//! Also [`StreamReveal`]: the streaming reply shown at an even pace instead of in bursts.

use std::rc::Rc;

use gpui::component::Icon;
use gpui::assets::IconName as Lucide;
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use space_core::TranscriptItem;

use super::loaders::Spinner;
use crate::theme::{color, radius, size, text};

pub use space_core::sections::{
    SectionOverrides, WorkSection, is_blank_reply, section_summary, short_span, tool_going, work_sections,
};

/// A section's row was clicked: its first item, and whether it's to be open.
pub type SectionToggleHandler = Rc<dyn Fn(usize, bool, &mut Window, &mut App)>;

/// A section's row: what it did (a spinner while it's live), how many of its calls failed, and
/// a chevron. A click (or Return, once focused) opens or folds it.
pub fn section_row(
    section: WorkSection,
    items: &[TranscriptItem],
    open: bool,
    window: &mut Window,
    cx: &mut App,
    on_toggle: SectionToggleHandler,
) -> Stateful<Div> {
    let start = section.start;
    let (label, failed) = section_summary(&items[section.start..section.end], open, section.live);
    let reduce_motion = cx.reduce_motion();
    let focus = window.use_keyed_state(("section-focus", start), cx, |_, cx| cx.focus_handle()).read(cx).clone();
    let (toggle, focus_for_click) = (on_toggle.clone(), focus.clone());
    // The chevron turns from right to down; the animation restarts when `open` flips.
    let (from, to): (f32, f32) = if open { (0., 90.) } else { (90., 0.) };
    let chevron = Icon::new(Lucide::ChevronRight).size(size::ICON_SM);
    let chevron: AnyElement = if reduce_motion {
        chevron.rotate(Radians(to.to_radians())).into_any_element()
    } else {
        chevron
            .with_animation(
                ElementId::Name(format!("section-chevron-{start}-{open}").into()),
                Animation::new(std::time::Duration::from_millis(120)).with_easing(ease_out_quint()),
                move |icon, t| icon.rotate(Radians((from + (to - from) * t).to_radians())),
            )
            .into_any_element()
    };
    let icon: AnyElement = if section.live {
        Spinner::new(size::SPINNER_MD).into_any_element()
    } else {
        Icon::new(Lucide::ListChecks).size(size::ICON).into_any_element()
    };
    div()
        .id(("section", start))
        .track_focus(&focus)
        .flex()
        .items_center()
        .gap_1p5()
        .min_h(size::ROW_H)
        .px_2()
        .rounded(radius::LG)
        .text_size(text::SM)
        .text_color(color::text_3())
        .cursor_pointer()
        .hover(|s| s.text_color(color::text_2()).bg(color::surface()))
        .child(div().flex_none().child(icon))
        .child(div().min_w_0().child(label))
        .when(failed > 0, |d| d.child(div().flex_none().text_color(color::red()).child(format!("· {failed} failed"))))
        .child(div().flex_none().child(chevron))
        .on_click(move |_, w, cx| {
            w.focus(&focus_for_click, cx);
            toggle(start, !open, w, cx)
        })
        .on_key_down(move |e, w, cx| {
            if e.keystroke.key == "enter" {
                on_toggle(start, !open, w, cx);
            }
        })
}

// ----- streaming pace ----------------------------------------------------------------------------

/// The streaming reply shown at an even pace: the shown part catches up with what has arrived in
/// about [`StreamReveal::LAG`] seconds, and never slower than [`StreamReveal::MIN_CPS`], so a
/// burst flows in instead of appearing at once. A reply that was already there (another thread
/// opened, a reload) shows whole.
#[derive(Debug, Clone, Default)]
pub struct StreamReveal {
    /// The reply being revealed: (thread, item index).
    item: Option<(u64, usize)>,
    /// Characters shown.
    shown: f64,
    /// Animation time of the last step.
    last: Option<f64>,
}

impl StreamReveal {
    /// Seconds the shown text trails what arrived.
    pub const LAG: f64 = 0.2;
    /// Characters per second at the least.
    pub const MIN_CPS: f64 = 240.;

    /// How many bytes of `full` (item `ix` of thread `key`) to show at animation time `now`, and
    /// whether more is still to come. `instant`: show it all (reduced motion, a pinned clock).
    pub fn advance(&mut self, key: u64, ix: usize, full: &str, now: f64, instant: bool) -> (usize, bool) {
        let total = full.chars().count() as f64;
        match self.item {
            Some((k, i)) if k == key && i == ix => {}
            // Another reply of the same thread starts from nothing; one already there (another
            // thread opened) shows whole.
            Some((k, _)) if k == key => self.shown = 0.,
            _ => self.shown = total,
        }
        self.item = Some((key, ix));
        let dt = self.last.map_or(0., |l| (now - l).clamp(0., 0.1));
        self.last = Some(now);
        if instant {
            self.shown = total;
        } else if self.shown < total {
            let backlog = total - self.shown;
            self.shown = (self.shown + (Self::MIN_CPS * dt).max(backlog * dt / Self::LAG)).min(total);
        }
        let chars = self.shown.floor() as usize;
        let bytes = full.char_indices().nth(chars).map_or(full.len(), |(b, _)| b);
        (bytes, bytes < full.len())
    }

    /// Nothing streams in the shown thread: the next reply of thread `key` starts from nothing.
    pub fn idle(&mut self, key: u64) {
        self.item = Some((key, usize::MAX));
        self.last = None;
    }
}

#[cfg(test)]
mod tests {
    use super::StreamReveal;

    #[test]
    fn reveal_paces_bursts_and_shows_existing_replies_whole() {
        let mut r = StreamReveal::default();
        // A reply already there when the thread is opened: whole.
        let text = "x".repeat(400);
        assert_eq!(r.advance(1, 3, &text, 0.0, false), (400, false));
        // Its next reply starts from nothing and catches up in about LAG.
        r.idle(1);
        let (b0, more0) = r.advance(1, 5, &text, 1.0, false);
        assert_eq!((b0, more0), (0, true));
        let (b1, more1) = r.advance(1, 5, &text, 1.016, false);
        assert!(b1 > 0 && b1 < 400 && more1, "{b1}");
        let mut t = 1.016;
        let mut shown = b1;
        while shown < 400 {
            t += 0.016;
            shown = r.advance(1, 5, &text, t, false).0;
        }
        assert!(t - 1.0 < 1.0, "caught up in {:.2}s", t - 1.0);
        // Multi-byte characters: never splits one.
        let mut r = StreamReveal::default();
        r.idle(2);
        let accents = "é".repeat(50);
        r.advance(2, 1, &accents, 0.0, false);
        let (b, _) = r.advance(2, 1, &accents, 0.05, false);
        assert!(accents.is_char_boundary(b));
        // Instant (reduced motion, pinned clock): everything.
        assert_eq!(r.advance(2, 1, &accents, 0.06, true), (accents.len(), false));
    }
}
