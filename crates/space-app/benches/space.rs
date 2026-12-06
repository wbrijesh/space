//! Space's real window, offscreen, measured frame by frame (`just perf`; docs/performance.md).
//!
//! Each benchmark opens the window on a fixture (`space_app::bench`), then measures one kind of
//! change per iteration: the frames it asks for are drawn through the real renderer and timed.
//! The report after each one has draw-time percentiles, frames over the 120 Hz budget, CPU
//! instructions and allocations per iteration.

use gpui::BenchAppContext;
use space_app::bench::{self, Fixture, Renders};

/// What a scenario must never re-render (docs/performance.md, Views and notify): a change
/// reaching parts of the window it doesn't touch fails `just perf`, however fast it is.
fn never(scenario: &str, what: &str, renders: usize) {
    assert_eq!(renders, 0, "{scenario}: the {what} re-rendered {renders} times, and nothing it shows changed");
}

/// Measure `step` on `space`, counting what renders while it runs.
fn measure(cx: &mut BenchAppContext, space: &bench::BenchSpace, step: impl FnMut(&mut bench::SpaceApp, &mut gpui::Window, &mut gpui::Context<bench::SpaceApp>) + 'static) -> Renders {
    bench::reset_renders();
    cx.bench_renderer(space.space.clone(), step);
    bench::renders()
}

/// A window left alone: nothing renders at all.
#[gpui::bench(fps = 120)]
fn idle(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture::default());
    let r = measure(cx, &space, bench::step_nothing);
    never("idle", "window", r.root + r.sidebar + r.transcript + r.composer);
}

/// A thread working with nothing streaming: what one spinner frame costs.
#[gpui::bench(fps = 120)]
fn spinner(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { running: true, ..Default::default() });
    let r = measure(cx, &space, bench::step_nothing);
    // The spinner turns on the GPU; only the sidebar's dots step.
    never("spinner", "transcript", r.transcript);
}

/// A dot step: the sidebar redraws (a working thread's dots), a 500-item thread open.
#[gpui::bench(fps = 120)]
fn dots_step(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    let r = measure(cx, &space, bench::step_sidebar_tick);
    never("dots_step", "transcript", r.transcript);
}

/// A word streamed into a 500-item thread's reply.
#[gpui::bench(fps = 120)]
fn stream_long(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, running: true, ..Default::default() });
    let mut words = 0;
    let r = measure(cx, &space, move |app, window, cx| bench::step_stream_word(app, window, cx, &mut words));
    never("stream_long", "sidebar", r.sidebar);
}

/// A key typed in the composer with a 500-item thread open.
#[gpui::bench(fps = 120)]
fn type_in_composer(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    let r = measure(cx, &space, bench::step_type);
    never("type_in_composer", "transcript", r.transcript);
    never("type_in_composer", "sidebar", r.sidebar);
}

/// Switching between two 500-item threads, both shown before.
#[gpui::bench(fps = 120)]
fn switch_thread(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    bench::prepare_switch(cx, &space);
    let pair = (space.selected, space.other);
    cx.bench_renderer(space.space.clone(), move |app, window, cx| bench::step_switch(app, window, cx, pair));
}

/// Opening a 500-item thread not shown before (its replies parsed).
#[gpui::bench(fps = 120)]
fn open_thread(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    let pair = (space.selected, space.other);
    cx.bench_renderer(space.space.clone(), move |app, window, cx| bench::step_open(app, window, cx, pair));
}

/// Scrolling a 500-item thread.
#[gpui::bench(fps = 120)]
fn scroll(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    bench::prepare_scroll(cx, &space);
    let mut turn = 0;
    let r = measure(cx, &space, move |app, window, cx| bench::step_scroll(app, window, cx, &mut turn));
    never("scroll", "sidebar", r.sidebar);
}

/// A key typed into thread search, 2,000 threads in the sidebar.
#[gpui::bench(fps = 120)]
fn search_type(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { threads: 2000, projects: 40, ..Default::default() });
    bench::open_search(cx, &space);
    let r = measure(cx, &space, bench::step_search_type);
    never("search_type", "transcript", r.transcript);
}

/// A re-render with 2,000 threads in the sidebar across 40 projects.
#[gpui::bench(fps = 120)]
fn sidebar_2000(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { threads: 2000, projects: 40, ..Default::default() });
    cx.bench_renderer(space.space.clone(), bench::step_refresh);
}


gpui::bench_group!(benches, idle, spinner, dots_step, stream_long, type_in_composer, switch_thread, open_thread, scroll, sidebar_2000, search_type);
gpui::bench_main!(benches);
