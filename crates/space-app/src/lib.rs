//! `Space` — the Space desktop app.
//!
//! ```text
//! Space [PROJECT_DIR]                 open the window (project defaults to the cwd)
//! Space --smoke "PROMPT" [--plugin ID] [--allow] [--permission-mode ID] [PROJECT_DIR]
//!                                     headless: start an agent, prompt once, print events
//! Space --gallery                     dev: open the component gallery
//! Space --scenario NAME|list [DIR]    dev: boot into a scripted state (stub agent)
//! Space --check-plugins [DIR]         start every bundled plugin, report, exit non-zero on failure
//! Space --version                     print the version
//! ```
//!
//! The app starts the agent plugin (`claude-agent`, or `SPACE_AGENT=<plugin id>`) on launch and
//! opens an empty thread. Env: `SPACE_AUTOPROMPT="..."` sends that prompt in the first
//! thread; `SPACE_PLUGIN_DIRS` overrides the bundled plugin roots; `SPACE_SETTINGS` overrides
//! the settings file (`~/.space/settings.json`); `SPACE_SERVER_DIR` runs the shared server in
//! that folder instead of Space's own (to try it alongside the real one). Dev: `SPACE_SCRIPT=file`
//! replays input commands (see `devscript`).

mod app;
mod cli;
mod attach;
mod check;
mod find;
mod fit;
mod idle;
mod images;
mod jump;
mod native_edit;
#[cfg(feature = "dev")]
mod dev;
#[cfg(feature = "dev")]
mod devscript;
mod drafts;
mod notify;
mod persist;
mod phone;
mod queue;
mod recall;
#[cfg(feature = "dev")]
mod reload;
mod rewind;
#[cfg(feature = "dev")]
mod scenarios;
mod search;
mod select;
mod settings;
mod share;
mod side_chat;
mod single;
mod slash;
mod swipe;
mod terminal;
mod terminal_view;
mod text_prompt;
mod paste;
mod diff;
mod git;
mod branches;
mod changes;
mod gh;
mod repo;
mod repo_state;
mod files;
mod files_view;
mod open_in;
mod pane;
mod pin;
mod quote;
mod regions;
mod rename;
mod threads;
mod update;
mod trajectory;
mod view;

#[cfg(feature = "dev")]
pub mod bench;
#[cfg(feature = "dev")]
mod hangs;

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result};
use space_core::smoke::{self, SmokeOptions};
use space_core::{DiscoveryOptions, HostOptions};

use crate::app::{Launch, Options, SeedThread};

struct Args {
    project_dir: PathBuf,
    /// No folder came with the launch (opened from Spotlight, the Dock or Finder, which start
    /// apps in `/`): `project_dir` is the home folder until the saved threads say which folder
    /// was used last.
    no_folder: bool,
    smoke: Option<String>,
    plugin: Option<String>,
    allow: bool,
    permission_mode: Option<String>,
    gallery: bool,
    scenario: Option<String>,
    /// Start every bundled plugin, report, exit (`check.rs`).
    check_plugins: bool,
}

fn parse_args() -> Result<Args> {
    let mut project_dir = None;
    let mut smoke = None;
    let mut plugin = None;
    let mut allow = false;
    let mut permission_mode = None;
    let mut gallery = false;
    let mut scenario = None;
    let mut check_plugins = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--smoke" => smoke = Some(args.next().context("--smoke needs a prompt")?),
            "--plugin" => plugin = Some(args.next().context("--plugin needs an id")?),
            "--allow" => allow = true,
            "--permission-mode" => {
                permission_mode = Some(args.next().context("--permission-mode needs a mode id (e.g. read-only)")?)
            }
            "--gallery" => gallery = true,
            "--check-plugins" => check_plugins = true,
            "-V" | "--version" => {
                println!("Space {}", space_core::build_info::current().version);
                std::process::exit(0);
            }
            "--scenario" => scenario = Some(args.next().context("--scenario needs a name (or `list`)")?),
            "-h" | "--help" => {
                println!(
                    "usage: Space [PROJECT_DIR]\n       Space --smoke PROMPT [--plugin ID] [--allow] [--permission-mode ID] [PROJECT_DIR]\n       \
                     Space --gallery\n       Space --scenario NAME|list [PROJECT_DIR]\n       \
                     Space --check-plugins [PROJECT_DIR]\n       Space --version"
                );
                std::process::exit(0);
            }
            _ if arg.starts_with('-') => anyhow::bail!("unknown flag {arg}"),
            _ => project_dir = Some(PathBuf::from(arg)),
        }
    }
    let project_dir = match project_dir {
        Some(p) => Some(p.canonicalize().with_context(|| format!("project dir {}", p.display()))?),
        // `just run` passes the repo (dx starts the app in its own folder).
        None => match std::env::var_os("SPACE_PROJECT").filter(|p| !p.is_empty()) {
            Some(p) => Some(PathBuf::from(p)),
            // Started from a shell in a folder: that folder. Opened as an app: `/`, no folder.
            None => Some(std::env::current_dir()?).filter(|d| d.parent().is_some()),
        },
    };
    let no_folder = project_dir.is_none();
    let project_dir = project_dir.unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/")));
    Ok(Args { project_dir, no_folder, smoke, plugin, allow, permission_mode, gallery, scenario, check_plugins })
}

