//! `space`: Space from a terminal.
//!
//!   space [FOLDER] [PROMPT…]   a new thread in FOLDER (default: here); PROMPT is sent
//!   space [FOLDER] -r          pick one of FOLDER's threads and open it
//!   space status               what's running and what's waiting on you
//!   space quit                 quit Space, its server, agents and terminals
//!
//! Text piped in goes with the message as a paste. It talks to the Space server (started if it
//! isn't running), which hands what to open to the app (opened if it isn't): see
//! `space_core::remote`'s `cli.*` requests.

mod help;
mod install;
mod server;
mod style;
mod target;

use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use clap::builder::styling::{AnsiColor, Effects, Styles};
use clap::{CommandFactory as _, FromArgMatches as _, Parser, Subcommand, ValueHint};
use space_core::remote::{self, FolderThread, OpenRequest, ServerStatus};

use crate::server::Server;
use crate::style::{bold, dim, green, yellow};

/// Piped text larger than this is refused (a paste this big belongs in a file).
const MAX_PASTE: usize = 4 << 20;

#[derive(Parser)]
#[command(
    name = "space",
    override_usage = "space [FOLDER] [PROMPT]...\n       space [FOLDER] -r\n       space <COMMAND>",
    args_conflicts_with_subcommands = true,
    disable_help_subcommand = true,
    disable_help_flag = true,
    max_term_width = 100,
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// The folder (default: here), then the prompt
    #[arg(value_name = "FOLDER|PROMPT", value_hint = ValueHint::DirPath)]
    words: Vec<String>,
    /// Always the prompt: words after `--` (`space -- docs` sends "docs")
    #[arg(last = true, hide = true)]
    after_dashes: Vec<String>,
    /// Pick a thread to reopen
    #[arg(short, long)]
    resume: bool,
    /// Don't ask before using a new folder or quitting
    #[arg(short, long, global = true)]
    yes: bool,
    /// Print a tab-completion script for your shell (`eval "$(space --completions zsh)"`)
    #[arg(long, value_name = "SHELL", hide_short_help = true)]
    completions: Option<clap_complete::Shell>,
    /// Put `space` on your PATH (~/.local/bin), following Space's updates
    #[arg(long, hide = true)]
    install: bool,
    /// Show the help (`help.rs`; clap's own is off)
    #[arg(short, long, hide = true)]
    help: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Show what's running
    Status,
    /// Quit Space and everything it runs
    Quit,
    /// Show this help
    Help,
}

fn main() -> ExitCode {
    let matches = styled_command().get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("a runtime");
    match runtime.block_on(run(cli)) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{} {e:#}", style_error("space:"));
            ExitCode::FAILURE
        }
    }
}

/// The command line, with Space's build as its version and colored help.
fn styled_command() -> clap::Command {
    // The build, as Space names it ("2333b87", "0.1.9").
    let version = space_core::build_info::current().version.clone();
    let styles = Styles::styled()
        .header(AnsiColor::White.on_default() | Effects::BOLD | Effects::UNDERLINE)
        .usage(AnsiColor::White.on_default() | Effects::BOLD | Effects::UNDERLINE)
        .literal(AnsiColor::Green.on_default() | Effects::BOLD)
        .placeholder(AnsiColor::Cyan.on_default());
    Cli::command().version(version).styles(styles)
}

fn style_error(text: &str) -> String {
    if std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none() { format!("\x1b[1;31m{text}\x1b[0m") } else { text.to_string() }
}

