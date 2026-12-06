//! Benchmark fixtures (`benches/`): Space's real window, offscreen, on GPUI's benchmark platform.
//!
//! The window is the one Space opens (`app::open_main_window`), with the app's setup
//! (`app::init`), drawn through the real Metal renderer and shaped with the real text system. It
//! runs on a private host with no plugins (no agent, no store): threads are built by applying
//! session events directly, as the event pump would, so every run draws exactly the same thing.
//! Icons don't load (GPUI's benchmark app has no asset source), so their rasterization isn't
//! measured; text, layout and everything else is.
//!
//! Each `step_*` function is one iteration of a scenario: it changes what a user or the agent
//! would, and notifies as the app does. `gpui::BenchAppContext::bench_renderer` then delivers the
//! frames that change asks for and measures them.

use std::path::PathBuf;

use gpui::*;
use space_core::session::{ToolCallInfo, ToolStatus};
use space_core::{DiscoveryOptions, HostOptions, SessionEvent};

pub use crate::app::SpaceApp;
use crate::regions::Kind;
use crate::app::Options;

/// Every benchmark window is this size, so frames are comparable.
pub const WINDOW: Size<Pixels> = Size { width: px(1440.), height: px(900.) };

/// What a benchmark window shows.
#[derive(Debug, Clone)]
pub struct Fixture {
    /// Threads in the sidebar (each with a short transcript), across `projects` folders.
    pub threads: usize,
    pub projects: usize,
    /// Transcript items in the selected thread (user messages, replies, thoughts, tool calls).
    pub items: usize,
    /// The selected thread is working: a turn running, a command in it running (its spinner);
    /// streamed text starts a reply after it.
    pub running: bool,
}

impl Default for Fixture {
    fn default() -> Self {
        Fixture { threads: 30, projects: 4, items: 40, running: false }
    }
}

/// Space's window in a benchmark, and what keeps its host alive.
pub struct BenchSpace {
    pub space: Entity<SpaceApp>,
    pub window: AnyWindowHandle,
    /// Thread keys: the selected one (with `Fixture::items`) and another as big, to switch to.
    pub selected: u64,
    pub other: u64,
    _runtime: tokio::runtime::Runtime,
    dir: PathBuf,
}

impl Drop for BenchSpace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Open Space's window on `cx` showing `fixture`, settled (nothing pending).
pub fn open(cx: &mut BenchAppContext, fixture: &Fixture) -> BenchSpace {
    let dir = std::env::temp_dir().join(format!("space-bench-{}", std::process::id()));
    let projects: Vec<PathBuf> = (0..fixture.projects.max(1)).map(|i| dir.join(format!("project-{i:02}"))).collect();
    for p in &projects {
        std::fs::create_dir_all(p).expect("making a fixture folder");
    }
    // The host: private, no plugins, nothing kept on disk.
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("space-bench").enable_all().build().expect("a runtime");
    let mut host_options = HostOptions::for_project(&projects[0]);
    host_options.discovery = DiscoveryOptions { bundled_roots: Vec::new(), user_root: None, project_root: None };
    host_options.space_dir = None;
    let (core, core_events) = space_core::Host::new(runtime.handle().clone(), host_options);
    let (host, events) = runtime.block_on(space_client::start_private(core, core_events)).expect("a private host");
    let options = Options {
        project_dir: projects[0].clone(),
        last_folder: false,
        agent: None,
        seed: Vec::new(),
        select: None,
        notify: false,
        settings_path: None,
        open_settings: false,
        open_trajectory: false,
        open_terminal: false,
        open_files: false,
        open_changes: false,
    };
    let (_clicks_tx, clicks) = futures::channel::mpsc::unbounded();
    let (window, space) = cx.update(|cx| {
        crate::app::init(cx);
        let window_options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Point::default(), size: WINDOW })),
            titlebar: Some(TitlebarOptions { title: Some("Space".into()), appears_transparent: true, traffic_light_position: Some(point(px(13.), px(11.))) }),
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        let (window, space) = crate::app::open_main_window(window_options, host, events, options, clicks, cx);
        // Active, so frames aren't held to the inactive-window rate.
        let _ = window.update(cx, |_, window, _| window.activate_window());
        (window, space)
    });
    cx.run_until_idle();

    let (selected, other) = cx.update(|cx| {
        window
            .update(cx, |_, window, cx| {
                space.update(cx, |app, cx| {
                    let mut rng = Lcg(0x5eed);
                    for i in 0..fixture.threads {
                        let key = app.add_thread(projects[i % projects.len()].clone());
                        for e in transcript(&mut rng, 6, i) {
                            apply(app, key, &e);
                        }
                    }
                    let other = app.add_thread(projects[0].clone());
                    for e in transcript(&mut rng, fixture.items, 9_000) {
                        apply(app, other, &e);
                    }
                    let selected = app.add_thread(projects[0].clone());
                    for e in transcript(&mut rng, fixture.items, 9_001) {
                        apply(app, selected, &e);
                    }
                    if fixture.running {
                        apply(app, selected, &SessionEvent::UserMessage { text: "Keep going.".into(), quote: None, attachments: Vec::new(), images: Vec::new(), texts: Vec::new(), at_ms: None, id: None, steered: false });
                        apply(app, selected, &SessionEvent::TurnStarted);
                        // Working, nothing streaming yet: a command running (its spinner).
                        apply(app, selected, &SessionEvent::ToolCall(ToolCallInfo {
                            id: "running".into(),
                            title: "bash: cargo test".into(),
                            kind: "execute".into(),
                            status: ToolStatus::InProgress,
                            output: String::new(),
                            locations: Vec::new(),
                            blocked: None,
                            held: None,
                            subagent: false,
                        }));
                    }
                    // The selected thread's session, so events reach it as the host's do.
                    app.session_threads.insert(BENCH_SESSION.into(), selected);
                    app.select_thread(selected, window, cx);
                    cx.notify();
                    (selected, other)
                })
            })
            .expect("the benchmark window is open")
    });
    settle(cx);
    BenchSpace { space, window, selected, other, _runtime: runtime, dir }
}

