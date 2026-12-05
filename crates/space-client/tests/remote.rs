//! The app and the server: a turn keeps going after its app leaves, and the next app finds it
//! running, reads the thread whole and follows the rest of it, every event once.

use std::path::{Path, PathBuf};
use std::time::Duration;

use space_core::protocol::service::ThreadMeta;
use space_core::{DiscoveryOptions, HostEvent, HostOptions, Secrets, SessionEvent, SessionState};
use space_server::{Options, Server};

fn target() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug")
}

/// Plugins: the stub agent playing `script`, and the session store.
fn root(script: &str) -> tempfile::TempDir {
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
    tmp
}

async fn connect(server: &std::sync::Arc<Server>) -> (space_client::Host, space_client::EventReceiver) {
    let (app_side, server_side) = tokio::io::duplex(1 << 20);
    let (r, w) = tokio::io::split(server_side);
    tokio::spawn(server.clone().serve(r, w));
    let (r, w) = tokio::io::split(app_side);
    space_client::Host::connect(r, w, true).await.unwrap()
}

/// Session events until `pred` holds for one (included).
async fn until(events: &mut space_client::EventReceiver, mut pred: impl FnMut(&SessionEvent) -> bool) -> Vec<SessionEvent> {
    let mut seen = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(e) = events.recv().await {
            if let HostEvent::Session { event, .. } = e {
                let done = pred(&event);
                seen.push(event);
                if done {
                    return;
                }
            }
        }
        panic!("events ended");
    })
    .await
    .expect("timed out");
    seen
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_outlives_its_app_and_the_next_app_follows_it() {
    let root = root(
        r#"{"turns": [{"prompt": "slow", "steps": [
            {"type": "text", "text": "first "}, {"type": "sleep", "ms": 600}, {"type": "text", "text": "second"}
        ]}]}"#,
    );
    let options = HostOptions {
        project_dir: root.path().to_path_buf(),
        discovery: DiscoveryOptions { bundled_roots: vec![root.path().join("plugins")], user_root: None, project_root: None },
        secrets: Secrets::new("dev.brijesh.space.test.client"),
        held_recheck: Duration::from_secs(60),
        space_dir: Some(root.path().join("space")),
        keeper: None,
    };
    let (core, core_events) = space_core::Host::new(tokio::runtime::Handle::current(), options);
    let server = Server::start(core, core_events, Options::default());

    // App A starts a slow turn, then quits while it runs.
    let (a, mut a_events) = connect(&server).await;
    a.start_services().await;
    assert!(a.has_session_store(), "the state arrived");
    let agent = a.start_agent("stub").await.unwrap();
    let session = agent.new_session_in(root.path(), Some("t1")).await.unwrap();
    a.save_thread_meta(ThreadMeta { id: "t1".into(), title: "slow".into(), project: root.path().display().to_string(), ..Default::default() });
    tokio::spawn({
        let session = session.clone();
        async move { session.prompt("slow").await }
    });
    until(&mut a_events, |e| matches!(e, SessionEvent::AgentText { text } if text.contains("first"))).await;
    assert!(session.is_running());
    a.close();
    drop((session, agent, a, a_events));

    // App B finds the session running, reads the thread and follows the rest.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (b, mut b_events) = connect(&server).await;
    let live = b.live_sessions();
    assert_eq!(live.len(), 1, "{live:?}");
    assert!(live[0].running && live[0].thread_id.as_deref() == Some("t1"));
    let session = b.adopt_session(&live[0]).unwrap();
    assert!(session.is_running());
    let (_, loaded, _) = b.load_thread("t1").await.unwrap();
    let after = until(&mut b_events, |e| matches!(e, SessionEvent::TurnEnded { .. })).await;
    let mut state = SessionState::new("t1");
    loaded.iter().chain(&after).for_each(|e| state.apply(e));
    let text: String = state.items.iter().filter_map(|i| if let space_core::TranscriptItem::Agent(t) = i { Some(t.as_str()) } else { None }).collect();
    assert_eq!(text, "first second", "every event once");
    assert!(!state.running && !session.is_running());

    // And B can go on in it.
    assert_eq!(session.prompt("hello").await.unwrap(), "end_turn");
    server.host().shutdown();
}

