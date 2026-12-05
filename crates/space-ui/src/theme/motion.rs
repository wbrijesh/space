//! Motion tokens. Animated components read time from [`crate::clock::AnimationClock`] and
//! use these cycles and curves.

use std::time::Duration;

use gpui::Pixels;

/// Spoke spinner: one rotation per cycle, eased in and out (so it speeds up and slows down).
pub const SPINNER_CYCLE: Duration = Duration::from_millis(1600);
pub const SPINNER_SPOKES: usize = 8;
pub const SPINNER_STROKE: f32 = 1.3;
/// Spokes run from this fraction of the radius to the edge.
pub const SPINNER_INNER: f32 = 0.6;

/// Three-dot pulse: each dot brightens and lifts in turn.
pub const DOTS_CYCLE: Duration = Duration::from_millis(1300);
/// The longest a frame waits while the window isn't active (GPUI's `inactive_frame_interval`;
/// docs/performance.md, Energy). Stepped motion in an inactive window steps a little slower, so
/// each step's frame is drawn at once instead of waiting with the display link ticking.
pub const INACTIVE_FRAME_INTERVAL: Duration = Duration::from_millis(100);
/// How often stepped activity indicators (the dots, the spinner) step in an inactive window: each
/// step redraws and presents the whole window, a few milliseconds of CPU.
pub const INACTIVE_STEP: Duration = Duration::from_millis(250);
pub const DOT_SIZE: f32 = 4.;
pub const DOT_GAP: f32 = 3.5;
/// Fraction of the cycle between consecutive dots starting their pulse.
pub const DOT_STAGGER: f32 = 0.16;
/// Fraction of the cycle one dot's pulse lasts.
pub const DOT_PULSE: f32 = 0.5;
/// Opacity of a resting dot; a pulsing dot rises to 1.
pub const DOT_REST_OPACITY: f32 = 0.3;
/// How far a dot lifts at the top of its pulse (px).
pub const DOT_LIFT: f32 = 1.5;

/// Scroll-to-bottom glide (button or ⌘↓), eased out, aimed at the live bottom.
pub const SCROLL_GLIDE: Duration = Duration::from_millis(200);

/// Floating buttons (scroll to bottom) fade in while scaling up from [`POP_SCALE`], and fade out.
pub const POP: Duration = Duration::from_millis(160);
pub const POP_SCALE: f32 = 0.92;

/// Hover labels fade in.
pub const TIP_FADE: Duration = Duration::from_millis(120);

/// Sidebar show/hide, start to settled: a critically damped spring (no overshoot), like the
/// spring macOS and SwiftUI use for split views. Most of the travel happens in the first half;
/// the rest settles softly. See [`Spring`].
///
/// It times every panel: the sidebar covers its fixed width in this time, and any other panel
/// move (the right pane sliding in or out, maximizing or restoring it) is timed from it by its
/// distance ([`panel_duration`]), so all of them move alike.
pub const SIDEBAR_SLIDE: Duration = Duration::from_millis(180);

/// How long a panel takes to move `distance`: [`SIDEBAR_SLIDE`] for the sidebar's width, growing
/// with the square root of the distance. At one constant speed a long move (maximizing across a
/// wide chat) reads as sluggish, since motion is judged by its time more than its speed; the
/// square root lets a longer move take longer, but faster (twice as far: 1.4× as long).
pub fn panel_duration(distance: Pixels) -> Duration {
    SIDEBAR_SLIDE.mul_f32((f32::from(distance).abs() / f32::from(super::size::SIDEBAR_W)).sqrt())
}

/// Fast start, gentle stop (cubic). Used for the toggle knob.
pub fn ease_out(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// Smooth start and end (cubic). Used for the spinner's rotation.
pub fn ease_in_out(t: f32) -> f32 {
    gpui::ease_in_out(t)
}

/// Smooth 0 → 1 → 0 bump over `t` in 0..1 (sin²). Used for the dot pulse.
pub fn pulse(t: f32) -> f32 {
    (std::f32::consts::PI * t.clamp(0., 1.)).sin().powi(2)
}

/// ωt at which a critically damped move from rest is within 0.1% of its target (settled).
const SETTLE: f64 = 9.3;

/// A panel's position (0..1, a fraction of its width) moving toward a target on a critically
/// damped spring, timed on the animation clock. Each move says how far the panel travels, which
/// times it like every other panel ([`panel_duration`]); there's no other way to start one.
/// Retargeting mid-flight keeps the current position and velocity, so a reversal turns smoothly
/// instead of jumping.
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    target: f32,
    /// The motion under way; `None` once settled at `target`.
    start: Option<Motion>,
}

#[derive(Debug, Clone, Copy)]
struct Motion {
    /// Position and velocity when it began, and when (clock time).
    x0: f32,
    v0: f32,
    since: f64,
    /// Start to settled.
    duration: Duration,
}

impl Motion {
    fn omega(&self) -> f64 {
        SETTLE / self.duration.as_secs_f64().max(1e-3)
    }
}

