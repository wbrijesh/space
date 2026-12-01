//! `space-server --space-dir <dir> --project <dir> [--no-folder]`: the shared Space server, run by
//! the keeper (see `space_server::keeper_host`). It takes over what the server before it left
//! running, then serves apps on `<dir>/server.sock` until told to quit. Its menu bar item says
//! what it's doing and has Open Space and Quit Server….

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use space_core::{DiscoveryOptions, Host, HostOptions};
use space_server::awake;
use space_server::keeper_host::{self, Paths};
use space_server::menubar::{Action, Menu};
use space_core::remote::{UpdateKind, UpdateStage};
use space_server::updates::Updater;
use space_server::{Apply, Options, Server};
use tokio::sync::mpsc;

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();
    let mut args = std::env::args().skip(1);
    let server_args: Vec<String> = std::env::args().skip(1).collect();
    let (mut space_dir, mut project, mut no_folder) = (None, None, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--space-dir" => space_dir = args.next().map(PathBuf::from),
            "--project" => project = args.next().map(PathBuf::from),
            "--no-folder" => no_folder = true,
            other => anyhow::bail!("unknown argument `{other}`"),
        }
    }
    let space_dir = space_dir.context("--space-dir is required")?;
    let project = project.or_else(dirs::home_dir).context("no project folder")?;
    let rt = tokio::runtime::Builder::new_multi_thread().thread_name("space-server").enable_all().build()?;
    let menu = Arc::new(Mutex::new(Menu::default()));
    let (actions_tx, actions) = mpsc::unbounded_channel();
    // The server on the runtime; AppKit (the menu bar) on this, the main, thread.
    {
        let menu = menu.clone();
        std::thread::spawn(move || {
            let code = match rt.block_on(run(space_dir, project, no_folder, server_args, menu, actions)) {
                Ok(()) => 0,
                Err(e) => {
                    tracing::error!("{e:#}");
                    1
                }
            };
            std::process::exit(code);
        });
    }
    space_server::menubar::run(menu, actions_tx)
}

async fn run(space_dir: PathBuf, project: PathBuf, no_folder: bool, server_args: Vec<String>, menu: Arc<Mutex<Menu>>, mut actions: mpsc::UnboundedReceiver<Action>) -> Result<()> {
    let paths = Paths::new(&space_dir);
    let (keeper, welcome, pipes) = keeper_host::connect_keeper(&space_dir).await?;
    tracing::info!("server {} ({}) under keeper {}, {} agent(s) to take over", std::process::id(), space_core::build_info::current().version, welcome.pid, pipes.len());
    let mut options = HostOptions::for_project(&project);
    if no_folder {
        options.discovery = DiscoveryOptions::standard(None);
    }
    options.space_dir = Some(space_dir.clone());
    options.keeper = Some(keeper.clone());
    let (host, events) = Host::new(tokio::runtime::Handle::current(), options);
    let quit_keeper = keeper.clone();
    // Space turned lid-closed sleep off: Quit Server (from the menu or an app) turns it back on.
    let lid_applied = Arc::new(AtomicBool::new(false));
    let lid_on_quit = lid_applied.clone();
    let server = Server::start(
        host,
        events,
        Options {
            sessions_file: Some(paths.sessions.clone()),
            config_file: Some(paths.config.clone()),
            on_quit: Some(Box::new(move || {
                if lid_on_quit.swap(false, Ordering::SeqCst)
                    && let Err(e) = awake::set_lid_closed(false)
                {
                    tracing::warn!("letting the lid sleep the computer again: {e}");
                }
                quit_keeper.quit()
            })),
            pid: std::process::id(),
        },
    );
    server.apply_saved_config().await;
    server.adopt(pipes).await;
    let updater = Updater::new(server.clone(), keeper.clone(), space_dir.clone(), server_args);
    {
        let updater = updater.clone();
        server.on_apply(move |apply| {
            tokio::spawn(updater.clone().apply(apply));
        });
    }
    tokio::spawn(updater.clone().watch());
    tokio::spawn(updater.clone().check_phone_returns());
    // Stay Awake, as it was left.
    let mut stay = awake::Awake::default();
    stay.set(server.stay_awake());
    menu.lock().unwrap().stay_awake = server.stay_awake();
    // Even With Lid Closed, as it was left (the sudoers rule makes this silent).
    let lid = |on: bool, lid_applied: &AtomicBool| -> bool {
        match awake::set_lid_closed(on) {
            Ok(()) => {
                lid_applied.store(on, Ordering::SeqCst);
                on
            }
            Err(e) => {
                tracing::warn!("switching lid-closed sleep: {e}");
                lid_applied.load(Ordering::SeqCst)
            }
        }
    };
    if server.stay_awake() && server.lid_closed() {
        let on = tokio::task::spawn_blocking({
            let lid_applied = lid_applied.clone();
            move || lid(true, &lid_applied)
        })
        .await
        .unwrap_or(false);
        menu.lock().unwrap().lid_closed = on;
    } else {
        menu.lock().unwrap().lid_closed = server.lid_closed();
    }
    tokio::spawn(keep_menu_current(server.clone(), menu.clone()));
    {
        let server = server.clone();
        tokio::spawn(async move {
            while let Some(action) = actions.recv().await {
                match action {
                    Action::OpenSpace => open_app(&space_dir),
                    Action::QuitServer => server.quit().await,
                    Action::UpdateWhenIdle => {
                        tokio::spawn(updater.clone().apply(Apply { when_idle: true, from_phone: false }));
                    }
                    Action::UpdateNow => {
                        tokio::spawn(updater.clone().apply(Apply { when_idle: false, from_phone: false }));
                    }
                    Action::StayAwake(on) => {
                        stay.set(on);
                        server.set_stay_awake(on);
                        menu.lock().unwrap().stay_awake = stay.is_on();
                        // Even With Lid Closed goes with it (and is kept for next time).
                        if server.lid_closed() {
                            let lid_applied = lid_applied.clone();
                            tokio::task::spawn_blocking(move || lid(on, &lid_applied)).await.ok();
                        }
                    }
                    Action::LidClosed(on) => {
                        let applied = lid_applied.clone();
                        let done = tokio::task::spawn_blocking(move || {
                            let lid_applied = applied;
                            if on {
                                match awake::enable_lid_closed() {
                                    Ok(()) => {
                                        lid_applied.store(true, Ordering::SeqCst);
                                        Ok(())
                                    }
                                    Err(e) => Err(e),
                                }
                            } else if lid(false, &lid_applied) {
                                Err(Some("couldn't switch it back".to_string()))
                            } else {
                                Ok(())
                            }
                        })
                        .await
                        .unwrap_or(Err(None));
                        match done {
                            Ok(()) => {
                                server.set_lid_closed(on);
                                menu.lock().unwrap().lid_closed = on;
                            }
                            Err(why) => {
                                if let Some(why) = why {
                                    tracing::warn!("Even With Lid Closed: {why}");
                                }
                                menu.lock().unwrap().lid_closed = lid_applied.load(Ordering::SeqCst);
                            }
                        }
                    }
                }
            }
        });
    }
    // The keeper gone means everything is gone: so is this server.
    let mut connected = keeper.connected();
    let listening = Arc::clone(&server).listen(&paths.server_socket);
    tokio::select! {
        result = listening => result,
        _ = connected.wait_for(|c| !*c) => {
            tracing::info!("the keeper connection ended; stopping");
            server.host().flush_saves(space_server::FLUSH_TIMEOUT).await;
            Ok(())
        }
    }
}

