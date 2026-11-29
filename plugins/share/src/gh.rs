//! The GitHub CLI (`gh`): whether it can make gists for you, and the gist calls themselves
//! (`gh api`), signed in as whoever `gh` is.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use space_plugin::protocol::service::{ShareFix, ShareProblem};
use tokio::io::AsyncWriteExt as _;

/// A status check, or a delete.
const SHORT: Duration = Duration::from_secs(30);
/// An upload (images too).
const UPLOAD: Duration = Duration::from_secs(110);

/// Where `gh` is: `SPACE_SHARE_GH` if set (tests, scenarios: a path that doesn't exist means
/// "not installed"), else on `PATH`, else where Homebrew puts it (Space started from the Dock
/// has a short `PATH`).
pub fn find() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SPACE_SHARE_GH") {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from))
        .map(|d| d.join("gh"))
        .find(|p| p.is_file())
}

/// Whether Homebrew is here, to offer installing `gh` with it.
fn has_brew() -> bool {
    ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"].iter().any(|p| Path::new(p).is_file())
}

/// What a `gh` run said.
#[derive(Debug)]
pub struct Output {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Run `gh` with `args`, `input` on its stdin, giving up after `timeout`.
pub async fn run(gh: &Path, args: &[&str], input: Option<&[u8]>, timeout: Duration) -> Result<Output, String> {
    let mut command = tokio::process::Command::new(gh);
    command
        .args(args)
        // Never wait on a prompt or chat about updates; plain output.
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("NO_COLOR", "1")
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|e| format!("Couldn't run the GitHub CLI: {e}"))?;
    if let Some(input) = input {
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let input = input.to_vec();
        // Written alongside reading the output, so a big upload can't fill both pipes.
        tokio::spawn(async move {
            let _ = stdin.write_all(&input).await;
        });
    }
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(out)) => Ok(Output {
            ok: out.status.success(),
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }),
        Ok(Err(e)) => Err(format!("Couldn't run the GitHub CLI: {e}")),
        Err(_) => Err("GitHub took too long to answer".to_string()),
    }
}

/// Who `gh` is signed in as on github.com.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Empty when this `gh` can't say (too old for `auth status --json`).
    pub login: String,
}

/// Why `gh` can't make gists, as the user sees it.
pub fn not_installed() -> ShareProblem {
    if has_brew() {
        ShareProblem {
            message: "Install the GitHub CLI to share".into(),
            fix: Some(ShareFix { label: "Install…".into(), command: "brew install gh && gh auth login".into() }),
        }
    } else {
        ShareProblem { message: "Install the GitHub CLI (cli.github.com) to share".into(), fix: None }
    }
}

pub fn signed_out() -> ShareProblem {
    ShareProblem {
        message: "Sign in to GitHub to share".into(),
        fix: Some(ShareFix { label: "Sign In…".into(), command: "gh auth login".into() }),
    }
}

pub fn no_gist_scope() -> ShareProblem {
    ShareProblem {
        message: "Let the GitHub CLI create gists to share".into(),
        fix: Some(ShareFix { label: "Allow…".into(), command: "gh auth refresh -h github.com -s gist".into() }),
    }
}

/// `gh auth status --json hosts`: its accounts on each host.
#[derive(Debug, Deserialize)]
struct Status {
    #[serde(default)]
    hosts: std::collections::BTreeMap<String, Vec<HostAccount>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostAccount {
    #[serde(default)]
    state: String,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    login: String,
    /// "gist, read:org, repo"; absent or empty for tokens without OAuth scopes (fine-grained),
    /// which are let through: the upload says whether they may.
    #[serde(default)]
    scopes: Option<String>,
}

/// Read `gh auth status --json hosts --active --hostname github.com`: the account, or what the
/// user must fix, or an error (GitHub unreachable).
pub fn read_status(out: &Output) -> Result<Result<Account, ShareProblem>, String> {
    if !out.ok {
        // A `gh` from before `--json` here: don't block on it; the upload will tell.
        if out.stderr.contains("unknown flag") {
            return Ok(Ok(Account { login: String::new() }));
        }
        return Err(first_line(&out.stderr).unwrap_or("The GitHub CLI failed").to_string());
    }
    let status: Status = serde_json::from_str(out.stdout.trim()).map_err(|e| format!("The GitHub CLI said something unexpected: {e}"))?;
    let accounts = status.hosts.get("github.com").map(Vec::as_slice).unwrap_or_default();
    let Some(account) = accounts.iter().find(|a| a.active).or(accounts.first()) else { return Ok(Err(signed_out())) };
    match account.state.as_str() {
        "success" => {}
        "timeout" => return Err("Couldn't reach GitHub".into()),
        // A token GitHub doesn't take any more (revoked, expired).
        _ => return Ok(Err(signed_out())),
    }
    let scopes = account.scopes.as_deref().unwrap_or_default();
    let has = |s: &str| scopes.split(',').map(str::trim).any(|x| x == s);
    if !scopes.trim().is_empty() && !has("gist") {
        return Ok(Err(no_gist_scope()));
    }
    Ok(Ok(Account { login: account.login.clone() }))
}

/// Whether `gh` can make gists here: the account, or what to fix.
pub async fn check(gh: &Path) -> Result<Result<Account, ShareProblem>, String> {
    let out = run(gh, &["auth", "status", "--json", "hosts", "--active", "--hostname", "github.com"], None, SHORT).await?;
    read_status(&out)
}

/// A gist: its id and owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gist {
    pub id: String,
    pub owner: String,
}

