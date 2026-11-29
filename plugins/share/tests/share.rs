//! End to end: the real share plugin behind the host, a fake GitHub CLI (`tests/fake-gh`) in
//! place of `gh`. Every way a share can go: made, updated, made again when its gist went, each
//! thing `gh` can be missing, taken down (and with the thread), and kept across restarts.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use space_core::protocol::service::{ShareProblem, SharePublish, SharePublished};
use space_core::{DiscoveryOptions, Host, HostOptions, Secrets};

const PLUGIN: &str = env!("CARGO_BIN_EXE_space-share");
const VIEWER: &str = "https://viewer.test/t";

/// A test's world: the plugin's folder, Space's folder, and the fake `gh`'s.
struct World {
    tmp: tempfile::TempDir,
}

impl World {
    /// `gh`: the GitHub CLI the plugin runs (`None`: not installed).
    fn new(gh: Option<&Path>) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let fake = tmp.path().join("fake");
        std::fs::create_dir_all(&fake).unwrap();
        let gh = gh.map_or_else(|| tmp.path().join("no-gh-here"), Path::to_path_buf);
        let dir = tmp.path().join("plugins/share");
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = format!(
            "id='share'\nname='Share'\nversion='1'\nprovides=['share']\nobserves=['thread/deleted']\nuses=['read:transcript']\n\
             [run]\ncommand='{PLUGIN}'\n[run.env]\nSPACE_SHARE_GH='{}'\nSPACE_SHARE_VIEWER='{VIEWER}'\nFAKE_GH_DIR='{}'\n",
            gh.display(),
            fake.display()
        );
        std::fs::write(dir.join("space-plugin.toml"), manifest).unwrap();
        Self { tmp }
    }

    fn with_fake_gh() -> Self {
        Self::new(Some(&fake_gh()))
    }

    fn fake(&self) -> PathBuf {
        self.tmp.path().join("fake")
    }

    /// How the fake `gh`'s `auth status` (or `api`) goes from now on.
    fn set(&self, what: &str, mode: &str) {
        std::fs::write(self.fake().join(what), mode).unwrap();
    }

    /// The gist deleted on GitHub.
    fn delete_on_github(&self, id: &str) {
        std::fs::create_dir_all(self.fake().join("gone")).unwrap();
        std::fs::write(self.fake().join("gone").join(id), "").unwrap();
    }

    /// The body last sent for gist `id`.
    fn gist(&self, id: &str) -> Value {
        serde_json::from_str(&std::fs::read_to_string(self.fake().join("gists").join(format!("{id}.json"))).unwrap()).unwrap()
    }

    fn gone(&self, id: &str) -> bool {
        self.fake().join("gone").join(id).exists()
    }

    /// Every call the fake `gh` got.
    fn log(&self) -> Vec<String> {
        std::fs::read_to_string(self.fake().join("log")).unwrap_or_default().lines().map(String::from).collect()
    }

    fn api_calls(&self, method: &str) -> usize {
        self.log().iter().filter(|l| l.starts_with("api") && l.contains(&format!("--method {method}"))).count()
    }

    fn space_dir(&self) -> PathBuf {
        self.tmp.path().join("space")
    }

    async fn host(&self) -> Host {
        let options = HostOptions {
            project_dir: self.tmp.path().to_path_buf(),
            discovery: DiscoveryOptions { bundled_roots: vec![self.tmp.path().join("plugins")], user_root: None, project_root: None },
            secrets: Secrets::new("dev.brijesh.space.test.share"),
            held_recheck: Duration::from_secs(60),
            space_dir: Some(self.space_dir()),
            keeper: None,
        };
        let host = Host::new(tokio::runtime::Handle::current(), options).0;
        host.start_services().await;
        assert!(host.has_share());
        host
    }
}

fn fake_gh() -> PathBuf {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fake-gh");
    use std::os::unix::fs::PermissionsExt as _;
    let mut perms = std::fs::metadata(&path).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&path, perms).unwrap();
    path
}

fn thread(id: &str, items: Vec<Value>) -> SharePublish {
    SharePublish { thread_id: id.into(), title: "Fix the login page".into(), project: "app".into(), model: Some("Opus 5.5".into()), created_ms: 7, items }
}