/// The menu bar item's lines, each second.
async fn keep_menu_current(server: Arc<Server>, menu: Arc<Mutex<Menu>>) {
    let started = Instant::now();
    let build = space_core::build_info::current();
    let name = if build.is_release() { format!("Space {}", build.version) } else { format!("Space {} · Development", build.version) };
    loop {
        let working = server.working();
        let terminals = server.host().terminal_list().await.map(|t| t.len()).unwrap_or(0);
        let mut status = vec![format!("Up {}", uptime(started.elapsed()))];
        let plural = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        if working > 0 {
            status.push(format!("{} working", plural(working, "thread", "threads")));
        }
        if terminals > 0 {
            status.push(plural(terminals, "terminal", "terminals"));
        }
        let stops = match (working, terminals) {
            (0, 0) => None,
            (w, 0) => Some(format!("{} working", plural(w, "thread", "threads"))),
            (0, t) => Some(plural(t, "terminal", "terminals")),
            (w, t) => Some(format!("{} working and {}", plural(w, "thread", "threads"), plural(t, "terminal", "terminals"))),
        };
        let mut lines = vec![name.clone(), status.join(" · ")];
        let mut actions = Vec::new();
        if let Some(update) = server.state().update {
            let v = &update.version;
            match (update.stage, update.kind) {
                (UpdateStage::Getting, _) => lines.push(if build.is_release() { format!("Downloading Space {v}…") } else { format!("Building Space {v}…") }),
                (UpdateStage::Failed, _) => lines.push(update.error.clone().unwrap_or_else(|| format!("Space {v} couldn't be readied"))),
                (UpdateStage::Ready, Some(UpdateKind::App)) => actions.push((format!("Space {v} is ready · Relaunch"), Action::UpdateNow)),
                (UpdateStage::Ready, Some(UpdateKind::Server)) => actions.push((format!("Space {v} is ready · Restart (nothing stops)"), Action::UpdateNow)),
                (UpdateStage::Ready, _) if update.waiting_for_idle => lines.push(format!("Space {v} restarts when every thread is done")),
                (UpdateStage::Ready, _) => {
                    lines.push(format!("Space {v} is ready (restarts agents)"));
                    actions.push(("Restart when idle".into(), Action::UpdateWhenIdle));
                    actions.push(("Restart now".into(), Action::UpdateNow));
                }
            }
        }
        {
            let mut m = menu.lock().unwrap();
            m.lines = lines;
            m.update = actions;
            m.stops = stops;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// "3 h 12 min", "12 min", "40 s".
fn uptime(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// Open Space: the current build's app (the one updates switched to), else the one this server
/// came with.
fn open_app(space_dir: &Path) {
    let current = std::fs::read_to_string(space_dir.join("builds").join("current")).ok().map(|p| PathBuf::from(p.trim())).filter(|p| p.is_dir());
    let Some(app) = current.or_else(app_bundle) else {
        tracing::warn!("no Space app found beside this server");
        return;
    };
    if let Err(e) = std::process::Command::new("/usr/bin/open").arg(&app).spawn() {
        tracing::warn!("opening {}: {e}", app.display());
    }
}

fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    // Space.app/Contents/Helpers/space-server
    if dir.ends_with("Contents/Helpers") {
        return dir.parent()?.parent().map(Path::to_path_buf);
    }
    Some(dir.join("Space.app")).filter(|p| p.is_dir())
}
