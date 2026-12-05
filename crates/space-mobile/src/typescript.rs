//! The phone app's TypeScript types, generated from the Rust ones (`web/app/src/generated.ts`),
//! and the guard on [`crate::MOBILE_PROTOCOL`].
//!
//! Two tests:
//! - the committed file must be what the types generate, so the two can't drift apart;
//! - `protocol.lock` records the version and a hash of what it generates (comments left out). A
//!   change to the types with the same version fails, and `just mobile-protocol` won't record
//!   it: a build of the app made for a version must work with every Mac that speaks it, so a
//!   change means a new version. Once the version is bumped, `just mobile-protocol` writes both
//!   files.

use sha2::{Digest, Sha256};
use ts_rs::{Config, TS};

use crate::hello::{HELLO, Hello, Welcome};
use crate::protocol::*;
use crate::view::*;

const OUT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/app/src/generated.ts");
const LOCK: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/protocol.lock");
/// Set to write the files instead of checking them.
const WRITE_ENV: &str = "SPACE_WRITE_PROTOCOL";

fn generate() -> String {
    let cfg = Config::new().with_large_int("number");
    let mut out = String::from(
        "// Generated from crates/space-mobile by `just mobile-protocol`. Do not edit: change the Rust types.\n\n",
    );
    let consts: &[(&str, String)] = &[
        ("MOBILE_PROTOCOL", crate::MOBILE_PROTOCOL.to_string()),
        ("HELLO", format!("{HELLO:?}")),
        ("PAIR", format!("{PAIR:?}")),
        ("SIGN_IN", format!("{SIGN_IN:?}")),
        ("THREADS", format!("{THREADS:?}")),
        ("OPEN", format!("{OPEN:?}")),
        ("CLOSE", format!("{CLOSE:?}")),
        ("NEW_THREAD", format!("{NEW_THREAD:?}")),
        ("SEND", format!("{SEND:?}")),
        ("STOP", format!("{STOP:?}")),
        ("UNQUEUE", format!("{UNQUEUE:?}")),
        ("ANSWER", format!("{ANSWER:?}")),
        ("UPDATE", format!("{UPDATE:?}")),
        ("CONFIGURE", format!("{CONFIGURE:?}")),
        ("PROJECTS", format!("{PROJECTS:?}")),
        ("SEARCH", format!("{SEARCH:?}")),
        ("PING", format!("{PING:?}")),
        ("UPLOAD_START", format!("{UPLOAD_START:?}")),
        ("UPLOAD_CHUNK", format!("{UPLOAD_CHUNK:?}")),
        ("UPLOAD_FINISH", format!("{UPLOAD_FINISH:?}")),
        ("FETCH", format!("{FETCH:?}")),
        ("APPLY_UPDATE", format!("{APPLY_UPDATE:?}")),
        ("CHUNK", CHUNK.to_string()),
        ("NOT_ACCEPTED", codes::NOT_ACCEPTED.to_string()),
        ("LONG_PASTE", "4096".to_string()),
        ("THREADS_CHANGED", format!("{THREADS_CHANGED:?}")),
        ("THREAD_CHANGED", format!("{THREAD_CHANGED:?}")),
        ("UPDATE_CHANGED", format!("{UPDATE_CHANGED:?}")),
        ("NOT_SIGNED_IN", codes::NOT_SIGNED_IN.to_string()),
        ("BAD_CODE", codes::BAD_CODE.to_string()),
        ("UNKNOWN_DEVICE", codes::UNKNOWN_DEVICE.to_string()),
        ("NO_THREAD", codes::NO_THREAD.to_string()),
        ("CANT_NOW", codes::CANT_NOW.to_string()),
        ("SLOW_DOWN", codes::SLOW_DOWN.to_string()),
    ];
    for (name, value) in consts {
        out.push_str(&format!("export const {name} = {value};\n"));
    }
    for decl in [
        item::<Hello>(&cfg),
        item::<Welcome>(&cfg),
        item::<PairParams>(&cfg),
        item::<Paired>(&cfg),
        item::<SignInParams>(&cfg),
        item::<SignedIn>(&cfg),
        item::<AgentOffer>(&cfg),
        item::<Choice>(&cfg),
        item::<MacUpdate>(&cfg),
        item::<UpdateStage>(&cfg),
        item::<UpdateKind>(&cfg),
        item::<ApplyUpdateParams>(&cfg),
        item::<UpdateChanged>(&cfg),
        item::<ThreadList>(&cfg),
        item::<ProjectGroup>(&cfg),
        item::<ThreadRow>(&cfg),
        item::<RowIcon>(&cfg),
        item::<ThreadRef>(&cfg),
        item::<ThreadChanged>(&cfg),
        item::<NewThreadParams>(&cfg),
        item::<Project>(&cfg),
        item::<SearchParams>(&cfg),
        item::<SearchResults>(&cfg),
        item::<SearchGroup>(&cfg),
        item::<SearchRow>(&cfg),
        item::<SendParams>(&cfg),
        item::<Sent>(&cfg),
        item::<UnqueueParams>(&cfg),
        item::<AnswerParams>(&cfg),
        item::<UpdateParams>(&cfg),
        item::<ConfigureParams>(&cfg),
        item::<AttachmentKind>(&cfg),
        item::<UploadStart>(&cfg),
        item::<UploadStarted>(&cfg),
        item::<UploadChunk>(&cfg),
        item::<UploadRef>(&cfg),
        item::<FetchParams>(&cfg),
        item::<Fetched>(&cfg),
        item::<Attachment>(&cfg),
        item::<ThreadView>(&cfg),
        item::<ThreadHead>(&cfg),
        item::<QueuedMessage>(&cfg),
        item::<PlanStep>(&cfg),
        item::<Block>(&cfg),
        item::<ToolState>(&cfg),
        item::<PermissionChoice>(&cfg),
        item::<ViewChange>(&cfg),
        item::<BlocksChange>(&cfg),
    ] {
        out.push('\n');
        out.push_str(&decl);
        out.push('\n');
    }
    out
}

