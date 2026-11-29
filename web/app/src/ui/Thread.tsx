// One thread: its transcript (following the bottom while you're there), what goes on, the plan,
// messages waiting, and the composer. Sending while a turn runs queues the message, as ⏎ does
// on the Mac; Stop ends the turn and puts what waited back in the composer.

import { useEffect, useLayoutEffect, useRef, useState } from "react";

import type * as P from "../generated";
import { type Outgoing, store, useStore } from "../store";
import { Blocks, PlanCard } from "./Blocks";
import { Icon, Spinner } from "./icons";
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

  const title = view?.head.title ?? s.list?.open.concat(s.list.done).find((r) => r.id === id)?.title ?? "";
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

      <div ref={scroller} onScroll={onScroll} className="scroll min-h-0 flex-1">
        <div className="mx-auto max-w-3xl px-4 pb-6 pt-4">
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
      </div>

      {head && <Composer id={id} head={head} />}
      {menu && head && <ThreadMenu head={head} onClose={() => setMenu(false)} onDone={onBack} />}
    </div>
  );
}

function OutgoingMessage({ threadId, message: o }: { threadId: string; message: Outgoing }) {
  return (
    <div className="mt-6 flex flex-col items-end gap-1">
      <div className={`max-w-[85%] whitespace-pre-wrap break-words rounded-2xl bg-surface-2 px-3.5 py-2 text-[15px] leading-[1.45] ${o.failed ? "" : "opacity-60"}`}>{o.text}</div>
      {o.failed ? (
        <div className="flex items-center gap-3 text-[12.5px]">
          <span className="text-bad">{o.failed}</span>
          <button className="text-ink-2 underline" onClick={() => store.send(threadId, o.text, o.id)}>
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
  const input = useRef<HTMLTextAreaElement>(null);
  const live = useStore().status.kind === "live";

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
    if (!message) return;
    store.send(id, message);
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
        <div className="flex items-end gap-2 rounded-[14px] border border-line bg-[#242424] py-1.5 pl-3.5 pr-1.5">
          <textarea
            ref={input}
            rows={1}
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={head.done ? "A message reopens this thread" : head.running ? "Queue a message" : "Message"}
            className="m-0 block max-h-48 min-h-9 flex-1 resize-none appearance-none border-0 bg-transparent p-0 py-[7px] text-[16px] leading-[22px] text-ink outline-none placeholder:text-ink-3"
            enterKeyHint="send"
          />
          {head.running && !text.trim() ? (
            <button className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-ink text-bg active:opacity-80" onClick={stop} aria-label="Stop">
              <span className="h-3 w-3 rounded-[3px] bg-current" />
            </button>
          ) : (
            <button
              className="flex h-9 w-9 shrink-0 items-center justify-center rounded-full bg-ink text-bg disabled:bg-surface-2 disabled:text-ink-3"
              disabled={!text.trim() || !live}
              onClick={send}
              aria-label={head.running ? "Queue" : "Send"}
            >
              <Icon name="up" size={18} stroke={2.5} />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

function ThreadMenu({ head, onClose, onDone }: { head: P.ThreadHead; onClose: () => void; onDone: () => void }) {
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
              onDone();
            },
            true,
          )}
    </Sheet>
  );
}