async fn run(cli: Cli) -> Result<ExitCode> {
    let home = std::env::var_os("HOME").map(PathBuf::from).context("HOME isn't set")?;
    let home = home.canonicalize().unwrap_or(home);
    let space_dir = server::space_dir(&home);
    if cli.help {
        print!("{}", help::render());
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(shell) = cli.completions {
        clap_complete::generate(shell, &mut Cli::command(), "space", &mut std::io::stdout());
        return Ok(ExitCode::SUCCESS);
    }
    if cli.install {
        println!("{}", install::install(&home, &space_dir)?);
        return Ok(ExitCode::SUCCESS);
    }
    match cli.command {
        Some(Command::Status) => status(&space_dir, &home).await,
        Some(Command::Quit) => quit(&space_dir, cli.yes).await,
        Some(Command::Help) => {
            print!("{}", help::render());
            Ok(ExitCode::SUCCESS)
        }
        None => open(&cli, &space_dir, &home).await,
    }
}

/// `space [FOLDER] [PROMPT…]` and `space [FOLDER] -r`.
async fn open(cli: &Cli, space_dir: &Path, home: &Path) -> Result<ExitCode> {
    let cwd = std::env::current_dir().context("finding this folder")?;
    let target = target::resolve(&cli.words, &cli.after_dashes, &cwd, home)?;
    let shown = style::folder(&target.dir, home);
    let paste = piped()?;
    if cli.resume {
        if target.prompt.is_some() || paste.is_some() {
            bail!("-r opens a thread as it is: no prompt or piped text with it");
        }
        return resume(&target.dir, space_dir, home).await;
    }
    if let Some(what) = target::refused(&target.dir, home) {
        eprintln!("{} Space can't make a project of {what}: an agent there would work on everything in it.", bold("Not here."));
        eprintln!("  cd into a project first, or name one: {}", green("space ~/code/site"));
        return Ok(ExitCode::FAILURE);
    }
    let server = Server::start(space_dir, home).await?;
    // A folder no thread has worked in: you mean to start a project there?
    let known = server.call::<Vec<FolderThread>>(remote::CLI_THREADS, (&target.dir,)).await.map(|t| !t.is_empty()).unwrap_or(false);
    if !known && !cli.yes {
        let question = format!("Space hasn't worked in {shown} before. Start a project there?");
        if !confirm(&question, true, &format!("Space hasn't worked in {shown} before: run it with --yes to start a project there"))? {
            return Ok(ExitCode::FAILURE);
        }
    }
    let sending = target.prompt.is_some();
    let pasted = paste.is_some();
    let request = OpenRequest { dir: target.dir, prompt: target.prompt, paste, thread: None };
    server.call::<()>(remote::CLI_OPEN, (&request,)).await?;
    let said = match (sending, pasted) {
        (true, _) => format!("Sent to a new thread in {shown}"),
        (false, true) => format!("New thread in {shown}, with what you piped in. Say what to do with it in Space."),
        (false, false) => format!("New thread in {shown}"),
    };
    eprintln!("{} {said}", green("✓"));
    Ok(ExitCode::SUCCESS)
}

/// `space -r`: pick one of the folder's threads.
async fn resume(dir: &Path, space_dir: &Path, home: &Path) -> Result<ExitCode> {
    let shown = style::folder(dir, home);
    let server = Server::start(space_dir, home).await?;
    let threads: Vec<FolderThread> = server.call(remote::CLI_THREADS, (dir,)).await?;
    if threads.is_empty() {
        eprintln!("No threads in {shown} yet: {} starts one.", green(&format!("space {shown}")));
        return Ok(ExitCode::FAILURE);
    }
    if !can_ask() {
        bail!("-r asks which thread to open, and this isn't a terminal");
    }
    let now = now_ms();
    let options: Vec<String> = threads
        .iter()
        .map(|t| {
            let mut notes = vec![style::ago(t.last_used_ms, now)];
            if t.running {
                notes.push("working".into());
            }
            if t.done {
                notes.push("done".into());
            }
            if t.pinned {
                notes.push("pinned".into());
            }
            format!("{}  {}", t.title, dim(&notes.join(" · ")))
        })
        .collect();
    let picked = inquire::Select::new(&format!("Threads in {shown}"), options)
        .with_page_size(12)
        .with_help_message("↑↓ to move, type to filter, ⏎ to open, esc to cancel")
        .raw_prompt();
    let picked = match picked {
        Ok(p) => p,
        Err(inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted) => return Ok(ExitCode::from(130)),
        Err(e) => return Err(e.into()),
    };
    let thread = &threads[picked.index];
    let request = OpenRequest { dir: dir.to_path_buf(), thread: Some(thread.id.clone()), ..Default::default() };
    server.call::<()>(remote::CLI_OPEN, (&request,)).await?;
    eprintln!("{} Opened {}", green("✓"), bold(&thread.title));
    Ok(ExitCode::SUCCESS)
}

/// `space status`.
async fn status(space_dir: &Path, home: &Path) -> Result<ExitCode> {
    let Some(server) = Server::running(space_dir).await else {
        println!("Space isn't running.");
        return Ok(ExitCode::SUCCESS);
    };
    let s: ServerStatus = server.call(remote::CLI_STATUS, ()).await?;
    print!("{}", render_status(&s, home));
    Ok(ExitCode::SUCCESS)
}

fn render_status(s: &ServerStatus, home: &Path) -> String {
    let mut out = String::new();
    let name = if s.release { format!("Space {}", s.version) } else { format!("Space {} · Development", s.version) };
    out.push_str(&format!("{}\n", bold(&name)));
    let mut facts = vec![format!("up {}", style::uptime(s.up_secs)), if s.app_open { "window open".into() } else { "window closed".into() }];
    if s.terminals > 0 {
        facts.push(format!("{} terminal{}", s.terminals, if s.terminals == 1 { "" } else { "s" }));
    }
    if let Some((paired, connected)) = s.phones {
        facts.push(format!("{paired} phone{} paired, {connected} connected", if paired == 1 { "" } else { "s" }));
    }
    out.push_str(&format!("  {}\n", dim(&facts.join(" · "))));
    if let Some(update) = &s.update {
        out.push_str(&format!("  {}\n", yellow(update)));
    }
    out.push('\n');
    if s.threads.is_empty() {
        out.push_str(&format!("{}\n", dim("No thread is working.")));
        return out;
    }
    let width = s.threads.iter().map(|t| t.title.chars().count()).max().unwrap_or(0).min(48);
    out.push_str(&format!("{}\n", bold("Threads")));
    for t in &s.threads {
        let (mark, state) = if t.needs_you {
            (yellow("●"), yellow("needs you"))
        } else if t.running {
            (green("●"), green("working"))
        } else {
            (dim("○"), dim("queued"))
        };
        let mut title: String = t.title.chars().take(width).collect();
        if t.title.chars().count() > width {
            title.pop();
            title.push('…');
        }
        let queued = if t.queued > 0 { format!(" · {} queued", t.queued) } else { String::new() };
        out.push_str(&format!("  {mark} {title:<width$}  {state}{}  {}\n", dim(&queued), dim(&style::folder(&t.dir, home))));
    }
    out
}

/// `space quit`.
async fn quit(space_dir: &Path, yes: bool) -> Result<ExitCode> {
    let Some(server) = Server::running(space_dir).await else {
        println!("Space isn't running.");
        return Ok(ExitCode::SUCCESS);
    };
    let s: ServerStatus = server.call(remote::CLI_STATUS, ()).await?;
    if let Some(stops) = &s.stops
        && !yes
        && !confirm(&format!("{stops} will stop. Quit Space?"), false, &format!("{stops} would stop: run it with --yes to quit anyway"))?
    {
        return Ok(ExitCode::FAILURE);
    }
    server.quit().await?;
    // Gone once its socket stops answering.
    for _ in 0..100 {
        if Server::running(space_dir).await.is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    eprintln!("{} Space quit", green("✓"));
    Ok(ExitCode::SUCCESS)
}

/// Text piped in, if any (not when typing at a terminal).
fn piped() -> Result<Option<String>> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    stdin.lock().take(MAX_PASTE as u64 + 1).read_to_end(&mut bytes).context("reading what was piped in")?;
    if bytes.len() > MAX_PASTE {
        bail!("what was piped in is over {} MB: save it to a file and mention the file instead", MAX_PASTE >> 20);
    }
    let text = String::from_utf8(bytes).context("what was piped in isn't text")?;
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}

/// Whether there's someone to ask: a terminal to show the question on and to read keys from
/// (even with text piped in).
fn can_ask() -> bool {
    std::io::stderr().is_terminal() && std::fs::File::open("/dev/tty").is_ok()
}

/// Ask yes or no; without a terminal, it's an error saying how to go ahead (`unattended`).
fn confirm(question: &str, default: bool, unattended: &str) -> Result<bool> {
    if !can_ask() {
        bail!("{unattended}");
    }
    match inquire::Confirm::new(question).with_default(default).prompt() {
        Ok(yes) => Ok(yes),
        Err(inquire::InquireError::OperationCanceled | inquire::InquireError::OperationInterrupted) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use space_core::remote::ThreadStatus;

    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn words_flags_and_commands() {
        let parse = |args: &[&str]| Cli::try_parse_from(std::iter::once("space").chain(args.iter().copied()));
        let cli = parse(&["~/x", "fix", "it", "-r"]).unwrap();
        assert_eq!(cli.words, ["~/x", "fix", "it"]);
        assert!(cli.resume && cli.command.is_none());
        // Flags go anywhere.
        assert!(parse(&["-r", "~/x"]).unwrap().resume);
        assert!(matches!(parse(&["status"]).unwrap().command, Some(Command::Status)));
        assert!(matches!(parse(&["quit", "--yes"]).unwrap(), Cli { command: Some(Command::Quit), yes: true, .. }));
        // A folder named like a command: `./status`.
        assert_eq!(parse(&["./status"]).unwrap().words, ["./status"]);
        // After `--`, even what looks like a flag is the prompt.
        let cli = parse(&["~/x", "--", "-v", "is", "broken"]).unwrap();
        assert_eq!((cli.words, cli.after_dashes), (vec!["~/x".to_string()], vec!["-v".to_string(), "is".into(), "broken".into()]));
    }

    #[test]
    fn status_reads_at_a_glance() {
        let home = Path::new("/Users/me");
        let s = ServerStatus {
            version: "abc1234".into(),
            up_secs: 3 * 3600 + 60,
            app_open: true,
            terminals: 2,
            threads: vec![
                ThreadStatus { title: "Fix the flaky test".into(), dir: home.join("code/space"), running: true, needs_you: false, queued: 1 },
                ThreadStatus { title: "Deploy".into(), dir: home.join("site"), running: true, needs_you: true, queued: 0 },
            ],
            update: Some("Space def5678 is ready (nothing stops)".into()),
            ..Default::default()
        };
        assert_eq!(
            render_status(&s, home),
            "Space abc1234 · Development\n  up 3 h 1 min · window open · 2 terminals\n  Space def5678 is ready (nothing stops)\n\nThreads\n  \
             ● Fix the flaky test  working · 1 queued  ~/code/space\n  ● Deploy              needs you  ~/site\n"
        );
        let idle = ServerStatus { version: "0.1.9".into(), release: true, ..Default::default() };
        assert_eq!(render_status(&idle, home), "Space 0.1.9\n  up 0 s · window closed\n\nNo thread is working.\n");
    }
}
