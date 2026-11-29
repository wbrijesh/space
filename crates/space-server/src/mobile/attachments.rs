//! Attachments to and from a phone.
//!
//! **Uploads.** A phone sends what a message will carry in chunks (a connection takes at most a
//! megabyte at a time): started for a thread, then each chunk in order (one sent again after a
//! reconnect is taken once), then finished. Finished, it's kept in the thread's attachments
//! folder exactly as the app keeps what you attach on the computer (`space_media`): a picture
//! normalized, a long paste as text, a file under its name. Until a message carries it, it's
//! the phone's alone (its device, its thread); unclaimed ones go after a day.
//!
//! **Fetching.** A phone asks for an attachment of a message in a thread it has open, by the id
//! the view gave it. The computer turns the id back into a path only by looking through that
//! thread's messages, so nothing else on the computer can be asked for. A picture's thumbnail
//! is made once (about 320 px; PNG when it's transparent, else JPEG) and kept.

use std::collections::HashMap;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use space_core::{ImageRef, TextRef, TranscriptItem};
use space_mobile::protocol::{self as p, AttachmentKind, codes};
use space_mobile::view::{self, Attachment, Files};

/// The largest upload of each kind, in bytes.
const MAX_IMAGE: u64 = space_media::images::MAX_SOURCE_BYTES as u64;
const MAX_TEXT: u64 = 10 << 20;
const MAX_FILE: u64 = 200 << 20;
/// Uploads one phone may have unclaimed at once.
const MAX_PENDING: usize = 40;
/// How long an upload no message carried is kept.
const UNCLAIMED: Duration = Duration::from_secs(24 * 60 * 60);
/// A thumbnail's longest side.
pub const THUMBNAIL_EDGE: u32 = 320;

/// What an upload became.
#[derive(Debug, Clone)]
pub enum Kept {
    Image(ImageRef),
    Text(TextRef),
    File(PathBuf),
}

struct Upload {
    device: String,
    thread: String,
    kind: AttachmentKind,
    name: String,
    size: u64,
    received: u64,
    /// Where it gathers until it's finished.
    part: PathBuf,
    kept: Option<(Kept, Attachment)>,
    started: Instant,
}

/// The uploads under way and finished, and what the view needs from files.
pub struct Attachments {
    dir: PathBuf,
    uploads: Mutex<HashMap<String, Upload>>,
    sizes: Mutex<HashMap<PathBuf, Option<u64>>>,
    previews: Mutex<HashMap<PathBuf, Option<String>>>,
}

type Answer<T> = Result<T, (i64, String)>;

fn refuse(why: impl Into<String>) -> (i64, String) {
    (codes::NOT_ACCEPTED, why.into())
}

impl Attachments {
    /// Kept under `space_dir` (`mobile-uploads/`, `mobile-thumbnails/`).
    pub fn new(space_dir: &Path) -> Self {
        Self { dir: space_dir.to_path_buf(), uploads: Mutex::new(HashMap::new()), sizes: Mutex::default(), previews: Mutex::default() }
    }

    fn parts(&self) -> PathBuf {
        self.dir.join("mobile-uploads")
    }

