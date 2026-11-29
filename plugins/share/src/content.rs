//! What a shared thread's gist holds: `thread.jsonl` (a header line, then one transcript item
//! per line), and each image (base64, `<name>.b64`) and long paste (`<name>`) it shows. Nothing
//! names a place on this Mac: images, pastes and attachments go by their files' names, and the
//! home folder is written `~`.

use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine as _;
use serde_json::{Value, json};
use space_plugin::protocol::service::SharePublish;

/// The transcript's file.
pub const THREAD_FILE: &str = "thread.jsonl";
/// The format the viewer reads (its header's `version`).
pub const VERSION: u32 = 1;
/// GitHub serves a gist's raw file whole up to 10 MB.
pub const MAX_FILE: usize = 10 * 1024 * 1024;

/// A gist's files, by name.
pub type Files = BTreeMap<String, String>;

/// Why a thread can't be shared as it is.
#[derive(Debug, PartialEq, Eq)]
pub enum TooBig {
    Thread,
}

/// The gist's files for `request`, published at `now_ms`; `home`: the home folder, written `~`.
/// An image or paste whose file is gone (or too big) is left out.
pub fn files(request: &SharePublish, home: Option<&str>, now_ms: u64) -> Result<Files, TooBig> {
    let mut files = Files::new();
    let home = home.map(|h| h.trim_end_matches('/')).filter(|h| !h.is_empty());
    let mut lines = Vec::with_capacity(request.items.len() + 1);
    let mut header = json!({
        "space": "thread",
        "version": VERSION,
        "title": request.title,
        "project": request.project,
        "model": request.model,
        "createdMs": request.created_ms,
        "publishedMs": now_ms,
    });
    if let Some(home) = home {
        tilde(&mut header, home);
    }
    lines.push(header.to_string());
    for item in &request.items {
        let mut item = item.clone();
        if let Some(user) = item.get_mut("User") {
            local_files(user, &mut files);
        }
        if let Some(home) = home {
            tilde(&mut item, home);
        }
        lines.push(item.to_string());
    }
    let thread = lines.join("\n") + "\n";
    if thread.len() > MAX_FILE {
        return Err(TooBig::Thread);
    }
    files.insert(THREAD_FILE.to_string(), thread);
    Ok(files)
}

/// A user message's images, pastes and attachments: by their files' names, the images and
/// pastes uploaded alongside.
fn local_files(user: &mut Value, files: &mut Files) {
    let name = |path: &str| Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned());
    if let Some(images) = user.get_mut("images").and_then(Value::as_array_mut) {
        images.retain_mut(|image| {
            let Some(path) = image["path"].as_str().map(str::to_string) else { return false };
            let (Some(file), Ok(bytes)) = (name(&path), std::fs::read(&path)) else { return false };
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            if encoded.len() > MAX_FILE {
                return false;
            }
            files.insert(format!("{file}.b64"), encoded);
            image["path"] = Value::String(file);
            true
        });
    }
    if let Some(texts) = user.get_mut("texts").and_then(Value::as_array_mut) {
        texts.retain_mut(|text| {
            let Some(path) = text["path"].as_str().map(str::to_string) else { return false };
            let (Some(file), Ok(content)) = (name(&path), std::fs::read_to_string(&path)) else { return false };
            if content.len() > MAX_FILE || file == THREAD_FILE {
                return false;
            }
            files.insert(file.clone(), content);
            text["path"] = Value::String(file);
            true
        });
    }
    if let Some(attachments) = user.get_mut("attachments").and_then(Value::as_array_mut) {
        for a in attachments.iter_mut() {
            if let Some(file) = a.as_str().and_then(name) {
                *a = Value::String(file);
            }
        }
    }
}

