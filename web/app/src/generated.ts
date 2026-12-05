// Generated from crates/space-mobile by `just mobile-protocol`. Do not edit: change the Rust types.

export const MOBILE_PROTOCOL = 5;
export const HELLO = "hello";
export const PAIR = "pair";
export const SIGN_IN = "signIn";
export const THREADS = "threads";
export const OPEN = "open";
export const CLOSE = "close";
export const NEW_THREAD = "newThread";
export const SEND = "send";
export const STOP = "stop";
export const UNQUEUE = "unqueue";
export const ANSWER = "answer";
export const UPDATE = "update";
export const CONFIGURE = "configure";
export const PROJECTS = "projects";
export const SEARCH = "search";
export const PING = "ping";
export const UPLOAD_START = "uploadStart";
export const UPLOAD_CHUNK = "uploadChunk";
export const UPLOAD_FINISH = "uploadFinish";
export const FETCH = "fetch";
export const APPLY_UPDATE = "applyUpdate";
export const CHUNK = 524288;
export const NOT_ACCEPTED = -32016;
export const LONG_PASTE = 4096;
export const THREADS_CHANGED = "threadsChanged";
export const THREAD_CHANGED = "threadChanged";
export const UPDATE_CHANGED = "updateChanged";
export const NOT_SIGNED_IN = -32010;
export const BAD_CODE = -32011;
export const UNKNOWN_DEVICE = -32012;
export const NO_THREAD = -32013;
export const CANT_NOW = -32014;
export const SLOW_DOWN = -32015;

/**
 * The app's first message: `{"space":"hello"}`.
 */

export type Hello = { space: string, };

/**
 * The server's answer, sent to anyone who says hello: nothing in it is private.
 */

export type Welcome = { space: string, 
/**
 * The [`crate::MOBILE_PROTOCOL`] this Mac speaks.
 */
protocol: number, 
/**
 * Space's build on this Mac ("0.1.7", or a commit for a development build).
 */
build: string, 
/**
 * A newer build of Space is ready on this Mac (the app suggests switching to it).
 */
updateReady: boolean, };

export type PairParams = { 
/**
 * The code the Mac shows (in its QR code, or typed).
 */
code: string, 
/**
 * What the Mac lists the phone as ("iPhone", from the app).
 */
deviceName: string, };

export type Paired = { 
/**
 * Signs in from now on ([`SIGN_IN`]). Kept on the phone; the Mac keeps only its hash.
 */
token: string, 
/**
 * The Mac's name, to list it by on the phone.
 */
macName: string, };

export type SignInParams = { token: string, };

export type SignedIn = { macName: string, 
/**
 * What the agent offers, for the model and effort pickers.
 */
agent: AgentOffer, 
/**
 * The Mac's new build, if there is one ([`UPDATE_CHANGED`] follows it).
 */
update: MacUpdate | null, };

/**
 * The models and efforts the agent offers ([`ConfigureParams`] picks from them).
 */

export type AgentOffer = { models: Array<Choice>, efforts: Array<Choice>, };

/**
 * One choice in a picker.
 */

export type Choice = { id: string, 
/**
 * As the Mac shows it ("Opus 5.5", "Medium").
 */
label: string, };

/**
 * A new build of Space on the Mac, as its update notice shows it.
 */

export type MacUpdate = { 
/**
 * Its version ("e4f5a6b", or "0.1.9").
 */
version: string, stage: UpdateStage, 
/**
 * What switching to it costs (once ready).
 */
kind: UpdateKind | null, 
/**
 * It waits for every thread to finish before restarting (Restart when idle).
 */
waitingForIdle: boolean, 
/**
 * Threads working now: what an Agent update would stop.
 */
working: number, 
/**
 * Why it isn't ready (didn't build, or was switched to and went back).
 */
error: string | null, };

export type UpdateStage = "getting" | "ready" | "switching" | "failed";

/**
 * What switching costs.
 */

export type UpdateKind = "app" | "server" | "agent";

export type ApplyUpdateParams = { 
/**
 * [`MacUpdate::version`]: the build the phone showed.
 */
version: string, 
/**
 * An Agent update: once no thread is working, instead of now. While it waits, `false`
 * restarts at once.
 */
whenIdle: boolean, };

export type UpdateChanged = { update: MacUpdate | null, };

/**
 * The sidebar, laid out as the Mac's (`space_core::sidebar`): the inbox's pinned threads, then
 * the inbox by project (pinned threads again under theirs), then Done by project. Projects come
 * alphabetically with `~` last; a phone puts the ones it pinned first and collapses projects
 * itself. Threads are newest first in each project: the inbox's by when their first message
 * went, Done's by when they were done.
 */