    pub fn start(&self, device: &str, params: p::UploadStart) -> Answer<p::UploadStarted> {
        let max = match params.kind {
            AttachmentKind::Image => MAX_IMAGE,
            AttachmentKind::Text => MAX_TEXT,
            AttachmentKind::File => MAX_FILE,
        };
        if params.size == 0 {
            return Err(refuse("That's empty."));
        }
        if params.size > max {
            return Err(refuse(format!("That's larger than {} MB.", max >> 20)));
        }
        self.forget_unclaimed();
        let mut uploads = self.uploads.lock().unwrap();
        if uploads.values().filter(|u| u.device == device).count() >= MAX_PENDING {
            return Err(refuse("Too many attachments waiting: send or remove some first."));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let part = self.parts().join(&id);
        std::fs::create_dir_all(self.parts()).map_err(|e| refuse(e.to_string()))?;
        std::fs::OpenOptions::new().write(true).create_new(true).open(&part).map_err(|e| refuse(e.to_string()))?;
        uploads.insert(
            id.clone(),
            Upload {
                device: device.into(),
                thread: params.thread_id,
                kind: params.kind,
                name: params.name,
                size: params.size,
                received: 0,
                part,
                kept: None,
                started: Instant::now(),
            },
        );
        Ok(p::UploadStarted { upload_id: id, chunk: p::CHUNK })
    }

    pub fn chunk(&self, device: &str, params: p::UploadChunk) -> Answer<()> {
        let data = base64::engine::general_purpose::STANDARD.decode(params.data.as_bytes()).map_err(|_| refuse("That chunk isn't base64."))?;
        if data.len() > p::CHUNK as usize {
            return Err(refuse("That chunk is too big."));
        }
        let mut uploads = self.uploads.lock().unwrap();
        let u = uploads.get_mut(&params.upload_id).filter(|u| u.device == device && u.kept.is_none()).ok_or_else(|| refuse("No such upload."))?;
        let end = params.offset + data.len() as u64;
        if end <= u.received {
            // Sent again after a reconnect: it's here already.
            return Ok(());
        }
        if params.offset != u.received || end > u.size {
            return Err(refuse("That chunk is out of order."));
        }
        let mut f = std::fs::OpenOptions::new().append(true).open(&u.part).map_err(|e| refuse(e.to_string()))?;
        f.write_all(&data).map_err(|e| refuse(e.to_string()))?;
        u.received = end;
        Ok(())
    }

    /// The upload is whole: keep it in thread `dir` (the thread's attachments folder).
    pub async fn finish(&self, device: &str, upload_id: &str, dir: impl FnOnce(String) -> futures::future::BoxFuture<'static, PathBuf>) -> Answer<Attachment> {
        let (part, kind, name, thread, done) = {
            let uploads = self.uploads.lock().unwrap();
            let u = uploads.get(upload_id).filter(|u| u.device == device).ok_or_else(|| refuse("No such upload."))?;
            if let Some((_, a)) = &u.kept {
                // Finished again after a reconnect.
                return Ok(a.clone());
            }
            if u.received != u.size {
                return Err(refuse("Not all of it came."));
            }
            (u.part.clone(), u.kind, u.name.clone(), u.thread.clone(), u.received == u.size)
        };
        debug_assert!(done);
        let dir = dir(thread).await;
        let kept = tokio::task::spawn_blocking(move || -> Result<Kept, String> {
            let bytes = std::fs::read(&part).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&part);
            match kind {
                AttachmentKind::Image => {
                    let prepared = space_media::images::prepare(&bytes, Some(name))?;
                    space_media::images::save(&prepared, &dir).map(Kept::Image).map_err(|e| e.to_string())
                }
                AttachmentKind::Text => {
                    let text = String::from_utf8(bytes).map_err(|_| "That text isn't UTF-8.".to_string())?;
                    space_media::texts::save(&text, &dir).map(Kept::Text).map_err(|e| e.to_string())
                }
                AttachmentKind::File => space_media::files::save(&bytes, &name, &dir).map(Kept::File).map_err(|e| e.to_string()),
            }
        })
        .await
        .map_err(|e| refuse(e.to_string()))?
        .map_err(|e| {
            self.uploads.lock().unwrap().remove(upload_id);
            refuse(e)
        })?;
        let attachment = match &kept {
            Kept::Image(i) => view::attachments(std::slice::from_ref(i), &[], &[], self),
            Kept::Text(t) => view::attachments(&[], std::slice::from_ref(t), &[], self),
            Kept::File(f) => view::attachments(&[], &[], std::slice::from_ref(f), self),
        }
        .remove(0);
        if let Some(u) = self.uploads.lock().unwrap().get_mut(upload_id) {
            u.kept = Some((kept, attachment.clone()));
        }
        Ok(attachment)
    }

