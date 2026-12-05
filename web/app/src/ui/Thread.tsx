// One thread: its transcript (following the bottom while you're there), what goes on, the plan,
// messages waiting, and the composer. Sending while a turn runs queues the message, as ⏎ does
// on the computer; Stop ends the turn and puts what waited back in the composer. The composer's
// + attaches pictures and files (iOS offers the photo library, the camera and Files); a pasted
// screenshot is attached, and a long paste becomes a "Pasted text" attachment.

import { useEffect, useLayoutEffect, useRef, useState } from "react";

import { isLongPaste, shrink, upload } from "../attachments";
import type * as P from "../generated";
import { allRows } from "../projects";
import { type Outgoing, store, useStore } from "../store";
import { type Draft, DraftStrip } from "./Attachments";
import { Blocks, PlanCard } from "./Blocks";
import { Icon, Spinner } from "./icons";
import { ScrollArea } from "./ScrollArea";
import { Sheet } from "./Sheet";

const draftKey = (id: string) => `space.draft.${id}`;

export function Thread({ id, onBack }: { id: string; onBack: () => void }) {
  const s = useStore();
  const view = s.view;
  const outgoing = s.outgoing[id] ?? [];
  const [open, setOpenState] = useState<Record<string, boolean>>({});
  const [menu, setMenu] = useState(false);
  const scroller = useRef<HTMLDivElement>(null);
  // Following the bottom: until you scroll up, and again once you're back near it.
  const following = useRef(true);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (el && following.current) el.scrollTop = el.scrollHeight;
  });

  const onScroll = () => {
    const el = scroller.current;
    if (el) following.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
  };

  const title = view?.head.title ?? (s.list ? allRows(s.list) : []).find((r) => r.id === id)?.title ?? "";
  const head = view?.head;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="safe-top shrink-0 border-b border-line bg-chrome">
        <div className="flex h-12 items-center gap-1 px-1.5">
          <button className="flex h-10 w-10 items-center justify-center rounded-lg text-ink-2 active:bg-surface" onClick={onBack} aria-label="Threads">
            <Icon name="back" size={22} />
          </button>
          <button className="min-w-0 flex-1 text-left" onClick={() => setMenu(true)}>
            <div className="truncate text-[15px] font-medium">{title}</div>
            {head && <div className="truncate text-[12px] text-ink-3">{[head.projectName, head.model?.label, head.effort?.label].filter(Boolean).join(" · ")}</div>}
          </button>
          <button className="flex h-10 w-10 items-center justify-center rounded-lg text-ink-2 active:bg-surface" onClick={() => setMenu(true)} aria-label="Thread actions">
            <Icon name="more" size={22} stroke={2.5} />
          </button>
        </div>
      </header>

      <ScrollArea ref={scroller} onScroll={onScroll} className="min-h-0 flex-1">
        <div className="selectable mx-auto max-w-3xl px-4 pb-6 pt-4">
          {!view && !s.openError && (
            <div className="flex justify-center py-16 text-ink-3">
              <Spinner size={20} />
            </div>
          )}
          {s.openError && <div className="py-16 text-center text-[14px] text-ink-3">Couldn't open this thread. {s.openError}</div>}
          {view && view.blocks.length === 0 && outgoing.length === 0 && <div className="py-16 text-center text-[15px] text-ink-3">What should we work on?</div>}
          {view && <Blocks threadId={id} blocks={view.blocks} open={open} setOpen={(k, o) => setOpenState((m) => ({ ...m, [k]: o }))} />}
          {outgoing.map((o) => (
            <OutgoingMessage key={o.id} threadId={id} message={o} />
          ))}
          {head?.activity && (
            <div className="mt-3 flex min-h-9 items-center gap-2 px-2 text-[13.5px] text-ink-3">
              <Spinner size={16} />
              {head.activity}
            </div>
          )}
          {head?.problem && <div className="mt-3 rounded-xl border border-bad/40 bg-bad/10 px-3.5 py-3 text-[14px]">{head.problem}</div>}
        </div>
      </ScrollArea>

      {head && <Composer id={id} head={head} />}
      {menu && head && <ThreadMenu head={head} onClose={() => setMenu(false)} onDone={onBack} />}
    </div>
  );
}

function OutgoingMessage({ threadId, message: o }: { threadId: string; message: Outgoing }) {
  return (
    <div className="mt-6 flex flex-col items-end gap-1">
      <div className={`max-w-[85%] whitespace-pre-wrap break-words rounded-2xl bg-surface-2 px-3.5 py-2 text-[15px] leading-[1.45] ${o.failed ? "" : "opacity-60"}`}>
        {o.text}
        {o.attachments.length > 0 && (
          <div className={`${o.text ? "mt-1 " : ""}text-[12.5px] text-ink-3`}>
            {o.attachments.length} attachment{o.attachments.length > 1 ? "s" : ""}
          </div>
        )}
      </div>
      {o.failed ? (
        <div className="flex items-center gap-3 text-[12.5px]">
          <span className="text-bad">{o.failed}</span>
          <button className="text-ink-2 underline" onClick={() => store.send(threadId, o.text, o.attachments, o.id)}>
            Try again
          </button>
          <button className="text-ink-3 underline" onClick={() => store.dropOutgoing(threadId, o.id)}>
            Remove
          </button>
        </div>
      ) : (
        <div className="text-[12px] text-ink-3">Sending…</div>
      )}
    </div>
  );
}