fn item<T: TS>(cfg: &Config) -> String {
    let docs = T::docs().map(|d| format!("{d}\n")).unwrap_or_default();
    format!("{docs}export {}", T::decl(cfg))
}

/// The version and the hash of what it generates: without the version line (a bump alone
/// changes only the version) or comments (they don't go over the wire).
fn lock(generated: &str) -> String {
    let comment = |l: &str| {
        let l = l.trim_start();
        l.starts_with("//") || l.starts_with("/*") || l.starts_with('*')
    };
    let body: String =
        generated.lines().filter(|l| !l.starts_with("export const MOBILE_PROTOCOL") && !comment(l)).collect::<Vec<_>>().join("\n");
    let hash = Sha256::digest(body.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    format!("{} {hash}\n", crate::MOBILE_PROTOCOL)
}

#[test]
fn the_apps_types_are_generated_from_these() {
    let generated = generate();
    if std::env::var_os(WRITE_ENV).is_some() {
        std::fs::create_dir_all(std::path::Path::new(OUT).parent().unwrap()).unwrap();
        std::fs::write(OUT, &generated).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(OUT).unwrap_or_default();
    assert!(committed == generated, "web/app/src/generated.ts is stale: run `just mobile-protocol`");
}

#[test]
fn a_changed_protocol_has_a_new_version() {
    let generated = generate();
    let now = lock(&generated);
    let locked = std::fs::read_to_string(LOCK).unwrap_or_default();
    let (version, hash) = locked.trim().split_once(' ').unwrap_or_default();
    let (_, now_hash) = now.trim().split_once(' ').unwrap();
    if std::env::var_os(WRITE_ENV).is_some() {
        assert!(
            locked.is_empty() || version != crate::MOBILE_PROTOCOL.to_string() || hash == now_hash,
            "the mobile protocol changed but MOBILE_PROTOCOL is still {version}: bump it first"
        );
        std::fs::write(LOCK, &now).unwrap();
        return;
    }
    if version == crate::MOBILE_PROTOCOL.to_string() {
        assert!(
            hash == now_hash,
            "the mobile protocol changed but MOBILE_PROTOCOL is still {version}: a build of the phone app made for \
             {version} must work with every Mac that speaks it. Bump MOBILE_PROTOCOL, then run `just mobile-protocol`."
        );
    } else {
        panic!("MOBILE_PROTOCOL is {} but protocol.lock records {version}: run `just mobile-protocol`", crate::MOBILE_PROTOCOL);
    }
}
