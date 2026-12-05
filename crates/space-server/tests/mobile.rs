//! A phone and the server, end to end: a WebSocket as the phone app opens it (with its page's
//! `Origin`), against a server running the stub agent and the session store.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use space_core::{DiscoveryOptions, HostOptions, Secrets};
use space_mobile::view::{self, Block, ThreadView, ViewChange};
use space_server::{Options, Server};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

fn target() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug")
}

/// A server with the stub agent playing `script` and the session store, serving phones on
/// 127.0.0.1 (no Tailscale), with a pairing code shown: `(server, port, code, folder)`.
async fn server(script: &str) -> (Arc<Server>, u16, String, tempfile::TempDir) {
    // SAFETY: every test in this file sets the same value before any server starts.
    unsafe { std::env::set_var(space_server::mobile::LOCAL_ENV, "1") };
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("script.json");
    std::fs::write(&script_path, script).unwrap();
    let write = |dir: &str, manifest: String| {
        let d = tmp.path().join("plugins").join(dir);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("space-plugin.toml"), manifest).unwrap();
    };
    let (stub, store) = (target().join("space-stub-agent"), target().join("space-session-store"));
    assert!(stub.is_file() && store.is_file(), "build the workspace first (cargo test --workspace)");
    write("stub", format!("id='stub'\nname='Stub'\nversion='1'\nprovides=['agent']\n[run]\ncommand='{}'\n[run.env]\nSPACE_STUB_SCRIPT='{}'\n", stub.display(), script_path.display()));
    write("session-store", format!("id='session-store'\nname='Store'\nversion='1'\nprovides=['session-store']\nuses=['read:transcript']\n[run]\ncommand='{}'\n", store.display()));
    std::fs::create_dir_all(tmp.path().join("project")).unwrap();
    let options = HostOptions {
        project_dir: tmp.path().join("project"),
        discovery: DiscoveryOptions { bundled_roots: vec![tmp.path().join("plugins")], user_root: None, project_root: None },
        secrets: Secrets::new("dev.brijesh.space.test.mobile"),
        held_recheck: Duration::from_secs(60),
        space_dir: Some(tmp.path().join("space")),
        keeper: None,
    };
    std::fs::create_dir_all(tmp.path().join("space")).unwrap();
    let (core, events) = space_core::Host::new(tokio::runtime::Handle::current(), options);
    let server = Server::start(core, events, Options::default());
    server.host().start_services().await;
    let hub = server.mobile().expect("a server with a Space folder serves phones").clone();
    hub.set_enabled(true).await;
    let address = hub.state().address.expect("listening");
    let port: u16 = address.rsplit(':').next().unwrap().parse().unwrap();
    hub.new_code();
    let code = hub.state().pairing.expect("a code").code;
    (server, port, code, tmp)
}

/// A phone's WebSocket from `origin`.
async fn connect(port: u16, origin: &str) -> Result<Ws, tokio_tungstenite::tungstenite::Error> {
    let mut request = format!("ws://127.0.0.1:{port}").into_client_request().unwrap();
    request.headers_mut().insert("origin", origin.parse().unwrap());
    tokio_tungstenite::connect_async(request).await.map(|(ws, _)| ws)
}

struct Phone {
    ws: Ws,
    next_id: u64,
    /// Notifications that came while waiting for an answer.
    notes: Vec<Value>,
}

impl Phone {
    async fn new(port: u16) -> Phone {
        let mut ws = connect(port, "https://space.brijesh.dev").await.expect("connects");
        ws.send(Message::text(json!({ "space": "hello" }).to_string())).await.unwrap();
        let welcome = recv(&mut ws).await;
        assert_eq!(welcome["space"], "hello");
        assert_eq!(welcome["protocol"], space_mobile::MOBILE_PROTOCOL);
        Phone { ws, next_id: 1, notes: Vec::new() }
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, (i64, String)> {
        let id = self.next_id;
        self.next_id += 1;
        self.ws.send(Message::text(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string())).await.unwrap();
        loop {
            let m = recv(&mut self.ws).await;
            if m["id"] == id {
                return match m.get("error") {
                    Some(e) => Err((e["code"].as_i64().unwrap(), e["message"].as_str().unwrap_or_default().to_string())),
                    None => Ok(m["result"].clone()),
                };
            }
            self.notes.push(m);
        }
    }

    /// Follow thread `id`'s view (starting from `view`) until `done` holds.
    async fn follow(&mut self, id: &str, view: &mut ThreadView, done: impl Fn(&ThreadView) -> bool) {
        let mut pending = std::mem::take(&mut self.notes);
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if done(view) {
                    return;
                }
                let m = if pending.is_empty() { recv(&mut self.ws).await } else { pending.remove(0) };
                if m["method"] == "threadChanged" && m["params"]["threadId"] == id {
                    let change: ViewChange = serde_json::from_value(m["params"]["change"].clone()).unwrap();
                    view::apply(view, &change);
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out; the view: {view:#?}"));
    }
}

async fn recv(ws: &mut Ws) -> Value {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), ws.next()).await.expect("timed out").expect("open").unwrap() {
            Message::Text(t) => return serde_json::from_str(&t).unwrap(),
            _ => continue,
        }
    }
}