function Composer({ id, head }: { id: string; head: P.ThreadHead }) {
  const [text, setText] = useState(() => localStorage.getItem(draftKey(id)) ?? "");
  const [planOpen, setPlanOpen] = useState(false);
  const [drafts, setDrafts] = useState<Draft[]>([]);
  const input = useRef<HTMLTextAreaElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const live = useStore().status.kind === "live";

  const change = (local: string, patch: Partial<Draft>) => setDrafts((ds) => ds.map((d) => (d.local === local ? { ...d, ...patch } : d)));

  /** Start sending `blob` now; the draft shows how far it got. */
  const attach = (kind: P.AttachmentKind, blob: Blob, name: string, preview: string | null) => {
    const local = crypto.randomUUID();
    setDrafts((ds) => [...ds, { local, kind, name, size: blob.size, preview, progress: 0, uploadId: null, error: null }]);
    void (async () => {
      try {
        const body = kind === "image" ? await shrink(blob) : blob;
        const { uploadId } = await upload(store.caller, id, kind, body, name, (progress) => change(local, { progress }));
        change(local, { uploadId, progress: 1 });
      } catch (e) {
        change(local, { error: e instanceof Error ? e.message : String(e) });
      }
    })();
  };

  const addFiles = (files: File[]) => {
    for (const f of files) {
      const image = f.type.startsWith("image/");
      attach(image ? "image" : "file", f, f.name || (image ? "Picture" : "File"), image ? URL.createObjectURL(f) : null);
    }
  };

  const remove = (local: string) =>
    setDrafts((ds) => {
      const gone = ds.find((d) => d.local === local);
      if (gone?.kind === "image" && gone.preview) URL.revokeObjectURL(gone.preview);
      return ds.filter((d) => d.local !== local);
    });

  // A pasted screenshot is attached; a long paste becomes "Pasted text".
  const onPaste = (e: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const files = Array.from(e.clipboardData.files);
    if (files.length > 0) {
      e.preventDefault();
      addFiles(files);
      return;
    }
    const pasted = e.clipboardData.getData("text/plain");
    if (isLongPaste(pasted)) {
      e.preventDefault();
      attach("text", new Blob([pasted], { type: "text/plain" }), "Pasted text", pasted);
    }
  };

  const uploading = drafts.some((d) => d.uploadId === null && d.error === null);
  const failed = drafts.some((d) => d.error !== null);
  const ready = drafts.filter((d) => d.uploadId !== null);

  useEffect(() => {
    if (text) localStorage.setItem(draftKey(id), text);
    else localStorage.removeItem(draftKey(id));
  }, [id, text]);

  // Grows with the text, up to about eight lines.
  useLayoutEffect(() => {
    const el = input.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${Math.min(el.scrollHeight, 8 * 22 + 14)}px`;
  }, [text]);

  const send = () => {
    const message = text.trim();
    // Nothing goes out half-sent: every attachment has to be up first.
    if ((!message && ready.length === 0) || uploading || failed) return;
    store.send(
      id,
      message,
      ready.map((d) => d.uploadId!),
    );
    for (const d of drafts) if (d.kind === "image" && d.preview) URL.revokeObjectURL(d.preview);
    setDrafts([]);
    setText("");
  };
  const stop = async () => {
    const back = await store.stop(id);
    if (back.length) setText((t) => [...back.map((q) => q.text), t].filter(Boolean).join("\n\n"));
  };
  const plan = head.plan;
  const done = plan?.filter((p) => p.status === "completed").length ?? 0;
  const current = plan?.find((p) => p.status !== "completed");

  return (
    <div className="safe-bottom-tight shrink-0 border-t border-line bg-bg">
      <div className="mx-auto max-w-3xl px-3 pt-2">
        {plan && (
          <div className="mb-2">
            {planOpen && <PlanCard steps={plan} />}
            <button className="flex h-8 w-full items-center gap-2 px-1 text-left text-[13px] text-ink-2" onClick={() => setPlanOpen(!planOpen)} aria-expanded={planOpen}>
              <Icon name="section" size={14} />
              <span className="min-w-0 flex-1 truncate">
                {done}/{plan.length}
                {current ? ` · ${current.text}` : ""}
              </span>
              <Icon name="down" size={14} className={planOpen ? "rotate-180" : ""} />
            </button>
          </div>
        )}
        {head.queued.map((q) => (
          <div key={q.id} className="mb-1.5 flex items-center gap-2 rounded-xl bg-surface px-3 py-2 text-[14px]">
            <Icon name="up" size={14} className="text-ink-3" />
            <span className="min-w-0 flex-1 truncate">{q.text}</span>
            <button className="flex h-7 w-7 items-center justify-center rounded-md text-ink-3 active:bg-pressed" onClick={() => store.unqueue(id, q.id)} aria-label="Remove">
              <Icon name="x" size={15} />
            </button>
          </div>
        ))}
        <div className="rounded-[14px] border border-line bg-[#242424] px-1.5 py-1.5">
          <DraftStrip drafts={drafts} onRemove={remove} />
          <div className="flex items-end gap-1">
          <input
            ref={picker}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              addFiles(Array.from(e.target.files ?? []));
              e.target.value = "";
            }}
          />
          <button
            className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full text-ink-2 active:bg-surface-2 disabled:opacity-40"
            onClick={() => picker.current?.click()}
            disabled={!live}
            aria-label="Attach pictures or files"
          >
            <Icon name="plus" size={22} />
          </button>
          <textarea
            ref={input}
            rows={1}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onPaste={onPaste}
            placeholder={head.done ? "A message reopens this thread" : head.running ? "Queue a message" : "Message"}
            className="m-0 block max-h-48 min-h-9 flex-1 resize-none appearance-none border-0 bg-transparent p-0 py-[7px] text-[16px] leading-[22px] text-ink outline-none placeholder:text-ink-3"
            enterKeyHint="send"
          />
          {head.running && !text.trim() && drafts.length === 0 ? (
            <button className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-ink text-bg active:opacity-80" onClick={stop} aria-label="Stop">
              <span className="h-3 w-3 rounded-[3px] bg-current" />
            </button>
          ) : (
            <button
              className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-ink text-bg disabled:bg-surface-2 disabled:text-ink-3"
              disabled={(!text.trim() && ready.length === 0) || uploading || failed || !live}
              onClick={send}
              aria-label={uploading ? "Waiting for attachments to upload" : head.running ? "Queue" : "Send"}
            >
              <Icon name="up" size={18} stroke={2.5} />
            </button>
          )}
          </div>
        </div>
      </div>
    </div>
  );
}

/** What the menu needs of a thread: the list's rows don't say its model and effort. */
export type MenuThread = Pick<P.ThreadHead, "id" | "title" | "pinned" | "done"> & Partial<Pick<P.ThreadHead, "model" | "effort">>;

/** A thread's actions: from its header in the thread, or a long press on its row in the list. */
export function ThreadMenu({ head, onClose, onDone }: { head: MenuThread; onClose: () => void; onDone?: () => void }) {
  const status = useStore().status;
  const offer = status.kind === "live" ? status.agent : null;
  const [page, setPage] = useState<"main" | "model" | "effort">("main");
  const item = (label: string, f: () => void, danger = false) => (
    <button className={`flex h-12 w-full items-center px-4 text-left text-[16px] active:bg-surface-2 ${danger ? "text-bad" : ""}`} onClick={f}>
      {label}
    </button>
  );
  if (page !== "main") {
    const choices = (page === "model" ? offer?.models : offer?.efforts) ?? [];
    const chosen = page === "model" ? head.model?.id : head.effort?.id;
    return (
      <Sheet title={page === "model" ? "Model" : "Effort"} onClose={onClose}>
        {choices.length === 0 && <div className="px-4 py-3 text-[14px] text-ink-3">The agent hasn't said yet. Send a message first.</div>}
        {choices.map((c) => (
          <button
            key={c.id}
            className="flex h-12 w-full items-center px-4 text-left text-[16px] active:bg-surface-2"
            onClick={() => {
              store.configure(page === "model" ? { threadId: head.id, model: c.id } : { threadId: head.id, effort: c.id });
              onClose();
            }}
          >
            <span className="flex-1">{c.label}</span>
            {c.id === chosen && <Icon name="check" size={18} className="text-accent" />}
          </button>
        ))}
      </Sheet>
    );
  }
  return (
    <Sheet title={head.title} onClose={onClose}>
      {item(head.pinned ? "Unpin" : "Pin", () => {
        store.update({ threadId: head.id, pinned: !head.pinned });
        onClose();
      })}
      {item("Rename…", () => {
        const name = window.prompt("Rename thread", head.title);
        if (name?.trim()) store.update({ threadId: head.id, title: name.trim() });
        onClose();
      })}
      {item(`Model${head.model ? ` · ${head.model.label}` : ""}`, () => setPage("model"))}
      {item(`Effort${head.effort ? ` · ${head.effort.label}` : ""}`, () => setPage("effort"))}
      {head.done
        ? item("Reopen", () => {
            store.update({ threadId: head.id, done: false });
            onClose();
          })
        : item(
            "Mark as Done",
            () => {
              store.update({ threadId: head.id, done: true });
              onClose();
              onDone?.();
            },
            true,
          )}
    </Sheet>
  );
}
