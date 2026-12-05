//! The window's regions as views of their own (docs/performance.md, Views and notify): the
//! sidebar, the transcript and the composer each render in a view, so a change re-renders only
//! the region that shows it. The sidebar and transcript are cached (`.cached(...)`): GPUI reuses
//! their last frame unless they were notified. The composer isn't (its height follows its text),
//! but notifying it re-renders it and the thin layout above it, not its cached siblings.
//!
//! The state stays in [`SpaceApp`]; a region renders by borrowing it (`Entity::update`, so its
//! listeners still act on the app). Every region observes the app, so anything that notifies the
//! app re-renders them all, as before the split. The paths that run many times a second notify
//! only their region instead:
//!
//! - a streamed reply, thought or tool call in the shown thread → the transcript
//!   ([`Regions::transcript_changed`], from the event pump);
//! - a key in the composer → the composer ([`Regions::composer_changed`]);
//! - the sidebar's working dots and the transcript's stream reveal ask for frames from the region
//!   rendering them, so they re-render only it.
//!
//! Entities a region shows that aren't created in its render (the replies' markdown states) are
//! observed so they notify their region; state made with `window.use_keyed_state` during a
//! region's render notifies that region by itself.

use gpui::*;

use crate::app::SpaceApp;

/// Which part of the window a region shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Sidebar,
    Transcript,
    Composer,
}

/// One region: renders its part of the window from the app's state.
pub(crate) struct Region {
    app: WeakEntity<SpaceApp>,
    kind: Kind,
    _app_changed: Subscription,
}

impl Region {
    fn new(app: &Entity<SpaceApp>, kind: Kind, cx: &mut Context<Self>) -> Self {
        // Whatever re-renders the app re-renders every region (the split changes nothing there).
        let _app_changed = cx.observe(app, |_, _, cx| cx.notify());
        Region { app: app.downgrade(), kind, _app_changed }
    }
}

impl Render for Region {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "dev")]
        crate::bench::count_render(self.kind);
        let Some(app) = self.app.upgrade() else { return div().into_any_element() };
        let kind = self.kind;
        app.update(cx, |app, cx| match kind {
            Kind::Sidebar => crate::view::sidebar_region(app, window, cx),
            Kind::Transcript => crate::view::transcript_region(app, window, cx),
            Kind::Composer => crate::view::composer_region(app, window, cx),
        })
    }
}

/// The window's regions.
pub(crate) struct Regions {
    pub(crate) sidebar: Entity<Region>,
    pub(crate) transcript: Entity<Region>,
    pub(crate) composer: Entity<Region>,
}

impl Regions {
    pub(crate) fn new(cx: &mut Context<SpaceApp>) -> Self {
        let app = cx.entity();
        Regions {
            sidebar: cx.new(|cx| Region::new(&app, Kind::Sidebar, cx)),
            transcript: cx.new(|cx| Region::new(&app, Kind::Transcript, cx)),
            composer: cx.new(|cx| Region::new(&app, Kind::Composer, cx)),
        }
    }

    /// The shown thread's transcript changed, and nothing else did.
    pub(crate) fn transcript_changed(&self, cx: &mut App) {
        self.transcript.update(cx, |_, cx| cx.notify());
    }

    /// The composer changed (its text, focus), and nothing else did.
    pub(crate) fn composer_changed(&self, cx: &mut App) {
        self.composer.update(cx, |_, cx| cx.notify());
    }
}

/// A cached region filling its slot: GPUI gives it the slot's size and reuses its last frame
/// until it's notified.
pub(crate) fn cached(region: &Entity<Region>) -> AnyElement {
    region.clone().cached(StyleRefinement::default().size_full()).into_any_element()
}