/// Let what opening started finish before anything is measured: the replies' markdown parses in
/// the background and lands a frame or two later (later on a slower or busier machine). Ready
/// tasks, in-flight background work and the frames they ask for run until none are left
/// (`run_until_idle`: it doesn't wait for timers not yet due, like the dots' ticker); then a
/// 100 ms round must pass without the transcript rendering, else again, up to 3 s. Criterion
/// runs a scenario's setup again for every sample, so this is paid ~12 times per scenario.
fn settle(cx: &mut BenchAppContext) {
    const ROUND: std::time::Duration = std::time::Duration::from_millis(100);
    for _ in 0..30 {
        cx.run_until_idle();
        let before = renders().transcript;
        let done = std::rc::Rc::new(std::cell::Cell::new(false));
        let timer = cx.background_executor().timer(ROUND);
        let flag = done.clone();
        cx.foreground_executor()
            .spawn(async move {
                timer.await;
                flag.set(true);
            })
            .detach();
        cx.run_until(|| done.get().then_some(()));
        cx.run_until_idle();
        if renders().transcript == before {
            break;
        }
    }
}

/// A session event into thread `key`, as the event pump applies it.
fn apply(app: &mut SpaceApp, key: u64, event: &SessionEvent) {
    if let Some(thread) = app.thread_mut(key) {
        thread.apply(event);
        if matches!(event, SessionEvent::UserMessage { .. }) && thread.last_sent_ms == 0 {
            thread.last_sent_ms = crate::app::now_ms();
        }
    }
}

/// The selected thread's session id in a fixture.
const BENCH_SESSION: &str = "bench-session";

/// One iteration: the agent streams a word into the selected thread's reply, through the event
/// pump's own path (`SpaceApp::host_events`).
///
/// The animation clock is paused and steps one 120 Hz frame per iteration, so the stream reveal
/// shows the same text each run, whatever the machine's speed (it would otherwise follow the wall
/// clock, and the instruction count with it). Changed in place: `AnimationClock::update` would
/// redraw every window.
///
/// Every [`REPLY_WORDS`] words a tool call finishes and a new reply begins, so a word lands in a reply of the
/// same length on average however many iterations the run takes (in one ever-growing reply, the
/// count would follow the iterations Criterion chose, and so the machine).
pub fn step_stream_word(app: &mut SpaceApp, _: &mut Window, cx: &mut Context<SpaceApp>, words: &mut u32) {
    let clock = cx.global_mut::<space_ui::clock::AnimationClock>();
    if !clock.is_paused() {
        clock.pause();
    }
    clock.step(std::time::Duration::from_secs_f64(1. / 120.));
    let session = |event| space_core::HostEvent::Session { session_id: BENCH_SESSION.into(), event };
    let mut batch = Vec::new();
    *words += 1;
    if (*words).is_multiple_of(REPLY_WORDS) {
        // A finished tool call: the words after it are a new reply, in the same turn.
        batch.push(session(SessionEvent::ToolCall(ToolCallInfo {
            id: format!("read-{words}"),
            title: "Read src/lib.rs".into(),
            kind: "read".into(),
            status: ToolStatus::Completed,
            output: String::new(),
            locations: Vec::new(),
            blocked: None,
            held: None,
            subagent: false,
        })));
    }
    batch.push(session(SessionEvent::AgentText { text: " and then".into() }));
    app.host_events(batch, cx);
}