/// How a gist call failed.
#[derive(Debug, PartialEq, Eq)]
pub enum ApiError {
    /// No such gist (deleted on GitHub, or another account's).
    NotFound,
    /// Something the user fixes (signed out since the check).
    Problem(ShareProblem),
    Other(String),
}

fn classify(out: &Output) -> ApiError {
    let e = out.stderr.as_str();
    if e.contains("HTTP 404") {
        ApiError::NotFound
    } else if out.code == Some(4) || e.contains("HTTP 401") || e.contains("gh auth login") {
        ApiError::Problem(signed_out())
    } else if e.contains("HTTP 403") && e.contains("scope") {
        ApiError::Problem(no_gist_scope())
    } else {
        // What went wrong, for under the app's "Couldn't share this thread" (or "stop sharing").
        let why = first_line(e).map(|l| l.trim_start_matches("gh: ")).unwrap_or("The GitHub CLI failed");
        if why.contains("(HTTP ") {
            ApiError::Other(format!("GitHub answered: {why}"))
        } else {
            let mut chars = why.chars();
            ApiError::Other(chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default())
        }
    }
}

fn first_line(s: &str) -> Option<&str> {
    s.lines().map(str::trim).find(|l| !l.is_empty())
}

/// Read a gist from `gh api`'s answer.
fn read_gist(out: &Output) -> Result<Gist, ApiError> {
    let v: Value = serde_json::from_str(out.stdout.trim()).map_err(|e| ApiError::Other(format!("GitHub said something unexpected: {e}")))?;
    let id = v["id"].as_str().unwrap_or_default().to_string();
    let owner = v["owner"]["login"].as_str().unwrap_or_default().to_string();
    if id.is_empty() || owner.is_empty() {
        return Err(ApiError::Other("GitHub said something unexpected: no gist id or owner".into()));
    }
    Ok(Gist { id, owner })
}

/// Make a secret gist from `body` (`{description, public: false, files}`).
pub async fn create(gh: &Path, body: &Value) -> Result<Gist, ApiError> {
    let input = serde_json::to_vec(body).map_err(|e| ApiError::Other(e.to_string()))?;
    let out = run(gh, &["api", "--method", "POST", "/gists", "--input", "-"], Some(&input), UPLOAD).await.map_err(ApiError::Other)?;
    if !out.ok {
        return Err(classify(&out));
    }
    read_gist(&out)
}

/// Change gist `id`'s description and files (a file set to `null` is removed).
pub async fn update(gh: &Path, id: &str, body: &Value) -> Result<Gist, ApiError> {
    let input = serde_json::to_vec(body).map_err(|e| ApiError::Other(e.to_string()))?;
    let path = format!("/gists/{id}");
    let out = run(gh, &["api", "--method", "PATCH", &path, "--input", "-"], Some(&input), UPLOAD).await.map_err(ApiError::Other)?;
    if !out.ok {
        return Err(classify(&out));
    }
    read_gist(&out)
}