export type ThreadList = { pinned: Array<ThreadRow>, inbox: Array<ProjectGroup>, done: Array<ProjectGroup>, };

/**
 * A project and its threads.
 */

export type ProjectGroup = { 
/**
 * Its folder: what new threads in it start in, and what a phone keeps pins and collapse by.
 */
path: string, 
/**
 * The folder's name (`~` for home).
 */
name: string, 
/**
 * The folder it's in, when another project listed has the same name.
 */
parent: string | null, threads: Array<ThreadRow>, };

export type ThreadRow = { id: string, title: string, pinned: boolean, 
/**
 * When it was marked done (Unix ms); `None`: in the inbox.
 */
doneMs: number | null, icon: RowIcon, };

/**
 * What a row shows on its right, as the Mac's sidebar: the most pressing of paused > waiting for
 * you > working > a new error > a new reply ("new": since this phone last had it open). A thread
 * open on the phone shows no dots (you're looking at it), only work and pauses.
 */

export type RowIcon = "none" | "working" | "needsYou" | "paused" | "unread" | "error";

export type ThreadRef = { threadId: string, };

/**
 * What an open thread's view became.
 */

export type ThreadChanged = { threadId: string, change: ViewChange, };

export type NewThreadParams = { 
/**
 * One of [`PROJECTS`]'s paths.
 */
project: string, };

export type Project = { 
/**
 * As [`NewThreadParams::project`] takes it.
 */
path: string, 
/**
 * With `~` for home.
 */
label: string, name: string, };

export type SearchParams = { query: string, 
/**
 * Done threads too.
 */
done: boolean, };

/**
 * The threads that matched, by project as the list groups them (a phone puts its pinned
 * projects first), the inbox's before done ones in each.
 */

export type SearchResults = { groups: Array<SearchGroup>, };

export type SearchGroup = { path: string, name: string, parent: string | null, threads: Array<SearchRow>, };

export type SearchRow = { id: string, title: string, done: boolean, 
/**
 * The line it matched in, when that isn't its title.
 */
snippet: string | null, };

export type SendParams = { threadId: string, 
/**
 * The message's id, made by the app (a UUID). A message sent twice with one id is sent once.
 */
messageId: string, text: string, 
/**
 * Uploads it carries ([`UPLOAD_FINISH`]ed for this thread), in order.
 */
attachments?: Array<string>, };

export type Sent = { 
/**
 * It waits for the running turn to end (it's in the view's `queued` until then).
 */
queued: boolean, };

export type UnqueueParams = { threadId: string, messageId: string, };

export type AnswerParams = { threadId: string, 
/**
 * The view's [`crate::view::Block::Permission`] `requestId`.
 */
requestId: number, 
/**
 * One of its options; `None`: dismiss it (the call doesn't run).
 */
optionId: string | null, };

/**
 * Changes to a thread's summary; what's absent stays.
 */

export type UpdateParams = { threadId: string, pinned?: boolean, 
/**
 * `true`: mark it done (its turn stops); `false`: reopen it.
 */
done?: boolean, 
/**
 * A name of your own (as ⌘R on the Mac).
 */
title?: string, };

export type ConfigureParams = { threadId: string, 
/**
 * One of [`AgentOffer::models`].
 */
model?: string, 
/**
 * One of [`AgentOffer::efforts`].
 */
effort?: string, };

/**
 * What an attachment is, for what's done with it on the computer.
 */

export type AttachmentKind = "image" | "text" | "file";

export type UploadStart = { threadId: string, kind: AttachmentKind, name: string, mime: string, 
/**
 * Bytes, all of it.
 */
size: number, };

export type UploadStarted = { uploadId: string, 
/**
 * Chunks are this many bytes (the last one fewer).
 */
chunk: number, };

export type UploadChunk = { uploadId: string, 
/**
 * Where it goes: chunks come in order, and one sent again (after a reconnect) is taken once.
 */
offset: number, 
/**
 * Base64.
 */
data: string, };

export type UploadRef = { uploadId: string, };

export type FetchParams = { threadId: string, 
/**
 * The view's [`crate::view::Attachment::id`].
 */
attachmentId: string, 
/**
 * A picture's thumbnail (about 320 px) instead of the whole of it.
 */
thumbnail: boolean, offset: number, };

export type Fetched = { mime: string, 
/**
 * Bytes, all of it.
 */
size: number, offset: number, 
/**
 * Base64, at most [`CHUNK`] bytes.
 */
data: string, };