/// The words in each streamed reply (see [`step_stream_word`]).
pub const REPLY_WORDS: u32 = 64;

/// One iteration: the sidebar redraws on its own, as a working thread's dots step does.
pub fn step_sidebar_tick(app: &mut SpaceApp, _: &mut Window, cx: &mut Context<SpaceApp>) {
    let sidebar = app.regions().sidebar.clone();
    sidebar.update(cx, |_, cx| cx.notify());
}

/// One iteration: nothing changes; the frames that run anyway (animation) are measured.
pub fn step_nothing(_: &mut SpaceApp, _: &mut Window, _: &mut Context<SpaceApp>) {}

/// One iteration: a full re-render of an unchanged window.
pub fn step_refresh(_: &mut SpaceApp, _: &mut Window, cx: &mut Context<SpaceApp>) {
    cx.notify();
}

/// One iteration: a character typed into the composer. The text stays on one line (it starts
/// over at 40 characters): a composer that grows a line rightly re-lays out the transcript above
/// it, and that's not what's measured here.
pub fn step_type(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>) {
    let input = app.input.clone();
    input.update(cx, |s, cx| {
        let mut text = s.value().to_string();
        if text.len() >= 40 {
            text.clear();
        }
        text.push('a');
        s.set_value(text, window, cx);
    });
}

/// Open thread search on `space` (its field focused), as ⌘F in the sidebar does.
pub fn open_search(cx: &mut BenchAppContext, space: &BenchSpace) {
    let entity = space.space.clone();
    cx.update(|cx| {
        let _ = space.window.update(cx, |_, window, cx| entity.update(cx, |app, cx| app.open_search(None, window, cx)));
    });
    settle(cx);
}

/// One iteration: a character typed into thread search (it starts over at 20 characters).
pub fn step_search_type(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>) {
    let Some(input) = app.search.as_ref().map(|s| s.input.clone()) else { return };
    input.update(cx, |s, cx| {
        let mut text = s.value().to_string();
        if text.len() >= 20 {
            text.clear();
        }
        text.push('a');
        s.set_value(text, window, cx);
    });
}

/// One iteration: switch between the two big threads.
pub fn step_switch(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>, bench: (u64, u64)) {
    let next = if app.selected == Some(bench.0) { bench.1 } else { bench.0 };
    app.select_thread(next, window, cx);
}

/// One iteration: open the other big thread as if never shown, its replies' text views made
/// (and their markdown parsed) again.
pub fn step_open(app: &mut SpaceApp, window: &mut Window, cx: &mut Context<SpaceApp>, bench: (u64, u64)) {
    let next = if app.selected == Some(bench.0) { bench.1 } else { bench.0 };
    app.forget_replies(next);
    app.select_thread(next, window, cx);
}

/// Show both threads of [`step_switch`] once, so measuring sees only switches back to a thread
/// shown before (the first sight is [`step_open`]'s).
pub fn prepare_switch(cx: &mut BenchAppContext, space: &BenchSpace) {
    let pair = (space.selected, space.other);
    for _ in 0..2 {
        let entity = space.space.clone();
        cx.update(|cx| {
            let _ = space.window.update(cx, |_, window, cx| entity.update(cx, |app, cx| step_switch(app, window, cx, pair)));
        });
        settle(cx);
    }
}

/// Scroll once through what [`step_scroll`] covers, frame by frame, so every reply it shows has been
/// laid out (and its markdown parsed) before measuring: a first sight costs more, and a run with
/// fewer iterations (a slower or busier machine) would otherwise count more of them.
pub fn prepare_scroll(cx: &mut BenchAppContext, space: &BenchSpace) {
    let mut turn = 0;
    for _ in 0..SCROLL_CYCLE {
        let entity = space.space.clone();
        cx.update(|cx| {
            let _ = space.window.update(cx, |_, window, cx| entity.update(cx, |app, cx| step_scroll(app, window, cx, &mut turn)));
        });
        cx.run_until_idle();
    }
    settle(cx);
}

/// Steps up before [`step_scroll`] goes back to the bottom.
const SCROLL_CYCLE: u32 = 20;