/// Delete gist `id`. One that's gone already counts as deleted.
pub async fn delete(gh: &Path, id: &str) -> Result<(), ApiError> {
    let path = format!("/gists/{id}");
    let out = run(gh, &["api", "--method", "DELETE", &path], None, SHORT).await.map_err(ApiError::Other)?;
    match out.ok {
        true => Ok(()),
        false => match classify(&out) {
            ApiError::NotFound => Ok(()),
            e => Err(e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(ok: bool, code: i32, stdout: &str, stderr: &str) -> Output {
        Output { ok, code: Some(code), stdout: stdout.into(), stderr: stderr.into() }
    }

    #[test]
    fn reads_what_auth_status_says() {
        let account = |json: &str| read_status(&out(true, 0, json, ""));
        // Signed in with the gist scope (what `gh auth login` asks for).
        let ok = r#"{"hosts":{"github.com":[{"state":"success","active":true,"login":"ada","scopes":"gist, read:org, repo"}]}}"#;
        assert_eq!(account(ok), Ok(Ok(Account { login: "ada".into() })));
        // The active account is the one used, whichever comes first.
        let two = r#"{"hosts":{"github.com":[{"state":"success","active":false,"login":"old","scopes":"repo"},{"state":"success","active":true,"login":"ada","scopes":"gist"}]}}"#;
        assert_eq!(account(two), Ok(Ok(Account { login: "ada".into() })));
        // Signed out: no account (gh exits 0 with --json).
        assert_eq!(account(r#"{"hosts":{}}"#), Ok(Err(signed_out())));
        assert_eq!(account(r#"{"hosts":{"github.com":[]}}"#), Ok(Err(signed_out())));
        // A token GitHub turned down.
        let bad = r#"{"hosts":{"github.com":[{"state":"error","error":"401 Bad credentials","active":true,"login":""}]}}"#;
        assert_eq!(account(bad), Ok(Err(signed_out())));
        // No gist scope.
        let scoped = r#"{"hosts":{"github.com":[{"state":"success","active":true,"login":"ada","scopes":"read:org, repo"}]}}"#;
        assert_eq!(account(scoped), Ok(Err(no_gist_scope())));
        // "gist" must be a whole scope, not part of one.
        let lookalike = r#"{"hosts":{"github.com":[{"state":"success","active":true,"login":"ada","scopes":"read:gist-ish"}]}}"#;
        assert_eq!(account(lookalike), Ok(Err(no_gist_scope())));
        // A token without OAuth scopes (fine-grained): let through.
        let fine = r#"{"hosts":{"github.com":[{"state":"success","active":true,"login":"ada","scopes":""}]}}"#;
        assert_eq!(account(fine), Ok(Ok(Account { login: "ada".into() })));
        let none = r#"{"hosts":{"github.com":[{"state":"success","active":true,"login":"ada"}]}}"#;
        assert_eq!(account(none), Ok(Ok(Account { login: "ada".into() })));
        // GitHub out of reach.
        let timeout = r#"{"hosts":{"github.com":[{"state":"timeout","active":true,"login":"ada"}]}}"#;
        assert_eq!(account(timeout), Err("Couldn't reach GitHub".into()));
        // Only github.com counts.
        let enterprise = r#"{"hosts":{"git.corp":[{"state":"success","active":true,"login":"ada","scopes":"gist"}]}}"#;
        assert_eq!(account(enterprise), Ok(Err(signed_out())));
        // Not JSON.
        assert!(account("hello").is_err());
    }

    #[test]
    fn an_old_gh_isnt_blocked_and_a_broken_one_says_why() {
        let old = out(false, 1, "", "unknown flag: --json\n\nUsage: gh auth status [flags]");
        assert_eq!(read_status(&old), Ok(Ok(Account { login: String::new() })));
        let broken = out(false, 1, "", "\nsomething broke\nmore");
        assert_eq!(read_status(&broken), Err("something broke".into()));
    }

    #[test]
    fn api_failures_are_told_apart() {
        assert_eq!(classify(&out(false, 1, "", "gh: Not Found (HTTP 404)")), ApiError::NotFound);
        assert_eq!(classify(&out(false, 4, "", "To get started with GitHub CLI, please run:  gh auth login")), ApiError::Problem(signed_out()));
        assert_eq!(classify(&out(false, 1, "", "gh: Bad credentials (HTTP 401)")), ApiError::Problem(signed_out()));
        assert_eq!(
            classify(&out(false, 1, "", "gh: This API operation needs the \"gist\" scope (HTTP 403)")),
            ApiError::Problem(no_gist_scope())
        );
        assert_eq!(
            classify(&out(false, 1, "", "gh: Validation Failed (HTTP 422)")),
            ApiError::Other("GitHub answered: Validation Failed (HTTP 422)".into())
        );
        assert_eq!(
            classify(&out(false, 1, "", "error connecting to api.github.com")),
            ApiError::Other("Error connecting to api.github.com".into())
        );
    }

    #[test]
    fn reads_a_gist() {
        let gist = read_gist(&out(true, 0, r#"{"id":"abc","owner":{"login":"ada"},"files":{}}"#, ""));
        assert_eq!(gist, Ok(Gist { id: "abc".into(), owner: "ada".into() }));
        assert!(matches!(read_gist(&out(true, 0, r#"{"id":"abc"}"#, "")), Err(ApiError::Other(_))));
        assert!(matches!(read_gist(&out(true, 0, "not json", "")), Err(ApiError::Other(_))));
    }

    #[tokio::test]
    async fn a_missing_gh_is_found_missing() {
        // Only `find` reads SPACE_SHARE_GH; a path that isn't a file means not installed.
        let tmp = tempfile::tempdir().unwrap();
        let out = run(&tmp.path().join("gh"), &["--version"], None, SHORT).await;
        assert!(out.is_err());
    }
}
