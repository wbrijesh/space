//! Activity indicators: a spoke spinner (thread view, tool calls) and a three-dot pulse (sidebar
//! rows). Neither re-renders the view it's in on every frame (docs/performance.md, Motion):
//!
//! - The spinner is an SVG rotated on the GPU (`with_timed_transformation`): painted once, then
//!   moved in the scene each frame and presented, with no render or layout. That keeps GPUI's
//!   display link ticking at the display's rate, so in an inactive window it steps on the
//!   [`Ticker`] instead, a frame every 130 ms and nothing in between.
//! - The dots step on a timer ([`Ticker`]): the views showing dots re-render only when a dot
//!   changes, all dots on one shared clock, and nothing asks for frames in between (an animation
//!   would keep the display link ticking at the display's rate for 12 changes a second). In an
//!   inactive window they step every 130 ms.
//!
//! When the [`AnimationClock`] is paused or pinned (the dev controls, scenario screenshots), both
//! draw a still frame at its phase, so captures are pixel-stable.

use std::collections::HashSet;
use std::f32::consts::{PI, TAU};
use std::fmt::Write as _;

use gpui::*;

use crate::clock::AnimationClock;
use crate::theme::{color, motion, size};

/// The spinner's frames per second at most: smooth, and nothing but a present each.
const SPINNER_MAX_FPS: f32 = 60.;
/// The dots' steps per cycle: ~12 redraws a second, by [`Ticker`].
const DOTS_STEPS: usize = 16;

/// Whether motion runs live, or is held still at the clock's phase (paused, pinned, or reduced
/// motion).
fn live(cx: &App) -> bool {
    let clock = AnimationClock::global(cx);
    clock.is_running() && clock.pinned().is_none() && !cx.reduce_motion()
}

/// Spoke spinner, rotating once per [`motion::SPINNER_CYCLE`] with ease-in-out.
#[derive(IntoElement)]
pub struct Spinner {
    size: f32,
    color: Hsla,
}

impl Spinner {
    /// `size` in px; use the `size::SPINNER_*` tokens.
    pub fn new(size: f32) -> Self {
        Self { size, color: color::text_3() }
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }
}

/// The spinner's spokes as an SVG `size` px square, drawn upright.
fn spinner_svg(size: f32) -> String {
    let c = size / 2.;
    let r_out = size / 2. - motion::SPINNER_STROKE / 2.;
    let r_in = r_out * motion::SPINNER_INNER;
    let mut svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">"#);
    for i in 0..motion::SPINNER_SPOKES {
        let a = i as f32 * TAU / motion::SPINNER_SPOKES as f32 - PI / 2.;
        let (sin, cos) = a.sin_cos();
        let _ = write!(
            svg,
            r#"<line x1="{:.3}" y1="{:.3}" x2="{:.3}" y2="{:.3}" stroke="black" stroke-width="{}"/>"#,
            c + r_in * cos,
            c + r_in * sin,
            c + r_out * cos,
            c + r_out * sin,
            motion::SPINNER_STROKE
        );
    }
    svg.push_str("</svg>");
    svg
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { size, color } = self;
        let icon = svg().data(spinner_svg(size).as_bytes()).size(px(size)).flex_none().text_color(color);
        if live(cx) && window.is_window_active() {
            icon.with_timed_transformation(
                TimedTransformation::rotation(motion::SPINNER_CYCLE, Transformation::default())
                    .with_rotation_easing(Easing::EaseInOut)
                    .with_max_fps(SPINNER_MAX_FPS),
            )
        } else {
            if live(cx) {
                // Inactive: stepped, so the display link rests between steps.
                Ticker::redraw_at_next_step(window.current_view(), false, cx);
            }
            let phase = AnimationClock::global(cx).phase(motion::SPINNER_CYCLE);
            icon.with_transformation(Transformation::rotate(radians(motion::ease_in_out(phase) * TAU)))
        }
    }
}

/// Three dots that brighten and lift in sequence ([`motion::DOTS_CYCLE`]).
#[derive(IntoElement)]
pub struct Dots {
    color: Hsla,
}

impl Dots {
    pub fn new() -> Self {
        Self { color: color::text_3() }
    }

    pub fn color(mut self, color: Hsla) -> Self {
        self.color = color;
        self
    }
}

impl Default for Dots {
    fn default() -> Self {
        Self::new()
    }
}

/// Pulse strength (0..1) of dot `i` at cycle phase `phase`.
pub fn dot_pulse(i: usize, phase: f32) -> f32 {
    let t = (phase - i as f32 * motion::DOT_STAGGER).rem_euclid(1.);
    if t < motion::DOT_PULSE { motion::pulse(t / motion::DOT_PULSE) } else { 0. }
}

/// The dots at cycle phase `phase`.
fn dots_at(color: Hsla, phase: f32) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(motion::DOT_GAP))
        .h(px(motion::DOT_SIZE + 2. * motion::DOT_LIFT))
        .flex_none()
        .children((0..3).map(|i| {
            let p = dot_pulse(i, phase);
            div()
                .size(px(motion::DOT_SIZE))
                .rounded_full()
                .bg(color)
                .opacity(motion::DOT_REST_OPACITY + (1. - motion::DOT_REST_OPACITY) * p)
                .relative()
                .top(px(-motion::DOT_LIFT * p))
        }))
}