fn replies(view: &ThreadView) -> String {
    view.blocks.iter().filter_map(|b| if let Block::Reply { markdown, .. } = b { Some(markdown.as_str()) } else { None }).collect::<Vec<_>>().join("|")
}

fn users(view: &ThreadView) -> usize {
    view.blocks.iter().filter(|b| matches!(b, Block::User { .. })).count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_pairs_starts_a_thread_and_follows_its_turn() {
    let (server, port, code, tmp) = server(
        r##"{"turns": [
            {"prompt": "hello", "steps": [
                {"type": "tool", "id": "t1", "title": "Read: README.md", "kind": "read", "status": "completed", "output": "# Space"},
                {"type": "text", "text": "It's a harness."}
            ]},
            {"prompt": "delete it", "steps": [
                {"type": "permission", "tool_id": "rm", "title": "Bash: rm -rf build"},
                {"type": "text", "text": "Done."}
            ]}
        ]}"##,
    )
    .await;
    let mut phone = Phone::new(port).await;

    // Nothing before pairing; a wrong code is refused.
    assert_eq!(phone.call("threads", json!(null)).await.unwrap_err().0, -32010);
    assert_eq!(phone.call("pair", json!({ "code": "WRONG-CODE", "deviceName": "iPhone" })).await.unwrap_err().0, -32011);
    let paired = phone.call("pair", json!({ "code": code, "deviceName": "iPhone" })).await.unwrap();
    let token = paired["token"].as_str().unwrap().to_string();
    assert!(server.mobile().unwrap().state().pairing.is_none(), "the code was used");
    assert_eq!(server.mobile().unwrap().state().devices.len(), 1);

    // A new thread in the project; it isn't listed until it has a message.
    let project = tmp.path().join("project").display().to_string();
    let projects = phone.call("projects", json!({})).await.unwrap();
    assert!(projects.as_array().unwrap().iter().any(|p| p["path"] == project.as_str()), "{projects}");
    let row = phone.call("newThread", json!({ "project": project })).await.unwrap();
    let id = row["id"].as_str().unwrap().to_string();
    let list = phone.call("threads", json!(null)).await.unwrap();
    assert!(list["inbox"].as_array().unwrap().is_empty() && list["pinned"].as_array().unwrap().is_empty());
    let mut view: ThreadView = serde_json::from_value(phone.call("open", json!({ "threadId": id })).await.unwrap()).unwrap();
    assert!(view.blocks.is_empty());

    // Its first message: the agent starts, the turn streams in, folded as on the Mac.
    let sent = phone.call("send", json!({ "threadId": id, "messageId": "m1", "text": "hello" })).await.unwrap();
    assert_eq!(sent["queued"], false);
    // Sent again (its answer was lost): not sent twice.
    assert_eq!(phone.call("send", json!({ "threadId": id, "messageId": "m1", "text": "hello" })).await.unwrap()["queued"], false);
    phone.follow(&id, &mut view, |v| v.blocks.iter().any(|b| matches!(b, Block::TurnEnd { .. }))).await;
    assert_eq!(replies(&view), "It's a harness.");
    assert_eq!(users(&view), 1, "one message: {:#?}", view.blocks);
    assert!(view.blocks.iter().any(|b| matches!(b, Block::Tool { name, .. } if name == "Read")), "{:#?}", view.blocks);
    assert!(!view.head.running && view.head.activity.is_none());
    assert_eq!(view.head.title, "hello");

    // Now it's listed, and saved.
    let list = phone.call("threads", json!(null)).await.unwrap();
    // Under its project (the folder: no repository there), one line, nothing new on it while
    // this phone has it open.
    let group = &list["inbox"][0];
    assert_eq!((group["path"].as_str(), group["name"].as_str()), (Some(project.as_str()), Some("project")));
    assert_eq!((group["threads"][0]["id"].as_str(), group["threads"][0]["icon"].as_str()), (Some(id.as_str()), Some("none")));

    // A permission card, answered from the phone.
    phone.call("send", json!({ "threadId": id, "messageId": "m2", "text": "delete it" })).await.unwrap();
    phone.follow(&id, &mut view, |v| v.blocks.iter().any(|b| matches!(b, Block::Permission { .. }))).await;
    let Some(Block::Permission { request_id, options, .. }) = view.blocks.iter().find(|b| matches!(b, Block::Permission { .. })).cloned() else { unreachable!() };
    let allow = options.iter().find(|o| o.allow).unwrap().id.clone();
    phone.call("answer", json!({ "threadId": id, "requestId": request_id, "optionId": allow })).await.unwrap();
    assert_eq!(
        phone.call("answer", json!({ "threadId": id, "requestId": request_id, "optionId": allow })).await.unwrap_err().0,
        -32014,
        "answered once"
    );
    phone.follow(&id, &mut view, |v| replies(v).ends_with("Done.")).await;
    assert!(view.blocks.iter().any(|b| matches!(b, Block::Answered { allowed: true, .. }) || matches!(b, Block::Section { .. })));

    // Pinned and renamed from the phone: the list says so.
    phone.call("update", json!({ "threadId": id, "pinned": true, "title": "Harness" })).await.unwrap();
    let list = phone.call("threads", json!(null)).await.unwrap();
    assert_eq!((list["pinned"][0]["pinned"].as_bool(), list["pinned"][0]["title"].as_str()), (Some(true), Some("Harness")));
    // Listed again under its project.
    assert_eq!(list["inbox"][0]["threads"][0]["id"].as_str(), Some(id.as_str()));

    // Found by search: by its new title, and by what the agent said (with the line it said it in).
    let found = phone.call("search", json!({ "query": "harness", "done": false })).await.unwrap();
    assert_eq!(found["groups"][0]["threads"][0]["id"].as_str(), Some(id.as_str()), "{found}");
    let found = phone.call("search", json!({ "query": "it's a harness", "done": false })).await.unwrap();
    assert_eq!(found["groups"][0]["threads"][0]["snippet"].as_str().map(|s| s.contains("It's a harness")), Some(true), "{found}");
    assert!(phone.call("search", json!({ "query": "nowhere to be found", "done": false })).await.unwrap()["groups"].as_array().unwrap().is_empty());

    // Reconnecting: sign in with the token, and the thread reads the same.
    drop(phone);
    let mut phone = Phone::new(port).await;
    phone.call("signIn", json!({ "token": token })).await.unwrap();
    let again: ThreadView = serde_json::from_value(phone.call("open", json!({ "threadId": id })).await.unwrap()).unwrap();
    assert_eq!(replies(&again), replies(&view));
    assert_eq!(users(&again), 2);

    // Forgotten on the Mac: the token stops working.
    let device = server.mobile().unwrap().state().devices[0].id.clone();
    server.mobile().unwrap().forget(&device);
    let mut phone = Phone::new(port).await;
    assert_eq!(phone.call("signIn", json!({ "token": token })).await.unwrap_err().0, -32012);
    server.host().shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_sends_pictures_pastes_and_files_and_fetches_them_back() {
    use base64::Engine as _;
    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let unb64 = |s: &Value| base64::engine::general_purpose::STANDARD.decode(s.as_str().unwrap()).unwrap();
    let (server, port, code, tmp) = server(r#"{"turns": [{"prompt": "look at these", "steps": [{"type": "text", "text": "Seen."}]}]}"#).await;
    let mut phone = Phone::new(port).await;
    phone.call("pair", json!({ "code": code, "deviceName": "iPhone" })).await.unwrap();
    let project = tmp.path().join("project").display().to_string();
    let id = phone.call("newThread", json!({ "project": project })).await.unwrap()["id"].as_str().unwrap().to_string();
    let mut view: ThreadView = serde_json::from_value(phone.call("open", json!({ "threadId": id })).await.unwrap()).unwrap();

    // A 1×1 PNG, a long paste (in two chunks), and a file.
    let png = base64::engine::general_purpose::STANDARD
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
        .unwrap();
    let paste = "line\n".repeat(1000);
    let file = b"%PDF-1.4 not really".to_vec();
    let mut ids = Vec::new();
    for (kind, name, mime, bytes) in [("image", "shot.png", "image/png", png.clone()), ("text", "Pasted text", "text/plain", paste.clone().into_bytes()), ("file", "notes.pdf", "application/pdf", file.clone())] {
        let started = phone.call("uploadStart", json!({ "threadId": id, "kind": kind, "name": name, "mime": mime, "size": bytes.len() })).await.unwrap();
        let upload = started["uploadId"].as_str().unwrap().to_string();
        let half = bytes.len() / 2;
        phone.call("uploadChunk", json!({ "uploadId": upload, "offset": 0, "data": b64(&bytes[..half]) })).await.unwrap();
        phone.call("uploadChunk", json!({ "uploadId": upload, "offset": half, "data": b64(&bytes[half..]) })).await.unwrap();
        let kept = phone.call("uploadFinish", json!({ "uploadId": upload })).await.unwrap();
        assert_eq!(kept["kind"], kind, "{kept}");
        ids.push(upload);
    }
    // A message can't carry what wasn't uploaded for it.
    assert_eq!(phone.call("send", json!({ "threadId": id, "messageId": "x", "text": "", "attachments": ["nope"] })).await.unwrap_err().0, -32016);
    phone.call("send", json!({ "threadId": id, "messageId": "m1", "text": "look at these", "attachments": ids })).await.unwrap();
    phone.follow(&id, &mut view, |v| replies(v) == "Seen.").await;
    let Some(Block::User { attachments, .. }) = view.blocks.first() else { panic!("{:#?}", view.blocks) };
    let kinds: Vec<_> = attachments.iter().map(|a| serde_json::to_value(a.kind).unwrap()).collect();
    assert_eq!(kinds, [json!("image"), json!("text"), json!("file")]);
    assert_eq!((attachments[0].width, attachments[1].chars), (Some(1), Some(5000)));
    assert!(attachments[1].preview.as_deref().is_some_and(|p| p.starts_with("line\nline")));
    assert_eq!(attachments[2].name.as_deref(), Some("notes.pdf"));

    // Fetched back: the picture's thumbnail, the paste whole, the file whole.
    let fetch = |att: &str, thumbnail: bool| json!({ "threadId": id, "attachmentId": att, "thumbnail": thumbnail, "offset": 0 });
    let thumb = phone.call("fetch", fetch(&attachments[0].id, true)).await.unwrap();
    // A JPEG, or a PNG when the picture is transparent (this one's pixel is): as it says.
    let data = unb64(&thumb["data"]);
    match thumb["mime"].as_str() {
        Some("image/jpeg") => assert!(data.starts_with(&[0xff, 0xd8])),
        Some("image/png") => assert!(data.starts_with(&[0x89, b'P', b'N', b'G'])),
        other => panic!("{other:?}"),
    }
    let text = phone.call("fetch", fetch(&attachments[1].id, false)).await.unwrap();
    assert_eq!(String::from_utf8(unb64(&text["data"])).unwrap(), paste);
    let got = phone.call("fetch", fetch(&attachments[2].id, false)).await.unwrap();
    assert_eq!((unb64(&got["data"]), got["size"].as_u64()), (file.clone(), Some(file.len() as u64)));
    // Nothing else on the computer can be asked for.
    assert!(phone.call("fetch", fetch("0123456789abcdef", false)).await.is_err());
    server.host().shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_phone_apps_page_can_connect() {
    let (server, port, _, _tmp) = server(r#"{"turns": []}"#).await;
    assert!(connect(port, "https://evil.example").await.is_err(), "another site's page is refused");
    // Something that isn't the hello first: closed.
    let mut ws = connect(port, "https://space.brijesh.dev").await.unwrap();
    ws.send(Message::text(json!({ "jsonrpc": "2.0", "id": 1, "method": "threads", "params": {} }).to_string())).await.unwrap();
    let next = tokio::time::timeout(Duration::from_secs(5), ws.next()).await.unwrap();
    assert!(matches!(next, None | Some(Ok(Message::Close(_))) | Some(Err(_))), "{next:?}");
    server.host().shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_sent_while_a_turn_runs_waits_and_stop_gives_it_back() {
    let (server, port, code, tmp) = server(r#"{"turns": [{"prompt": "long", "steps": [{"type": "text", "text": "working"}, {"type": "hold"}]}]}"#).await;
    let mut phone = Phone::new(port).await;
    phone.call("pair", json!({ "code": code, "deviceName": "iPhone" })).await.unwrap();
    let project = tmp.path().join("project").display().to_string();
    let id = phone.call("newThread", json!({ "project": project })).await.unwrap()["id"].as_str().unwrap().to_string();
    let mut view: ThreadView = serde_json::from_value(phone.call("open", json!({ "threadId": id })).await.unwrap()).unwrap();
    phone.call("send", json!({ "threadId": id, "messageId": "a", "text": "long" })).await.unwrap();
    phone.follow(&id, &mut view, |v| replies(v).contains("working")).await;
    assert!(view.head.running);
    let sent = phone.call("send", json!({ "threadId": id, "messageId": "b", "text": "next" })).await.unwrap();
    assert_eq!(sent["queued"], true);
    phone.follow(&id, &mut view, |v| v.head.queued.len() == 1).await;
    let returned = phone.call("stop", json!({ "threadId": id })).await.unwrap();
    assert_eq!(returned[0]["text"], "next");
    phone.follow(&id, &mut view, |v| !v.head.running && v.head.queued.is_empty()).await;
    assert!(view.blocks.iter().any(|b| matches!(b, Block::Divider { note, .. } if note == "Stopped")), "{:#?}", view.blocks);
    server.host().shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_sees_a_new_build_and_switches_to_it() {
    use space_core::remote::{Update, UpdateKind, UpdateStage};
    let (server, port, code, _tmp) = server(r#"{"turns": []}"#).await;
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    {
        let asked = asked.clone();
        server.on_apply(move |a| asked.lock().unwrap().push(a));
    }
    let ready = |version: &str| Update { version: version.into(), stage: UpdateStage::Ready, kind: Some(UpdateKind::Server), waiting_for_idle: false, error: None };
    server.set_update(Some(ready("aaaaaaa")));

    // Signing in says what's ready.
    let mut phone = Phone::new(port).await;
    let paired = phone.call("pair", json!({ "code": code, "deviceName": "iPhone" })).await.unwrap();
    let signed = phone.call("signIn", json!({ "token": paired["token"] })).await.unwrap();
    assert_eq!(signed["update"]["version"], "aaaaaaa");
    assert_eq!(signed["update"]["stage"], "ready");
    assert_eq!(signed["update"]["kind"], "server");
    assert_eq!(signed["update"]["working"], 0);

    // A newer build comes: the phone is told.
    server.set_update(Some(ready("bbbbbbb")));
    let note = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let m = recv(&mut phone.ws).await;
            if m["method"] == "updateChanged" {
                return m;
            }
        }
    })
    .await
    .expect("told of the new build");
    assert_eq!(note["params"]["update"]["version"], "bbbbbbb");

    // Only the build the phone showed is switched to (one sent again after a switch does nothing).
    let stale = phone.call("applyUpdate", json!({ "version": "aaaaaaa", "whenIdle": false })).await.unwrap_err();
    assert_eq!(stale.0, -32014, "{stale:?}");
    assert!(asked.lock().unwrap().is_empty());
    phone.call("applyUpdate", json!({ "version": "bbbbbbb", "whenIdle": true })).await.unwrap();
    assert_eq!(*asked.lock().unwrap(), vec![space_server::Apply { when_idle: true, from_phone: true }]);

    // Switching: the phone is told before the connection drops.
    server.mobile().unwrap().switching(Some("bbbbbbb".into()));
    let note = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let m = recv(&mut phone.ws).await;
            if m["method"] == "updateChanged" {
                return m;
            }
        }
    })
    .await
    .expect("told of the switch");
    assert_eq!(note["params"]["update"]["stage"], "switching");
    assert!(server.mobile().unwrap().phone_signed_in());
    server.host().shutdown();
}
