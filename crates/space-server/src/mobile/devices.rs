//! Paired phones and pairing codes, kept in `<spaceDir>/mobile.json`.
//!
//! Pairing: Settings shows a code (in a QR code, and as text) for five minutes. A phone that
//! sends it gets a token, and signs in with that token from then on. The file keeps only each
//! token's SHA-256, so reading it doesn't let anyone sign in. A code works once; five wrong
//! codes in a row end it, and pairing waits a minute.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// How long a pairing code works.
pub const CODE_LIFETIME: Duration = Duration::from_secs(5 * 60);
/// Wrong codes in a row before pairing waits.
const MAX_MISSES: u32 = 5;
const MISS_PAUSE: Duration = Duration::from_secs(60);
/// The letters of a code: no 0/O, 1/I/L or U, so it reads and types without doubt.
const CODE_ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTVWXYZ";

/// What `mobile.json` keeps.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Saved {
    /// Turned on in Settings.
    pub enabled: bool,
    /// The port the server listens on (127.0.0.1 only), kept so `tailscale serve` keeps pointing
    /// at it.
    pub port: Option<u16>,
    /// The HTTPS port `tailscale serve` was set up on for Space (443, or 8443 when 443 was taken).
    pub served_port: Option<u16>,
    /// The Tailscale login that owns this Mac: a connection made by anyone else is refused.
    pub owner: Option<String>,
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    /// SHA-256 of its token, in hex.
    pub token_hash: String,
    pub paired_ms: u64,
    #[serde(default)]
    pub last_seen_ms: Option<u64>,
}

/// A code being shown.
struct Code {
    code: String,
    expires: Instant,
    expires_ms: u64,
}

/// What a pairing attempt came to.
#[derive(Debug, PartialEq)]
pub enum PairOutcome {
    /// Paired: the new device and its token (shown to the phone once, never kept).
    Paired(Device, String),
    BadCode,
    SlowDown,
}

pub struct Devices {
    file: PathBuf,
    pub saved: Saved,
    code: Option<Code>,
    misses: u32,
    paused_until: Option<Instant>,
}

impl Devices {
    pub fn load(file: &Path) -> Self {
        let saved = std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).map_err(|e| tracing::warn!("reading {}: {e}", file.display())).ok())
            .unwrap_or_default();
        Self { file: file.to_path_buf(), saved, code: None, misses: 0, paused_until: None }
    }

    pub fn save(&self) {
        let tmp = self.file.with_extension("tmp");
        let written = serde_json::to_vec_pretty(&self.saved)
            .map_err(anyhow::Error::from)
            .and_then(|b| Ok(std::fs::write(&tmp, b)?))
            .and_then(|()| {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
                Ok(std::fs::rename(&tmp, &self.file)?)
            });
        if let Err(e) = written {
            tracing::warn!("writing {}: {e:#}", self.file.display());
        }
    }

    /// A new code, replacing any shown: `(code, expires_ms)`.
    pub fn new_code(&mut self, now_ms: u64) -> (String, u64) {
        let bytes = random_bytes();
        let code: String = bytes.iter().take(8).map(|b| CODE_ALPHABET[*b as usize % CODE_ALPHABET.len()] as char).collect();
        let expires_ms = now_ms + CODE_LIFETIME.as_millis() as u64;
        self.code = Some(Code { code: code.clone(), expires: Instant::now() + CODE_LIFETIME, expires_ms });
        self.misses = 0;
        (code, expires_ms)
    }

    /// The code shown, while it works.
    pub fn shown_code(&self) -> Option<(String, u64)> {
        self.code.as_ref().filter(|c| c.expires > Instant::now()).map(|c| (c.code.clone(), c.expires_ms))
    }

    pub fn cancel_code(&mut self) {
        self.code = None;
    }

    /// Pair a phone that sent `code`.
    pub fn pair(&mut self, code: &str, name: &str, now_ms: u64) -> PairOutcome {
        let now = Instant::now();
        if self.paused_until.is_some_and(|t| t > now) {
            return PairOutcome::SlowDown;
        }
        let typed: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
        let matches = self.code.as_ref().is_some_and(|c| c.expires > now && constant_time_eq(c.code.as_bytes(), typed.as_bytes()));
        if !matches {
            self.misses += 1;
            if self.misses >= MAX_MISSES {
                // Whoever is guessing has had their tries: this code is done.
                self.code = None;
                self.misses = 0;
                self.paused_until = Some(now + MISS_PAUSE);
            }
            return PairOutcome::BadCode;
        }
        self.code = None;
        self.misses = 0;
        let token = hex(&random_bytes());
        let device = Device {
            id: hex(&random_bytes()[..8]),
            name: clean_name(name),
            token_hash: hash(&token),
            paired_ms: now_ms,
            last_seen_ms: Some(now_ms),
        };
        self.saved.devices.push(device.clone());
        self.save();
        PairOutcome::Paired(device, token)
    }

    /// The device `token` belongs to.
    pub fn sign_in(&mut self, token: &str, now_ms: u64) -> Option<Device> {
        let h = hash(token);
        let device = self.saved.devices.iter_mut().find(|d| constant_time_eq(d.token_hash.as_bytes(), h.as_bytes()))?;
        device.last_seen_ms = Some(now_ms);
        let device = device.clone();
        self.save();
        Some(device)
    }

    pub fn forget(&mut self, id: &str) -> bool {
        let before = self.saved.devices.len();
        self.saved.devices.retain(|d| d.id != id);
        let gone = self.saved.devices.len() != before;
        if gone {
            self.save();
        }
        gone
    }
}