impl RenderOnce for Dots {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let phase = AnimationClock::global(cx).phase(motion::DOTS_CYCLE);
        if live(cx) {
            // Drawn at the current step; the ticker redraws this view at the next.
            Ticker::redraw_at_next_step(window.current_view(), window.is_window_active(), cx);
            let steps = DOTS_STEPS as f32;
            dots_at(self.color, (phase * steps).floor() / steps)
        } else {
            dots_at(self.color, phase)
        }
    }
}

/// One timer for every stepped indicator in the app (the dots; the spinner in an inactive window):
/// each step it redraws the views that showed one since the last, and it stops when none have for
/// a few steps (a redraw can wait longer than a step: an inactive window draws at most every
/// 100 ms). The timer's task lives in this global, so it ends with the app.
#[derive(Default)]
struct Ticker {
    views: HashSet<EntityId>,
    /// Some view showing dots is in the active window: step at the dots' full rate.
    active: bool,
    task: Option<Task<()>>,
}

/// Steps in a row with nothing stepped drawn before the ticker stops.
const IDLE_STEPS: u32 = 4;

impl Global for Ticker {}

impl Ticker {
    fn redraw_at_next_step(view: EntityId, window_active: bool, cx: &mut App) {
        let ticker = cx.default_global::<Ticker>();
        ticker.views.insert(view);
        ticker.active |= window_active;
        if ticker.task.is_some() {
            return;
        }
        let task = cx.spawn(async move |cx| {
            let mut idle = 0;
            let mut active = window_active;
            loop {
                // In an inactive window, a slower step (motion::INACTIVE_STEP), longer than its
                // frame interval: each step's frame is drawn when asked for, and nothing ticks in
                // between.
                let step = if active { motion::DOTS_CYCLE / DOTS_STEPS as u32 } else { motion::INACTIVE_STEP };
                cx.background_executor().timer(step).await;
                let stop = cx.update(|cx| {
                    let ticker = cx.default_global::<Ticker>();
                    active = std::mem::take(&mut ticker.active);
                    let views = std::mem::take(&mut ticker.views);
                    idle = if views.is_empty() { idle + 1 } else { 0 };
                    let stop = idle >= IDLE_STEPS;
                    if stop {
                        ticker.task = None;
                    }
                    views.into_iter().for_each(|view| cx.notify(view));
                    stop
                });
                if stop {
                    break;
                }
            }
        });
        cx.default_global::<Ticker>().task = Some(task);
    }
}

/// Context-usage ring: muted track, accent arc from 12 o'clock clockwise.
#[derive(IntoElement)]
pub struct ContextRing {
    frac: f32,
}

impl ContextRing {
    pub fn new(frac: f32) -> Self {
        Self { frac: frac.clamp(0., 1.) }
    }
}

impl RenderOnce for ContextRing {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        const STROKE: f32 = 2.;
        let ring = size::CONTEXT_RING;
        // Any usage at all gets a visible sliver.
        let sweep = if self.frac > 0. { self.frac.max(0.04) } else { 0. };
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let center = bounds.center();
                let r = (ring - STROKE) / 2.;
                let arc = |from: f32, to: f32| {
                    let steps = ((to - from) * 64.).ceil().max(2.) as usize;
                    let mut path = PathBuilder::stroke(px(STROKE));
                    for i in 0..=steps {
                        let t = from + (to - from) * i as f32 / steps as f32;
                        let a = -PI / 2. + t * TAU;
                        let p = point(center.x + px(r * a.cos()), center.y + px(r * a.sin()));
                        if i == 0 { path.move_to(p) } else { path.line_to(p) }
                    }
                    path.build().ok()
                };
                if let Some(track) = arc(0., 1.) {
                    window.paint_path(track, color::border_strong());
                }
                if sweep > 0.
                    && let Some(progress) = arc(0., sweep)
                {
                    window.paint_path(progress, color::accent());
                }
            },
        )
        .size(px(ring))
        .flex_none()
    }
}

#[cfg(feature = "dev")]
pub fn previews() -> Vec<crate::preview::ComponentPreview> {
    use crate::preview::{Area, ComponentPreview, Example};
    vec![
        ComponentPreview::new(Area::Indicators, "Spinner", "Thread view activity; speed follows the animation clock.")
            .examples([size::SPINNER_SM, size::SPINNER_MD, size::SPINNER_LG].map(|s| {
                Example::new(format!("{s}px"), move |_, _| Spinner::new(s).into_any_element())
            })),
        ComponentPreview::new(Area::Indicators, "Dots", "Sidebar row while a turn is in progress.")
            .example(Example::new("default", |_, _| Dots::new().into_any_element())),
        ComponentPreview::new(Area::Indicators, "Context ring", "Context usage; numbers in the tooltip.").examples(
            [0., 0.01, 0.45, 0.9, 1.].map(|f| {
                Example::new(format!("{:.0}%", f * 100.), move |_, _| ContextRing::new(f).into_any_element())
            }),
        ),
    ]
}

#[cfg(test)]
mod tests {
    // Not `super::*`: that would bring GPUI's `test` macro in with `gpui::*`.
    use super::dot_pulse;
    use crate::theme::motion;

    #[test]
    fn dots_are_staggered() {
        // At the start of the cycle only the first dot is starting; later dots follow.
        assert_eq!(dot_pulse(0, 0.), 0.);
        let peak0 = motion::DOT_PULSE / 2.;
        assert!(dot_pulse(0, peak0) > 0.99);
        assert!(dot_pulse(1, peak0) < dot_pulse(0, peak0));
        assert!(dot_pulse(1, peak0 + motion::DOT_STAGGER) > 0.99);
    }
}
