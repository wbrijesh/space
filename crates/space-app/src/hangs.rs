//! The hang monitor (docs/performance.md, In the app): GPUI's profiler watches the main thread
//! from a thread of its own, and every stretch it finds blocked (one piece of work over
//! [`THRESHOLD`], or a frame that took over [`SLOW_FRAME`]) is appended to `logs/hangs.log` in
//! Space's folder, with what took the time. Only for the real Space (scenarios and test copies
//! log nothing), and only in builds with the profiler (the `dev` feature, as self-hosted ones).

use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use gpui::App;
use gpui::profiler::hang::{HangIncident, HangMonitorConfig, HangTrigger};
use gpui::profiler::journal::ForegroundEvent;

/// One piece of main-thread work this long is a hang.
const THRESHOLD: Duration = Duration::from_millis(150);
/// A frame whose work took this long is logged as slow (three missed frames at 60 Hz).
const SLOW_FRAME: Duration = Duration::from_millis(50);

static LOG: OnceLock<PathBuf> = OnceLock::new();

/// Log hangs to `<space_dir>/logs/hangs.log` once the app starts (set before it does).
pub(crate) fn log_to(space_dir: PathBuf) {
    let _ = LOG.set(space_dir.join("logs").join("hangs.log"));
}

/// Start the monitor, if a log was chosen (or `SPACE_HANG_LOG=<file>` names one, for checks).
pub(crate) fn start(cx: &mut App) {
    let chosen = std::env::var_os("SPACE_HANG_LOG").filter(|p| !p.is_empty()).map(PathBuf::from);
    let Some(path) = chosen.or_else(|| LOG.get().cloned()) else { return };
    let config = HangMonitorConfig { threshold: THRESHOLD, frame_budget: SLOW_FRAME, interval: Duration::from_secs(1) };
    let started = cx.start_hang_monitor(config, move |poll| {
        if poll.incidents.is_empty() {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
        for incident in &poll.incidents {
            let _ = writeln!(file, "{}", line(incident));
        }
    });
    if let Err(e) = started {
        tracing::warn!("hang monitor: {e}");
    }
}

/// One incident as a line: when, why, how long, and the work that took the longest.
fn line(incident: &HangIncident) -> String {
    let stall = incident.contributors.iter().map(|e| e.duration()).max().unwrap_or_default();
    let why = match incident.trigger {
        HangTrigger::Threshold => "hang",
        HangTrigger::LateFrame => "slow frame",
        HangTrigger::BlockingWork => "blocked",
    };
    let what: Vec<String> = incident.contributors.iter().take(3).map(describe).collect();
    let when = chrono_free_now();
    format!("{when} {why} {} ms{}: {}", stall.as_millis(), if incident.during_active_use { " (in use)" } else { "" }, what.join("; "))
}

fn describe(event: &ForegroundEvent) -> String {
    let ms = event.duration().as_millis();
    match event {
        ForegroundEvent::TaskPoll(t) => format!("task {}:{} {ms} ms", t.location.file(), t.location.line()),
        ForegroundEvent::Action(a) => format!("action {} {ms} ms", a.name),
        ForegroundEvent::Input(i) => format!("input {} {ms} ms", i.kind),
        ForegroundEvent::Draw(f) => format!("draw {ms} ms ({} invalidations)", f.invalidations),
        ForegroundEvent::View(v) => format!("view {} {:?} {ms} ms", v.name, v.phase),
        ForegroundEvent::Present(_) => format!("present {ms} ms"),
        ForegroundEvent::SmallPolls(_) => format!("small tasks {ms} ms"),
    }
}

/// Seconds since the epoch, UTC (the log is read by people and scripts alike).
fn chrono_free_now() -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{}.{:03}", now.as_secs(), now.subsec_millis())
}
