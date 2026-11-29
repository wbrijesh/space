//! Tailscale, through its command-line tool: whether it can carry phones to this Mac, and
//! `tailscale serve`, which gives the Mac an HTTPS name on the tailnet (`mac.tailnet.ts.net`)
//! and passes connections to the server on 127.0.0.1. Space installs nothing: Tailscale is the
//! user's, and Space only adds (and removes) its own entry in the serve config, never another.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use space_core::remote::Tailscale;

/// The CLI, from the Mac App Store app (run as a CLI with `TAILSCALE_BE_CLI`) or the standalone
/// install's `tailscale` command.
pub fn cli() -> Option<Command> {
    let app = PathBuf::from("/Applications/Tailscale.app/Contents/MacOS/Tailscale");
    let standalone = ["/usr/local/bin/tailscale", "/opt/homebrew/bin/tailscale"].map(PathBuf::from);
    if let Some(path) = standalone.iter().find(|p| p.is_file()) {
        return Some(Command::new(path));
    }
    app.is_file().then(|| {
        let mut c = Command::new(app);
        c.env("TAILSCALE_BE_CLI", "1");
        c
    })
}

fn run(args: &[&str]) -> Result<String, String> {
    let mut cmd = cli().ok_or("Tailscale isn't installed")?;
    let out = cmd.args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("couldn't run tailscale: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().find(|l| !l.trim().is_empty()).unwrap_or("tailscale failed").trim().to_string())
    }
}

/// What `tailscale status` says: whether phones can reach this Mac, and who owns it.
pub fn check() -> (Tailscale, Option<String>) {
    if cli().is_none() {
        return (Tailscale::NotInstalled, None);
    }
    match run(&["status", "--json"]).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()) {
        Some(status) => read_status(&status),
        None => (Tailscale::Off, None),
    }
}

/// [`check`] from `tailscale status --json`.
pub fn read_status(status: &Value) -> (Tailscale, Option<String>) {
    if status["BackendState"].as_str() != Some("Running") {
        return (Tailscale::Off, None);
    }
    let me = &status["Self"];
    let owner = me["UserID"].as_u64().and_then(|id| status["User"][id.to_string()]["LoginName"].as_str()).map(str::to_string);
    let host = me["DNSName"].as_str().map(|n| n.trim_end_matches('.').to_string());
    // HTTPS certificates are issued for the names in CertDomains (empty when HTTPS is off in the
    // tailnet's settings, or MagicDNS is).
    let certified = status["CertDomains"].as_array().is_some_and(|d| d.iter().any(|n| n.as_str() == host.as_deref()));
    match host {
        Some(host) if certified => (Tailscale::Ready { host }, owner),
        _ => (Tailscale::NoHttps, owner),
    }
}

/// Serve `https://<host>:<public>` from `http://127.0.0.1:<port>`, on 443 unless something else
/// is served there (then 8443, then 10000). Returns the port used.
pub fn serve(host: &str, port: u16, preferred: Option<u16>) -> Result<u16, String> {
    let config: Value = run(&["serve", "status", "--json"]).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let target = target(port);
    let candidates = preferred.into_iter().chain([443, 8443, 10000]);
    let mut chosen = None;
    for public in candidates {
        match served_at(&config, host, public) {
            Served::Ours(t) if t == target => return Ok(public),
            Served::Free => {
                chosen = Some(public);
                break;
            }
            _ => {}
        }
    }
    let public = chosen.ok_or("Tailscale already serves something else on 443, 8443 and 10000")?;
    run(&["serve", "--bg", "--yes", &format!("--https={public}"), &target])?;
    Ok(public)
}

/// Stop serving Space on `public`, if it's still Space's there.
pub fn unserve(host: Option<&str>, port: u16, public: u16) {
    let config: Value = run(&["serve", "status", "--json"]).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let ours = host.is_some_and(|h| matches!(served_at(&config, h, public), Served::Ours(t) if t == target(port)));
    if ours && let Err(e) = run(&["serve", "--yes", &format!("--https={public}"), "off"]) {
        tracing::warn!("tailscale serve off: {e}");
    }
}

fn target(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

#[derive(Debug, PartialEq)]
enum Served {
    Free,
    /// A proxy at `/` to this target (which may be Space's).
    Ours(String),
    Other,
}

/// What `tailscale serve status --json` serves on `public`.
fn served_at(config: &Value, host: &str, public: u16) -> Served {
    let tcp = &config["TCP"][public.to_string()];
    if tcp.is_null() {
        return Served::Free;
    }
    let handlers = &config["Web"][format!("{host}:{public}")]["Handlers"];
    match handlers.as_object() {
        Some(h) if h.len() == 1 => match h.get("/").and_then(|r| r["Proxy"].as_str()) {
            Some(proxy) => Served::Ours(proxy.trim_end_matches('/').to_string()),
            None => Served::Other,
        },
        _ => Served::Other,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn status_says_whether_phones_can_reach_the_mac() {
        let running = json!({
            "BackendState": "Running",
            "Self": { "DNSName": "mac.tail1.ts.net.", "UserID": 42 },
            "User": { "42": { "LoginName": "me@example.com" } },
            "CertDomains": ["mac.tail1.ts.net"],
        });
        assert_eq!(read_status(&running), (Tailscale::Ready { host: "mac.tail1.ts.net".into() }, Some("me@example.com".into())));
        let mut no_https = running.clone();
        no_https["CertDomains"] = Value::Null;
        assert_eq!(read_status(&no_https).0, Tailscale::NoHttps);
        assert_eq!(read_status(&json!({ "BackendState": "Stopped" })).0, Tailscale::Off);
    }

    #[test]
    fn only_free_ports_or_spaces_own_entry_are_used() {
        let config = json!({
            "TCP": { "443": { "HTTPS": true }, "8443": { "HTTPS": true } },
            "Web": {
                "mac.ts.net:443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:3000" } } },
                "mac.ts.net:8443": { "Handlers": { "/": { "Proxy": "http://127.0.0.1:47390" } } },
            },
        });
        assert_eq!(served_at(&config, "mac.ts.net", 443), Served::Ours("http://127.0.0.1:3000".into()));
        assert_eq!(served_at(&config, "mac.ts.net", 8443), Served::Ours(target(47390)));
        assert_eq!(served_at(&config, "mac.ts.net", 10000), Served::Free);
        let files = json!({ "TCP": { "443": {} }, "Web": { "mac.ts.net:443": { "Handlers": { "/": { "Path": "/tmp" } } } } });
        assert_eq!(served_at(&files, "mac.ts.net", 443), Served::Other);
        assert_eq!(served_at(&Value::Null, "mac.ts.net", 443), Served::Free);
    }
}
