//! Space's real window, offscreen, measured frame by frame (`just perf`; docs/performance.md).
//!
//! Each benchmark opens the window on a fixture (`space_app::bench`), then measures one kind of
//! change per iteration: the frames it asks for are drawn through the real renderer and timed.
//! The report after each one has draw-time percentiles, frames over the 120 Hz budget, CPU
//! instructions and allocations per iteration.

use gpui::BenchAppContext;
use space_app::bench::{self, Fixture};

/// A thread working with nothing streaming: what one spinner frame costs.
#[gpui::bench(fps = 120)]
fn spinner(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { running: true, ..Default::default() });
    cx.bench_renderer(space.space.clone(), bench::step_nothing);
}

/// A word streamed into a 500-item thread's reply.
#[gpui::bench(fps = 120)]
fn stream_long(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, running: true, ..Default::default() });
    cx.bench_renderer(space.space.clone(), bench::step_stream_word);
}

/// A key typed in the composer with a 500-item thread open.
#[gpui::bench(fps = 120)]
fn type_in_composer(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    cx.bench_renderer(space.space.clone(), bench::step_type);
}

/// Switching between two 500-item threads.
#[gpui::bench(fps = 120)]
fn switch_thread(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    let pair = (space.selected, space.other);
    cx.bench_renderer(space.space.clone(), move |app, window, cx| bench::step_switch(app, window, cx, pair));
}

/// Scrolling a 500-item thread.
#[gpui::bench(fps = 120)]
fn scroll(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { items: 500, ..Default::default() });
    let mut turn = 0;
    cx.bench_renderer(space.space.clone(), move |app, window, cx| bench::step_scroll(app, window, cx, &mut turn));
}

/// A re-render with 2,000 threads in the sidebar across 40 projects.
#[gpui::bench(fps = 120)]
fn sidebar_2000(cx: &mut BenchAppContext) {
    let space = bench::open(cx, &Fixture { threads: 2000, projects: 40, ..Default::default() });
    cx.bench_renderer(space.space.clone(), bench::step_refresh);
}


gpui::bench_group!(benches, spinner, stream_long, type_in_composer, switch_thread, scroll, sidebar_2000);
gpui::bench_main!(benches);