/// A connection as the `space` command makes one: no hello, only `cli.*` requests.
async fn cli(server: &std::sync::Arc<Server>) -> space_plugin::rpc::Peer {
    use futures::FutureExt as _;
    let (cli_side, server_side) = tokio::io::duplex(1 << 16);
    let (r, w) = tokio::io::split(server_side);
    tokio::spawn(server.clone().serve(r, w));
    let (r, w) = tokio::io::split(cli_side);
    let refuse = std::sync::Arc::new(|m: String, _| async move { Err(space_plugin::rpc::RpcError::method_not_found(&m)) }.boxed());
    space_plugin::rpc::Peer::spawn(r, w, refuse, std::sync::Arc::new(|_, _| {})).0
}

#[tokio::test(flavor = "multi_thread")]
async fn space_asks_the_app_to_open_things() {
    use space_core::remote::{self, FolderThread, OpenRequest, ServerStatus};
    let root = root(r#"{"turns": []}"#);
    let options = HostOptions {
        project_dir: root.path().to_path_buf(),
        discovery: DiscoveryOptions { bundled_roots: vec![root.path().join("plugins")], user_root: None, project_root: None },
        secrets: Secrets::new("dev.brijesh.space.test.client"),
        held_recheck: Duration::from_secs(60),
        space_dir: Some(root.path().join("space")),
        keeper: None,
    };
    let (core, core_events) = space_core::Host::new(tokio::runtime::Handle::current(), options);
    let server = Server::start(core, core_events, Options::default());
    let project = root.path().canonicalize().unwrap();

    // An app that's starting (it hasn't listed its threads): what `space` asks waits for it.
    let (app, mut events) = connect(&server).await;
    app.start_services().await;
    let peer = cli(&server).await;
    assert_eq!(server.app_count(), 1, "`space` isn't an app");
    let first = OpenRequest { dir: project.clone(), prompt: Some("hello".into()), ..Default::default() };
    let asked = tokio::spawn({
        let (peer, first) = (peer.clone(), first.clone());
        async move { peer.request(remote::CLI_OPEN, serde_json::json!([first]), None).await }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!asked.is_finished(), "not taken yet");
    assert_eq!(app.take_opens().await.unwrap(), vec![first]);
    tokio::time::timeout(Duration::from_secs(5), asked).await.unwrap().unwrap().expect("`space` hears it was taken");

    // From then on, it comes at once.
    let second = OpenRequest { dir: project.clone(), thread: Some("t1".into()), ..Default::default() };
    peer.request(remote::CLI_OPEN, serde_json::json!([second.clone()]), None).await.unwrap();
    let got = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(HostEvent::OpenRequested { request }) = events.recv().await {
                return request;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(got, second);

    // Not a folder: refused before the app hears of it.
    let nowhere = OpenRequest { dir: project.join("nope"), ..Default::default() };
    assert!(peer.request(remote::CLI_OPEN, serde_json::json!([nowhere]), None).await.is_err());

    // The folder's threads, newest first, done ones last; another folder's aren't among them.
    let meta = |id: &str, dir: &Path, sent: u64, done: Option<u64>| ThreadMeta {
        id: id.into(),
        title: id.into(),
        project: dir.display().to_string(),
        created_ms: 1,
        last_sent_ms: Some(sent),
        done_ms: done,
        ..Default::default()
    };
    let other = project.join("other");
    std::fs::create_dir_all(&other).unwrap();
    app.save_thread_meta(meta("old", &project, 10, None));
    app.save_thread_meta(meta("new", &project, 20, None));
    app.save_thread_meta(meta("done", &project, 30, Some(31)));
    app.save_thread_meta(meta("elsewhere", &other, 40, None));
    app.flush_saves(Duration::from_secs(5)).await;
    let threads: Vec<FolderThread> = serde_json::from_value(peer.request(remote::CLI_THREADS, serde_json::json!([project]), None).await.unwrap()).unwrap();
    let ids: Vec<(&str, bool)> = threads.iter().map(|t| (t.id.as_str(), t.done)).collect();
    assert_eq!(ids, [("new", false), ("old", false), ("done", true)]);
    let none: Vec<FolderThread> = serde_json::from_value(peer.request(remote::CLI_THREADS, serde_json::json!([project.join("other/..").join("nope")]), None).await.unwrap()).unwrap();
    assert!(none.is_empty());

    let status: ServerStatus = serde_json::from_value(peer.request(remote::CLI_STATUS, serde_json::json!([]), None).await.unwrap()).unwrap();
    assert!(status.app_open && status.threads.is_empty() && status.stops.is_none(), "{status:?}");
    server.host().shutdown();
}