/// A name for the device list: one line, at most 60 characters.
fn clean_name(name: &str) -> String {
    let one: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let one: String = one.chars().filter(|c| !c.is_control()).take(60).collect();
    if one.is_empty() { "Phone".into() } else { one }
}

fn hash(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 32 bytes from the system's secure random source (two v4 UUIDs: 244 random bits).
fn random_bytes() -> [u8; 32] {
    let mut out = [0u8; 32];
    out[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    out[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn devices() -> (tempfile::TempDir, Devices) {
        let dir = tempfile::tempdir().unwrap();
        let d = Devices::load(&dir.path().join("mobile.json"));
        (dir, d)
    }

    #[test]
    fn a_code_pairs_once_and_the_token_signs_in() {
        let (dir, mut d) = devices();
        let (code, _) = d.new_code(0);
        assert_eq!(code.len(), 8);
        // Typed with a dash and in lower case: the same code.
        let typed = format!("{}-{}", &code[..4], &code[4..]).to_lowercase();
        let PairOutcome::Paired(device, token) = d.pair(&typed, "  My \n  iPhone ", 5) else { panic!() };
        assert_eq!(device.name, "My iPhone");
        assert_eq!(d.pair(&code, "again", 6), PairOutcome::BadCode, "a code works once");
        assert_eq!(d.sign_in(&token, 7).map(|d| d.id), Some(device.id.clone()));
        assert!(d.sign_in("nope", 7).is_none());
        // Only the hash is kept, and the file is the owner's alone.
        let file = std::fs::read_to_string(dir.path().join("mobile.json")).unwrap();
        assert!(!file.contains(&token) && file.contains(&hash(&token)));
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(dir.path().join("mobile.json")).unwrap().permissions().mode() & 0o777, 0o600);
        // A reloaded store still knows it; forgotten, it doesn't.
        let mut again = Devices::load(&dir.path().join("mobile.json"));
        assert!(again.sign_in(&token, 8).is_some());
        assert!(again.forget(&device.id));
        assert!(again.sign_in(&token, 9).is_none());
    }

    #[test]
    fn guessing_ends_the_code_and_pauses_pairing() {
        let (_dir, mut d) = devices();
        let (code, _) = d.new_code(0);
        for _ in 0..4 {
            assert_eq!(d.pair("WRONGWRO", "x", 0), PairOutcome::BadCode);
        }
        assert!(d.shown_code().is_some());
        assert_eq!(d.pair("WRONGWRO", "x", 0), PairOutcome::BadCode);
        assert!(d.shown_code().is_none(), "five misses end the code");
        assert_eq!(d.pair(&code, "x", 0), PairOutcome::SlowDown);
    }

    #[test]
    fn names_are_one_short_line() {
        assert_eq!(clean_name(""), "Phone");
        assert_eq!(clean_name(&"x".repeat(100)).len(), 60);
        assert_eq!(clean_name("a\tb\u{7}"), "a b");
    }
}