/// Every string in `value` with `home` (no trailing slash) written `~`.
fn tilde(value: &mut Value, home: &str) {
    match value {
        Value::String(s) => {
            if s.contains(home) {
                *s = replace_home(s, home);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|v| tilde(v, home)),
        Value::Object(o) => o.values_mut().for_each(|v| tilde(v, home)),
        _ => {}
    }
}

/// `home` written `~` where it's a whole folder: `/Users/ada/x` and `/Users/ada` become `~/x`
/// and `~`; `/Users/adam` stays.
fn replace_home(s: &str, home: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find(home) {
        let after = &rest[at + home.len()..];
        let whole = after.chars().next().is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'));
        out.push_str(&rest[..at]);
        out.push_str(if whole { "~" } else { home });
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The gist's body: `files` as they are now, and `null` for each of `before` that's gone, so an
/// update removes it.
pub fn body(title: &str, files: &Files, before: &[String]) -> Value {
    let mut map = serde_json::Map::new();
    for (name, content) in files {
        map.insert(name.clone(), json!({ "content": content }));
    }
    for name in before.iter().filter(|n| !files.contains_key(*n)) {
        map.insert(name.clone(), Value::Null);
    }
    let title = title.trim();
    let description = if title.is_empty() { "Space thread".to_string() } else { format!("Space thread: {title}") };
    json!({ "description": description, "public": false, "files": map })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(items: Vec<Value>) -> SharePublish {
        SharePublish {
            thread_id: "t1".into(),
            title: "Fix the build in /Users/ada/code".into(),
            project: "code".into(),
            model: Some("Opus 5.5".into()),
            created_ms: 10,
            items,
        }
    }

    fn lines(files: &Files) -> Vec<Value> {
        files[THREAD_FILE].lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn the_header_comes_first_then_each_item() {
        let items = vec![json!({"Agent": "hi"}), json!({"TurnEnd": {"reason": "end_turn", "at_ms": 5, "usage": null}})];
        let files = files(&request(items.clone()), None, 99).unwrap();
        let l = lines(&files);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0]["space"], "thread");
        assert_eq!(l[0]["version"], VERSION);
        assert_eq!(l[0]["project"], "code");
        assert_eq!(l[0]["model"], "Opus 5.5");
        assert_eq!((l[0]["createdMs"].as_u64(), l[0]["publishedMs"].as_u64()), (Some(10), Some(99)));
        assert_eq!(&l[1..], &items[..]);
        assert_eq!(files.len(), 1);
    }

    #[test]
    fn the_home_folder_is_written_tilde() {
        let items = vec![
            json!({"Tool": {"title": "bash: ls /Users/ada/code", "output": "/Users/ada/code/a.rs\n/Users/adam/b.rs\n/Users/ada"}}),
            json!({"Agent": "See `/Users/ada/code/x.rs:3`."}),
        ];
        let files = files(&request(items), Some("/Users/ada/"), 1).unwrap();
        let text = &files[THREAD_FILE];
        assert!(!text.contains("/Users/ada/") && !text.contains("/Users/ada\""), "{text}");
        let l = lines(&files);
        assert_eq!(l[0]["title"], "Fix the build in ~/code");
        assert_eq!(l[1]["Tool"]["title"], "bash: ls ~/code");
        // Another user's folder that starts the same stays as it is.
        assert_eq!(l[1]["Tool"]["output"], "~/code/a.rs\n/Users/adam/b.rs\n~");
        assert_eq!(l[2]["Agent"], "See `~/code/x.rs:3`.");
        // No home (or "/"): left alone.
        let same = super::files(&request(vec![json!({"Agent": "/Users/ada/x"})]), Some("/"), 1).unwrap();
        assert_eq!(lines(&same)[1]["Agent"], "/Users/ada/x");
    }

    #[test]
    fn images_and_pastes_go_by_name_and_are_uploaded() {
        let tmp = tempfile::tempdir().unwrap();
        let image = tmp.path().join("abc.png");
        let paste = tmp.path().join("def.txt");
        std::fs::write(&image, [1u8, 2, 3]).unwrap();
        std::fs::write(&paste, "a long paste").unwrap();
        let user = json!({"User": {
            "text": "look",
            "images": [
                {"path": image.to_str().unwrap(), "mime": "image/png", "width": 1, "height": 1},
                {"path": tmp.path().join("gone.png").to_str().unwrap(), "mime": "image/png", "width": 1, "height": 1}
            ],
            "texts": [{"path": paste.to_str().unwrap(), "mime": "text/plain", "chars": 12}],
            "attachments": ["/Users/ada/secret/notes.md"],
            "quote": null, "at_ms": 1, "id": "m1", "steered": false
        }});
        let files = files(&request(vec![user]), Some("/Users/ada"), 1).unwrap();
        assert_eq!(files["abc.png.b64"], "AQID");
        assert_eq!(files["def.txt"], "a long paste");
        let u = &lines(&files)[1]["User"];
        // The missing image is left out; the rest go by name.
        assert_eq!(u["images"].as_array().unwrap().len(), 1);
        assert_eq!(u["images"][0]["path"], "abc.png");
        assert_eq!(u["texts"][0]["path"], "def.txt");
        assert_eq!(u["attachments"][0], "notes.md");
        assert!(!files[THREAD_FILE].contains(tmp.path().to_str().unwrap()));
    }

    #[test]
    fn a_thread_too_long_for_github_is_refused() {
        let big = "x".repeat(MAX_FILE);
        assert_eq!(files(&request(vec![json!({"Agent": big})]), None, 1), Err(TooBig::Thread));
    }

    #[test]
    fn the_body_removes_files_that_went() {
        let mut f = Files::new();
        f.insert(THREAD_FILE.into(), "x".into());
        f.insert("a.png.b64".into(), "y".into());
        let b = body("  Title ", &f, &["a.png.b64".into(), "old.png.b64".into(), THREAD_FILE.into()]);
        assert_eq!(b["description"], "Space thread: Title");
        assert_eq!(b["public"], false);
        assert_eq!(b["files"][THREAD_FILE]["content"], "x");
        assert_eq!(b["files"]["a.png.b64"]["content"], "y");
        assert!(b["files"]["old.png.b64"].is_null() && b["files"].get("old.png.b64").is_some());
        assert_eq!(body("", &f, &[])["description"], "Space thread");
    }
}