fn items() -> Vec<Value> {
    vec![
        json!({"User": {"text": "fix it", "quote": null, "attachments": [], "images": [], "texts": [], "at_ms": 1, "id": "m1", "steered": false}}),
        json!({"Agent": "Done."}),
        json!({"TurnEnd": {"reason": "end_turn", "at_ms": 2, "usage": null}}),
    ]
}

/// The lines of a gist's `thread.jsonl`.
fn thread_lines(gist: &Value) -> Vec<Value> {
    gist["files"]["thread.jsonl"]["content"].as_str().unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn shared(p: &SharePublished) -> String {
    assert!(p.problem.is_none(), "{p:?}");
    p.share.as_ref().expect("a share").url.clone()
}

fn problem(p: &SharePublished) -> &ShareProblem {
    assert!(p.share.is_none(), "{p:?}");
    p.problem.as_ref().expect("a problem")
}

#[tokio::test(flavor = "multi_thread")]
async fn sharing_makes_a_secret_gist_and_a_link_that_stays() {
    let world = World::with_fake_gh();
    let host = world.host().await;

    let first = host.share_publish(thread("t1", items())).await.unwrap();
    assert_eq!(shared(&first), format!("{VIEWER}#ada/gist1"));
    let gist = world.gist("gist1");
    assert_eq!(gist["public"], false, "secret, not listed");
    assert_eq!(gist["description"], "Space thread: Fix the login page");
    let lines = thread_lines(&gist);
    assert_eq!((lines[0]["space"].as_str(), lines[0]["version"].as_u64(), lines[0]["project"].as_str()), (Some("thread"), Some(1), Some("app")));
    assert_eq!(&lines[1..], &items()[..]);
    // It checked gh could first, then made one gist.
    assert!(world.log()[0].starts_with("auth status --json hosts --active --hostname github.com"), "{:?}", world.log());
    assert_eq!(world.api_calls("POST"), 1);

    let list = host.share_list().await.unwrap().shares;
    assert_eq!(list["t1"].url, format!("{VIEWER}#ada/gist1"));
    assert_eq!(list["t1"].published_ms, first.share.as_ref().unwrap().published_ms);

    // Sharing again updates the same gist: the link doesn't change.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let mut more = items();
    more.push(json!({"Agent": "And one more thing."}));
    let second = host.share_publish(thread("t1", more)).await.unwrap();
    assert_eq!(shared(&second), shared(&first));
    assert!(second.share.as_ref().unwrap().published_ms > first.share.as_ref().unwrap().published_ms);
    assert_eq!((world.api_calls("POST"), world.api_calls("PATCH")), (1, 1));
    assert_eq!(thread_lines(&world.gist("gist1")).len(), 5);

    // Another thread: its own gist.
    let other = host.share_publish(thread("t2", items())).await.unwrap();
    assert_eq!(shared(&other), format!("{VIEWER}#ada/gist2"));
    assert_eq!(host.share_list().await.unwrap().shares.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn images_go_up_with_the_thread_and_leave_with_it() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    let image = world.tmp.path().join("abc.jpg");
    std::fs::write(&image, b"jpeg bytes").unwrap();
    let with_image = |path: &Path| {
        vec![json!({"User": {"text": "look", "quote": null, "attachments": [], "texts": [], "at_ms": 1, "id": "m1", "steered": false,
            "images": [{"path": path.to_str().unwrap(), "mime": "image/jpeg", "width": 2, "height": 2}]}})]
    };
    shared(&host.share_publish(thread("t1", with_image(&image))).await.unwrap());
    let gist = world.gist("gist1");
    assert_eq!(gist["files"]["abc.jpg.b64"]["content"], "anBlZyBieXRlcw==");
    assert_eq!(thread_lines(&gist)[1]["User"]["images"][0]["path"], "abc.jpg");

    // Shared again without it (a rewind took that message away): the gist drops the file.
    shared(&host.share_publish(thread("t1", items())).await.unwrap());
    let gist = world.gist("gist1");
    assert!(gist["files"]["abc.jpg.b64"].is_null() && gist["files"].get("abc.jpg.b64").is_some(), "{gist}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_home_folder_never_leaves_the_mac() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    // The plugin gets Space's HOME.
    let home = std::env::var("HOME").unwrap();
    let mut items = items();
    items.push(json!({"Tool": {"id": "c1", "title": format!("read: {home}/app/src/main.rs"), "kind": "read", "status": "Completed",
        "output": format!("{home}/app/src/main.rs"), "locations": [format!("{home}/app/src/main.rs")], "blocked": null, "held": null}}));
    shared(&host.share_publish(thread("t1", items)).await.unwrap());
    let content = world.gist("gist1")["files"]["thread.jsonl"]["content"].as_str().unwrap().to_string();
    assert!(!content.contains(&home), "{content}");
    assert!(content.contains("read: ~/app/src/main.rs"), "{content}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gist_deleted_on_github_is_made_again() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    shared(&host.share_publish(thread("t1", items())).await.unwrap());
    world.delete_on_github("gist1");
    let again = host.share_publish(thread("t1", items())).await.unwrap();
    assert_eq!(shared(&again), format!("{VIEWER}#ada/gist2"));
    assert_eq!(host.share_list().await.unwrap().shares["t1"].url, format!("{VIEWER}#ada/gist2"));
    // The new gist has no `null`s for the old one's files.
    assert!(world.gist("gist2")["files"].as_object().unwrap().values().all(|f| !f.is_null()));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_gh_it_says_how_to_get_it() {
    let world = World::new(None);
    let host = world.host().await;
    let p = host.share_publish(thread("t1", items())).await.unwrap();
    let p = problem(&p);
    assert!(p.message.starts_with("Install the GitHub CLI"), "{p:?}");
    // With Homebrew here, a command installs it (and signs in).
    if Path::new("/opt/homebrew/bin/brew").is_file() || Path::new("/usr/local/bin/brew").is_file() {
        assert_eq!(p.fix.as_ref().map(|f| (f.label.as_str(), f.command.as_str())), Some(("Install…", "brew install gh && gh auth login")));
    } else {
        assert_eq!(p.fix, None);
    }
    assert!(host.share_list().await.unwrap().shares.is_empty());
    // Stopping a share that isn't there needs nothing.
    host.share_unpublish("t1").await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn each_thing_gh_can_lack_has_its_fix() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    let fix = |p: &SharePublished| {
        let p = problem(p);
        (p.message.clone(), p.fix.as_ref().map(|f| (f.label.clone(), f.command.clone())))
    };
    let sign_in = ("Sign in to GitHub to share".to_string(), Some(("Sign In…".to_string(), "gh auth login".to_string())));

    world.set("auth", "signed-out");
    assert_eq!(fix(&host.share_publish(thread("t1", items())).await.unwrap()), sign_in);
    // A token GitHub turned down: the same.
    world.set("auth", "error");
    assert_eq!(fix(&host.share_publish(thread("t1", items())).await.unwrap()), sign_in);
    world.set("auth", "no-scope");
    assert_eq!(
        fix(&host.share_publish(thread("t1", items())).await.unwrap()),
        ("Let the GitHub CLI create gists to share".to_string(), Some(("Allow…".to_string(), "gh auth refresh -h github.com -s gist".to_string())))
    );
    // Nothing was uploaded for any of them.
    assert_eq!(world.api_calls("POST"), 0);

    // Signed out between the check and the upload.
    world.set("auth", "ok");
    world.set("api", "signed-out");
    assert_eq!(fix(&host.share_publish(thread("t1", items())).await.unwrap()), sign_in);
    assert!(host.share_list().await.unwrap().shares.is_empty());

    // Once fixed, it shares.
    world.set("api", "ok");
    shared(&host.share_publish(thread("t1", items())).await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn failures_say_what_went_wrong_and_keep_nothing() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    world.set("auth", "timeout");
    let e = host.share_publish(thread("t1", items())).await.unwrap_err().to_string();
    assert!(e.contains("Couldn't reach GitHub"), "{e}");

    world.set("auth", "ok");
    world.set("api", "fail");
    let e = host.share_publish(thread("t1", items())).await.unwrap_err().to_string();
    assert!(e.contains("GitHub answered: Server Error (HTTP 500)"), "{e}");
    assert!(host.share_list().await.unwrap().shares.is_empty());

    // A thread too long for GitHub's raw files.
    world.set("api", "ok");
    let posts = world.api_calls("POST");
    let huge = vec![json!({"Agent": "x".repeat(11 * 1024 * 1024)})];
    let e = host.share_publish(thread("t1", huge)).await.unwrap_err().to_string();
    assert!(e.contains("too long to share"), "{e}");
    assert_eq!(world.api_calls("POST"), posts, "nothing uploaded");

    // An update that fails leaves the link as it was.
    let link = shared(&host.share_publish(thread("t1", items())).await.unwrap());
    world.set("api", "fail");
    assert!(host.share_publish(thread("t1", items())).await.is_err());
    assert_eq!(host.share_list().await.unwrap().shares["t1"].url, link);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gh_too_old_for_status_json_still_shares() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    world.set("auth", "old");
    assert_eq!(shared(&host.share_publish(thread("t1", items())).await.unwrap()), format!("{VIEWER}#ada/gist1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_sharing_deletes_the_gist() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    shared(&host.share_publish(thread("t1", items())).await.unwrap());

    // It fails: the share stays, and says why.
    world.set("api", "fail");
    let e = host.share_unpublish("t1").await.unwrap_err().to_string();
    assert!(e.contains("GitHub answered: Server Error (HTTP 500)"), "{e}");
    world.set("api", "signed-out");
    let e = host.share_unpublish("t1").await.unwrap_err().to_string();
    assert!(e.contains("Sign in to GitHub (gh auth login) to stop sharing"), "{e}");
    assert!(host.share_list().await.unwrap().shares.contains_key("t1"));

    world.set("api", "ok");
    host.share_unpublish("t1").await.unwrap();
    assert!(world.gone("gist1"));
    assert!(host.share_list().await.unwrap().shares.is_empty());
    // Again: nothing to do, nothing asked of GitHub.
    let calls = world.log().len();
    host.share_unpublish("t1").await.unwrap();
    assert_eq!(world.log().len(), calls);

    // A gist someone deleted on GitHub already: stopping still works.
    shared(&host.share_publish(thread("t2", items())).await.unwrap());
    world.delete_on_github("gist2");
    host.share_unpublish("t2").await.unwrap();
    assert!(host.share_list().await.unwrap().shares.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn deleting_a_thread_takes_its_link_down() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    shared(&host.share_publish(thread("t1", items())).await.unwrap());
    shared(&host.share_publish(thread("t2", items())).await.unwrap());
    // No session store here: the delete itself fails, but plugins hear of it first.
    let _ = host.delete_thread("t1").await;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while host.share_list().await.unwrap().shares.contains_key("t1") {
        assert!(std::time::Instant::now() < deadline, "the link outlived its thread");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(world.gone("gist1"));
    assert!(!world.gone("gist2"), "only that thread's");
}

#[tokio::test(flavor = "multi_thread")]
async fn links_are_remembered_across_restarts() {
    let world = World::with_fake_gh();
    let link = {
        let host = world.host().await;
        let link = shared(&host.share_publish(thread("t1", items())).await.unwrap());
        host.shutdown();
        link
    };
    assert!(world.space_dir().join("share/shares.json").is_file());
    let host = world.host().await;
    assert_eq!(host.share_list().await.unwrap().shares["t1"].url, link);
    // And it's still the same gist that sharing again updates.
    assert_eq!(shared(&host.share_publish(thread("t1", items())).await.unwrap()), link);
    assert_eq!(world.api_calls("POST"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn sharing_twice_at_once_makes_one_gist() {
    let world = World::with_fake_gh();
    let host = world.host().await;
    world.set("api", "slow");
    let (a, b) = tokio::join!(host.share_publish(thread("t1", items())), host.share_publish(thread("t1", items())));
    assert_eq!(shared(&a.unwrap()), shared(&b.unwrap()));
    assert_eq!((world.api_calls("POST"), world.api_calls("PATCH")), (1, 1));
}