    /// What uploads `ids` became, for a message in `thread` (all of them, or why not).
    pub fn claim(&self, device: &str, thread: &str, ids: &[String]) -> Answer<Vec<Kept>> {
        let uploads = self.uploads.lock().unwrap();
        ids.iter()
            .map(|id| {
                uploads
                    .get(id)
                    .filter(|u| u.device == device && u.thread == thread)
                    .and_then(|u| u.kept.as_ref())
                    .map(|(k, _)| k.clone())
                    .ok_or_else(|| refuse("An attachment didn't finish uploading."))
            })
            .collect()
    }

    /// The message carrying them went: they're the thread's now.
    pub fn claimed(&self, ids: &[String]) {
        let mut uploads = self.uploads.lock().unwrap();
        for id in ids {
            uploads.remove(id);
        }
    }

    fn forget_unclaimed(&self) {
        let mut uploads = self.uploads.lock().unwrap();
        uploads.retain(|_, u| {
            let keep = u.started.elapsed() < UNCLAIMED;
            if !keep {
                let _ = std::fs::remove_file(&u.part);
            }
            keep
        });
    }

    /// A chunk of attachment `id` of a message in `items` (a thread's): its thumbnail, or all of it.
    pub async fn fetch(&self, items: &[TranscriptItem], params: &p::FetchParams) -> Answer<p::Fetched> {
        let (path, mime, image) = find(items, &params.attachment_id).ok_or_else(|| (codes::NO_THREAD, "No such attachment in this thread.".to_string()))?;
        let (path, mime) = if params.thumbnail && image {
            let dir = self.dir.join("mobile-thumbnails");
            let name = |ext: &str| dir.join(format!("{}-{}.{ext}", params.attachment_id, THUMBNAIL_EDGE));
            let kept = [("jpg", "image/jpeg"), ("png", "image/png")].into_iter().map(|(ext, mime)| (name(ext), mime)).find(|(p, _)| p.exists());
            match kept {
                Some((p, mime)) => (p, mime.to_string()),
                None => {
                    let (src, jpg, png) = (path.clone(), name("jpg"), name("png"));
                    let made = tokio::task::spawn_blocking(move || {
                        let (bytes, transparent) = space_media::images::thumbnail(&src, THUMBNAIL_EDGE)?;
                        let (out, mime) = if transparent { (png, "image/png") } else { (jpg, "image/jpeg") };
                        space_media::images::write_once(out.parent()?, out.file_name()?.to_str()?, &bytes).ok().map(|p| (p, mime.to_string()))
                    })
                    .await
                    .ok()
                    .flatten();
                    made.ok_or_else(|| refuse("Couldn't make a thumbnail of that picture."))?
                }
            }
        } else {
            (path, mime)
        };
        let offset = params.offset;
        let (size, data) = tokio::task::spawn_blocking(move || -> std::io::Result<(u64, Vec<u8>)> {
            let mut f = std::fs::File::open(&path)?;
            let size = f.metadata()?.len();
            f.seek(SeekFrom::Start(offset.min(size)))?;
            let mut data = Vec::with_capacity(p::CHUNK as usize);
            f.take(p::CHUNK as u64).read_to_end(&mut data)?;
            Ok((size, data))
        })
        .await
        .map_err(|e| refuse(e.to_string()))?
        .map_err(|_| (codes::NO_THREAD, "That attachment isn't on the computer any more.".to_string()))?;
        Ok(p::Fetched { mime, size, offset, data: base64::engine::general_purpose::STANDARD.encode(&data) })
    }
}

/// The attachment named `id` in a thread's messages: its path, its type, whether it's a picture.
fn find(items: &[TranscriptItem], id: &str) -> Option<(PathBuf, String, bool)> {
    items.iter().find_map(|item| {
        let TranscriptItem::User { images, texts, attachments, .. } = item else { return None };
        images
            .iter()
            .find(|i| view::attachment_id(&i.path) == id)
            .map(|i| (i.path.clone(), i.mime.clone(), true))
            .or_else(|| texts.iter().find(|t| view::attachment_id(&t.path) == id).map(|t| (t.path.clone(), t.mime.clone(), false)))
            .or_else(|| attachments.iter().find(|f| view::attachment_id(f) == id).map(|f| (f.clone(), view::mime_of(f).to_string(), false)))
    })
}