/**
 * Something a message carried. Only what's needed to list it comes with the view; a picture's
 * thumbnail and the whole of anything are fetched ([`crate::protocol::FETCH`]) when shown.
 */

export type Attachment = { 
/**
 * Names it in its thread ([`attachment_id`]).
 */
id: string, kind: AttachmentKind, 
/**
 * A picture's or file's name, when it had one.
 */
name: string | null, mime: string, 
/**
 * Bytes (unknown: the file is gone).
 */
size: number | null, 
/**
 * A picture's size in pixels.
 */
width: number | null, height: number | null, 
/**
 * A paste's length in characters, and its first lines.
 */
chars: number | null, preview: string | null, };

/**
 * A thread, whole.
 */

export type ThreadView = { head: ThreadHead, blocks: Array<Block>, };

/**
 * Everything about a thread but its transcript.
 */

export type ThreadHead = { id: string, title: string, project: string, projectName: string, pinned: boolean, done: boolean, 
/**
 * A turn is running: the composer offers Stop, and a message sent now waits for it.
 */
running: boolean, 
/**
 * The row at the end of the transcript while it works and nothing else says so:
 * "Working…", "Starting…", or why the request waits ("Waiting for the network…").
 */
activity: string | null, 
/**
 * Messages waiting for the turn to end, oldest first.
 */
queued: Array<QueuedMessage>, 
/**
 * The plan shown above the composer.
 */
plan: Array<PlanStep> | null, 
/**
 * The model and effort the thread is on (unknown until its agent said).
 */
model: Choice | null, effort: Choice | null, 
/**
 * Why the thread can't go on (its session couldn't be made, say).
 */
problem: string | null, };

export type QueuedMessage = { id: string, text: string, };

export type PlanStep = { text: string, 
/**
 * `pending`, `in_progress` or `completed`.
 */
status: string, };

/**
 * One block of the transcript. `key` names it for as long as it's there.
 */

export type Block = { "kind": "user", key: string, 
/**
 * The message's id (the one it was sent with; `None` for messages from before ids).
 */
id: string | null, text: string, 
/**
 * Text it quoted from the transcript.
 */
quote: string | null, 
/**
 * Pictures, then long pastes, then files.
 */
attachments: Array<Attachment>, 
/**
 * It went to the running turn.
 */
steered: boolean, atMs: number | null, } | { "kind": "reply", key: string, markdown: string, } | { "kind": "section", key: string, 
/**
 * "Read 4 files, ran 3 commands +2 more" (the first three kinds).
 */
label: string, 
/**
 * Every kind, for when it's open.
 */
fullLabel: string, 
/**
 * How many of its calls failed.
 */
failed: number, 
/**
 * Its turn is at it now (a spinner, and the label in the present tense).
 */
live: boolean, 
/**
 * Open unless the phone opened or folded it by hand.
 */
open: boolean, rows: Array<Block>, } | { "kind": "thought", key: string, text: string, 
/**
 * Still coming.
 */
live: boolean, } | { "kind": "tool", key: string, 
/**
 * "Bash", "Read"…
 */
name: string, 
/**
 * The command, path or pattern.
 */
detail: string, 
/**
 * `read`, `edit`, `execute`, `search`… (`other` when unknown).
 */
toolKind: string, status: ToolState, 
/**
 * Why it was blocked or is held.
 */
note: string | null, 
/**
 * Its first lines of output.
 */
output: string, 
/**
 * Lines of output not shown.
 */
moreLines: number, } | { "kind": "answered", key: string, line: string, allowed: boolean, } | { "kind": "plan", key: string, steps: Array<PlanStep>, } | { "kind": "permission", key: string, requestId: number, 
/**
 * "Permission needed", or "Check this call" when a guard asks.
 */
heading: string, name: string, detail: string, 
/**
 * Why a guard asks.
 */
reason: string | null, options: Array<PermissionChoice>, } | { "kind": "error", key: string, text: string, } | { "kind": "divider", key: string, note: string, } | { "kind": "turnEnd", key: string, atMs: number | null, took: string | null, used: string | null, };

export type ToolState = "pending" | "running" | "done" | "failed" | "held" | "blocked";

export type PermissionChoice = { id: string, name: string, allow: boolean, };

/**
 * What an open thread's view became.
 */

export type ViewChange = { 
/**
 * The new head, when it changed.
 */
head: ThreadHead | null, blocks: BlocksChange, };

export type BlocksChange = { "kind": "same" } | { "kind": "replace", from: number, blocks: Array<Block>, } | { "kind": "appendText", index: number, text: string, };