/// One iteration: the wheel scrolls the transcript up a step (back to the bottom every 20), as
/// GPUI's list does it: it moves and notifies the view it's in, the transcript region.
pub fn step_scroll(app: &mut SpaceApp, _: &mut Window, cx: &mut Context<SpaceApp>, turn: &mut u32) {
    *turn += 1;
    if (*turn).is_multiple_of(SCROLL_CYCLE) {
        app.transcript_scroll.jump_to_bottom();
    } else {
        app.transcript_scroll.state().scroll_by(px(-60.));
    }
    app.regions().transcript_changed(cx);
}

/// A transcript of `items` items, the same for the same `rng` and `salt`: user messages, then
/// replies with markdown (paragraphs, lists, code), thoughts and tool calls, as real turns look.
fn transcript(rng: &mut Lcg, items: usize, salt: usize) -> Vec<SessionEvent> {
    let mut events = Vec::new();
    let mut made = 0;
    let mut turn = 0;
    while made < items {
        turn += 1;
        events.push(SessionEvent::UserMessage {
            text: format!("Turn {turn} of thread {salt}: {}", sentence(rng, 14)),
            quote: None,
            attachments: Vec::new(),
            images: Vec::new(),
            texts: Vec::new(),
            at_ms: None,
            id: Some(format!("m{salt}-{turn}")),
            steered: false,
        });
        events.push(SessionEvent::TurnStarted);
        made += 1;
        if made < items {
            events.push(SessionEvent::AgentThought { text: sentence(rng, 30) });
            made += 1;
        }
        if made < items {
            let id = format!("t{salt}-{turn}");
            events.push(SessionEvent::ToolCall(ToolCallInfo {
                id: id.clone(),
                title: format!("bash: cargo test -p crate{}", rng.next() % 9),
                kind: "execute".into(),
                status: ToolStatus::Completed,
                output: (0..8).map(|_| sentence(rng, 9)).collect::<Vec<_>>().join("\n"),
                locations: Vec::new(),
                blocked: None,
                held: None,
                subagent: false,
            }));
            made += 1;
        }
        if made < items {
            events.push(SessionEvent::AgentText { text: reply(rng) });
            made += 1;
        }
        events.push(SessionEvent::turn_ended("end_turn"));
    }
    events
}

fn reply(rng: &mut Lcg) -> String {
    let mut text = String::new();
    for _ in 0..2 {
        text.push_str(&sentence(rng, 40));
        text.push_str("\n\n");
    }
    for i in 0..4 {
        text.push_str(&format!("{}. **{}** {}\n", i + 1, word(rng), sentence(rng, 12)));
    }
    text.push_str("\n```rust\nfn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {\n    div().size_full().child(self.title.clone())\n}\n```\n\n");
    text.push_str(&sentence(rng, 25));
    text
}

fn sentence(rng: &mut Lcg, words: usize) -> String {
    let mut s: String = (0..words).map(|_| word(rng)).collect::<Vec<_>>().join(" ");
    s.push('.');
    s
}

fn word(rng: &mut Lcg) -> &'static str {
    const WORDS: &[&str] = &[
        "the", "thread", "renders", "layout", "frame", "agent", "streams", "a", "reply", "with", "markdown", "and", "code", "blocks", "while", "sidebar",
        "lists", "projects", "window", "budget", "text", "shapes", "glyphs", "into", "lines", "server", "keeps", "sessions", "open", "tool", "calls", "run",
    ];
    WORDS[(rng.next() % WORDS.len() as u64) as usize]
}

/// A tiny deterministic generator (no `rand` dependency): the same seed, the same fixture.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

// ----- how often each part of the window renders (dev builds) ---------------------------------

thread_local! {
    static RENDERS: std::cell::Cell<Renders> = const { std::cell::Cell::new(Renders { root: 0, sidebar: 0, transcript: 0, composer: 0 }) };
}

/// How many times the app's root and each region rendered since [`reset_renders`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Renders {
    pub root: usize,
    pub sidebar: usize,
    pub transcript: usize,
    pub composer: usize,
}

pub fn renders() -> Renders {
    RENDERS.with(|r| r.get())
}

pub fn reset_renders() {
    RENDERS.with(|r| r.set(Renders::default()));
}

pub(crate) fn count_root_render() {
    RENDERS.with(|r| r.set(Renders { root: r.get().root + 1, ..r.get() }));
}

pub(crate) fn count_render(kind: Kind) {
    RENDERS.with(|r| {
        let mut n = r.get();
        match kind {
            Kind::Sidebar => n.sidebar += 1,
            Kind::Transcript => n.transcript += 1,
            Kind::Composer => n.composer += 1,
        }
        r.set(n);
    });
}