/// Sizes and pastes' first lines, read once (attachments don't change: they're named by what's
/// in them).
impl Files for Attachments {
    fn size(&self, path: &Path) -> Option<u64> {
        *self.sizes.lock().unwrap().entry(path.to_path_buf()).or_insert_with(|| std::fs::metadata(path).ok().map(|m| m.len()))
    }

    fn preview(&self, path: &Path) -> Option<String> {
        self.previews
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                let mut head = Vec::new();
                std::fs::File::open(path).ok()?.take(8 * 1024).read_to_end(&mut head).ok()?;
                Some(view::preview_of(&String::from_utf8_lossy(&head)))
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(images: Vec<ImageRef>, texts: Vec<TextRef>, files: Vec<PathBuf>) -> TranscriptItem {
        TranscriptItem::User { text: String::new(), quote: None, attachments: files, images, texts, at_ms: None, id: None, steered: false }
    }

    #[test]
    fn only_a_threads_own_attachments_are_found() {
        let image = ImageRef { path: "/t/a.jpg".into(), mime: "image/jpeg".into(), width: 1, height: 1, name: None };
        let items = vec![item(vec![image], vec![], vec!["/t/files/x/n.pdf".into()])];
        assert_eq!(find(&items, &view::attachment_id(Path::new("/t/a.jpg"))).map(|f| f.2), Some(true));
        assert_eq!(find(&items, &view::attachment_id(Path::new("/t/files/x/n.pdf"))).map(|f| f.1), Some("application/pdf".into()));
        // Any other path, even a real one, isn't found.
        assert!(find(&items, &view::attachment_id(Path::new("/etc/passwd"))).is_none());
        assert!(find(&items, "../../etc/passwd").is_none());
    }

    #[tokio::test]
    async fn chunks_in_order_once_then_kept_as_on_the_computer() {
        let space = tempfile::tempdir().unwrap();
        let thread_dir = tempfile::tempdir().unwrap();
        let a = Attachments::new(space.path());
        let text = "x".repeat(5000);
        let started = a.start("phone", p::UploadStart { thread_id: "t".into(), kind: AttachmentKind::Text, name: "paste".into(), mime: "text/plain".into(), size: 5000 }).unwrap();
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let chunk = |offset: u64, data: &str| p::UploadChunk { upload_id: started.upload_id.clone(), offset, data: b64(data) };
        // Another phone can't add to it.
        assert!(a.chunk("other", chunk(0, &text[..3000])).is_err());
        a.chunk("phone", chunk(0, &text[..3000])).unwrap();
        // Sent again: taken once. Out of order: refused.
        a.chunk("phone", chunk(0, &text[..3000])).unwrap();
        assert!(a.chunk("phone", chunk(4000, &text[4000..])).is_err());
        a.chunk("phone", chunk(3000, &text[3000..])).unwrap();
        let dir = thread_dir.path().to_path_buf();
        let kept = a.finish("phone", &started.upload_id, move |_| Box::pin(async move { dir })).await.unwrap();
        assert_eq!((kept.kind, kept.chars, kept.size), (AttachmentKind::Text, Some(5000), Some(5000)));
        let Kept::Text(t) = &a.claim("phone", "t", std::slice::from_ref(&started.upload_id)).unwrap()[0] else { panic!() };
        assert_eq!(std::fs::read_to_string(&t.path).unwrap(), text);
        // Only for its own thread.
        assert!(a.claim("phone", "other-thread", std::slice::from_ref(&started.upload_id)).is_err());
        // Too big, or empty: refused before anything is sent.
        assert!(a.start("phone", p::UploadStart { thread_id: "t".into(), kind: AttachmentKind::Image, name: "x".into(), mime: "image/png".into(), size: MAX_IMAGE + 1 }).is_err());
        assert!(a.start("phone", p::UploadStart { thread_id: "t".into(), kind: AttachmentKind::File, name: "x".into(), mime: "x".into(), size: 0 }).is_err());
    }
}