impl Spring {
    /// Settled at `value`.
    pub fn new(value: f32) -> Self {
        Self { target: value, start: None }
    }

    pub fn target(&self) -> f32 {
        self.target
    }

    /// Position and velocity at clock time `now` (`pinned`: the dev clock's pinned phase, read
    /// as a fraction of the settle time).
    fn state(&self, now: f64, pinned: Option<f32>) -> (f32, f32) {
        let Some(motion) = self.start else { return (self.target, 0.) };
        let (Motion { x0, v0, since, .. }, w) = (motion, motion.omega());
        let t = match pinned {
            Some(p) => p.clamp(0., 1.) as f64 * SETTLE / w,
            None => (now - since).max(0.),
        };
        let c1 = (x0 - self.target) as f64;
        let c2 = v0 as f64 + w * c1;
        let decay = (-w * t).exp();
        ((self.target as f64 + (c1 + c2 * t) * decay) as f32, ((c2 - w * (c1 + c2 * t)) * decay) as f32)
    }

    /// The value at clock time `now`, and whether it's still moving.
    pub fn at(&self, now: f64, pinned: Option<f32>) -> (f32, bool) {
        let (x, v) = self.state(now, pinned);
        let moving = self.start.is_some() && ((x - self.target).abs() > 1e-3 || v.abs() > 5e-2);
        (if moving { x } else { self.target }, moving)
    }

    /// Head for `target` from wherever it is at `now`; a whole move (0 to 1) covers `distance`,
    /// so it takes [`panel_duration`] of that, timed like every other panel.
    pub fn slide_to(&mut self, target: f32, distance: Pixels, now: f64, pinned: Option<f32>) {
        let (x, v) = self.state(now, pinned);
        self.target = target;
        self.start = Some(Motion { x0: x, v0: v, since: now, duration: panel_duration(distance) });
    }

    /// Jump to `value` (reduced motion).
    pub fn snap(&mut self, value: f32) {
        self.target = value;
        self.start = None;
    }
}

/// For the gallery's Tokens page.
pub const ALL: &[(&str, Duration, &str)] = &[
    ("SPINNER_CYCLE", SPINNER_CYCLE, "ease_in_out rotation, 8 spokes, 1.3px, 60–100% radius"),
    ("DOTS_CYCLE", DOTS_CYCLE, "sin² pulse, 16% stagger, 50% pulse window"),
    ("SCROLL_GLIDE", SCROLL_GLIDE, "ease_out glide to the bottom (scroll-to-bottom button, ⌘↓)"),
    ("POP", POP, "ease_out fade + scale from 0.92 (scroll-to-bottom button)"),
    ("SIDEBAR_SLIDE", SIDEBAR_SLIDE, "critically damped spring, start to settled: the sidebar's width; other panel moves by √distance (panel_duration)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_settles_without_overshoot_and_reverses_smoothly() {
        let mut s = Spring::new(0.);
        s.slide_to(1., super::super::size::SIDEBAR_W, 0., None);
        let mut last = 0.;
        for i in 1..=30 {
            let (x, _) = s.at(i as f64 * 0.01, None);
            assert!(x >= last && x <= 1., "monotonic, no overshoot: {x} after {last}");
            last = x;
        }
        assert!(s.at(0.125, None).0 > 0.9, "most of the way in the first half");
        assert_eq!(s.at(0.25, None), (1., false), "settled at 250ms");

        // Reverse at 100ms: no jump in position.
        let (x, _) = s.at(0.1, None);
        s.slide_to(0., super::super::size::SIDEBAR_W, 0.1, None);
        assert!((s.at(0.1, None).0 - x).abs() < 1e-4);
        assert_eq!(s.at(2.0, None), (0., false));
    }

    #[test]
    fn every_panel_is_timed_from_the_sidebar() {
        let sidebar = super::super::size::SIDEBAR_W;
        assert_eq!(panel_duration(sidebar), SIDEBAR_SLIDE);
        assert_eq!(panel_duration(sidebar * 4.), SIDEBAR_SLIDE * 2, "4× as far: 2× as long");
        let ms = |w: f32| panel_duration(gpui::px(w)).as_secs_f64() * 1000.;
        assert!((ms(520.) - 230.9).abs() < 0.5, "a 520px pane: {}", ms(520.));
        assert!((ms(764.) - 279.9).abs() < 0.5, "maximizing over a 764px chat: {}", ms(764.));
        assert_eq!(panel_duration(gpui::px(0.)), Duration::ZERO);

        // A move four times as far settles twice as late.
        let (mut near, mut far) = (Spring::new(0.), Spring::new(0.));
        near.slide_to(1., gpui::px(300.), 0., None);
        far.slide_to(1., gpui::px(1200.), 0., None);
        let settle = panel_duration(gpui::px(300.)).as_secs_f64();
        assert_eq!(near.at(settle, None), (1., false));
        assert!(far.at(settle, None).1, "still moving");
        assert_eq!(far.at(2. * settle + 1e-6, None), (1., false));
    }
}