/// The `Space` executable: parse the command line, then open the window (or run a check).
pub fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let args = parse_args()?;
    if (args.gallery || args.scenario.is_some()) && !cfg!(feature = "dev") {
        anyhow::bail!("--gallery and --scenario need a build with the `dev` feature");
    }
    // One Space at a time on the real settings and threads: a second one (the installed app
    // while `just run`'s runs, or the other way round) exits, leaving the first where it is.
    // The gallery, scenarios, command-line checks, scripted test windows and other settings
    // files run alongside.
    let own_data = std::env::var_os(settings::SETTINGS_ENV).is_none() && std::env::var_os("SPACE_SCRIPT").is_none();
    let window_app = !args.gallery && args.scenario.is_none() && !args.check_plugins && args.smoke.is_none();
    if own_data && window_app && let Some(pid) = single::running_elsewhere() {
        eprintln!("Space is already running (pid {pid}); switch to it with ⌘Tab or the Dock");
        tracing::info!("Space is already running (pid {pid}): exiting");
        return Ok(());
    }

    // space-core runs on its own tokio runtime; GPUI keeps its own executors.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("space-core")
        .enable_all()
        .build()?;

    #[allow(unused_mut)]
    let mut host_options = HostOptions::for_project(&args.project_dir);
    if args.no_folder {
        // No project was opened: no project plugins (the home folder's `.space/plugins` is the
        // user's, scanned anyway).
        host_options.discovery = DiscoveryOptions::standard(None);
    }
    // Space's folder (plugin approvals, threads) is the settings file's.
    host_options.space_dir = settings::default_path().and_then(|p| Some(p.parent()?.to_path_buf()));
    #[allow(unused_mut)]
    let mut options = Options {
        project_dir: args.project_dir.clone(),
        last_folder: args.no_folder,
        agent: std::env::var("SPACE_AGENT").ok().filter(|s| !s.is_empty()),
        seed: std::env::var("SPACE_AUTOPROMPT")
            .ok()
            .filter(|p| !p.trim().is_empty())
            .map(|p| vec![SeedThread { prompt: Some(p), ..Default::default() }])
            .unwrap_or_default(),
        select: None,
        notify: std::env::var("SPACE_NOTIFY").map_or(true, |v| v != "0"),
        settings_path: settings::default_path(),
        open_settings: false,
        open_trajectory: false,
        open_terminal: false,
        open_files: false,
        open_changes: false,
    };
    #[cfg(feature = "dev")]
    if let Some(name) = &args.scenario {
        if name == "list" {
            println!("{}", scenarios::list());
            return Ok(());
        }
        let scenario = scenarios::resolve(name)?;
        (host_options, options) = scenarios::prepare(&scenario, &args.project_dir)?;
    }

    if args.check_plugins {
        // Nothing is kept: no approvals or threads are written.
        host_options.space_dir = None;
        let (host, _events) = space_core::Host::new(runtime.handle().clone(), host_options);
        let ok = runtime.block_on(check::run(&host, &args.project_dir, options.agent.clone()));
        std::process::exit(if ok { 0 } else { 1 });
    }

    if let Some(prompt) = args.smoke {
        let (host, events) = space_core::Host::new(runtime.handle().clone(), host_options);
        let opts = SmokeOptions {
            plugin_id: args.plugin,
            cwd: args.project_dir,
            prompt,
            allow_permissions: args.allow,
            permission_mode: args.permission_mode,
            timeout: Duration::from_secs(180),
        };
        let state = runtime.block_on(smoke::run(&host, events, opts))?;
        println!("ok: {} transcript item(s)", state.items.len());
        return Ok(());
    }

    // The real Space works on the shared server, which outlives it (quitting leaves agents
    // working); everything else (the gallery, scenarios, test copies, scripts) on a private one
    // inside this process, which ends with it.
    // `SPACE_SERVER_DIR`: a shared server in that folder instead (to try it without touching
    // Space's own folder).
    // The real Space logs its hangs (scenarios, galleries and test copies don't).
    #[cfg(feature = "dev")]
    if let Some(dir) = host_options.space_dir.clone().filter(|_| own_data && window_app && !args.gallery) {
        hangs::log_to(dir);
    }
    let test_server = std::env::var_os("SPACE_SERVER_DIR").filter(|d| !d.is_empty()).map(std::path::PathBuf::from);
    let shared_dir = test_server.or_else(|| host_options.space_dir.clone().filter(|_| own_data && window_app));
    let (host, events) = match shared_dir {
        Some(dir) => runtime.block_on(space_client::connect_shared(&dir, &args.project_dir, args.no_folder))?,
        None => {
            let (core, core_events) = space_core::Host::new(runtime.handle().clone(), host_options);
            runtime.block_on(space_client::start_private(core, core_events))?
        }
    };

    let launch = if args.gallery { Launch::Gallery } else { Launch::App(options) };
    app::run(host, events, launch);
    drop(runtime);
    Ok(())
}
