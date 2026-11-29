// A thread's transcript, drawn from the Mac's view of it (crates/space-mobile/src/view.rs):
// your messages, replies, work folded into sections, what waits for you. The only state kept
// here is which sections, thoughts and calls you opened or folded.

import { memo, useState } from "react";

import type * as P from "../generated";
import { markdown } from "../markdown";
import { store } from "../store";
import { Icon, Spinner } from "./icons";

export function Blocks({ threadId, blocks, open, setOpen }: { threadId: string; blocks: P.Block[]; open: Record<string, boolean>; setOpen: (key: string, open: boolean) => void }) {
  return (
    <>
      {blocks.map((b, i) => (
        <div key={b.key} className={gapBefore(blocks[i - 1], b)}>
          <BlockView threadId={threadId} block={b} open={open} setOpen={setOpen} />
        </div>
      ))}
    </>
  );
}

/** Rows of work sit close together; text and cards get room. */
function gapBefore(prev: P.Block | undefined, b: P.Block): string {
  if (!prev) return "";
  const row = (x: P.Block) => ["section", "thought", "tool", "answered", "divider", "turnEnd"].includes(x.kind);
  if (b.kind === "turnEnd") return "mt-1";
  if (row(prev) && row(b)) return "mt-1";
  if (b.kind === "user") return "mt-6";
  return "mt-3";
}

function BlockView({ threadId, block: b, open, setOpen }: { threadId: string; block: P.Block; open: Record<string, boolean>; setOpen: (key: string, open: boolean) => void }) {
  switch (b.kind) {
    case "user":
      return <UserMessage block={b} />;
    case "reply":
      return <Reply markdown={b.markdown} />;
    case "section": {
      const isOpen = open[b.key] ?? b.open;
      return (
        <div>
          <button
            className="flex min-h-9 w-full items-center gap-2 rounded-lg px-2 text-left text-[13.5px] text-ink-3 active:bg-surface"
            onClick={() => setOpen(b.key, !isOpen)}
            aria-expanded={isOpen}
          >
            {b.live ? <Spinner size={15} /> : <Icon name="section" size={15} />}
            <span className="min-w-0 flex-1">{isOpen ? b.fullLabel : b.label}</span>
            {b.failed > 0 && <span className="shrink-0 text-bad">· {b.failed} failed</span>}
            <Icon name="right" size={14} className={`transition-transform duration-150 ${isOpen ? "rotate-90" : ""}`} />
          </button>
          {isOpen && (
            <div className="ml-[15px] mt-1 flex flex-col gap-1 border-l border-line pl-3">
              {b.rows.map((r) => (
                <BlockView key={r.key} threadId={threadId} block={r} open={open} setOpen={setOpen} />
              ))}
            </div>
          )}
        </div>
      );
    }
    case "thought":
      return <Thought block={b} open={open[b.key] ?? false} setOpen={(o) => setOpen(b.key, o)} />;
    case "tool":
      return <Tool block={b} open={open[b.key] ?? false} setOpen={(o) => setOpen(b.key, o)} />;
    case "answered":
      return (
        <div className="flex min-h-9 items-center gap-2 px-2 text-[13.5px] text-ink-3">
          <Icon name={b.allowed ? "check" : "x"} size={15} />
          <span className="min-w-0 truncate">{b.line}</span>
        </div>
      );
    case "plan":
      return <PlanCard steps={b.steps} />;
    case "permission":
      return <Permission threadId={threadId} block={b} />;
    case "error":
      return (
        <div className="flex gap-2.5 rounded-xl border border-bad/40 bg-bad/10 px-3.5 py-3 text-[14px]">
          <Icon name="alert" size={16} className="mt-0.5 text-bad" />
          <div className="min-w-0 flex-1 whitespace-pre-wrap break-words">{b.text}</div>
        </div>
      );
    case "divider":
      return (
        <div className="flex items-center gap-3 py-1 text-[12px] text-ink-3">
          <div className="h-px flex-1 bg-line" />
          {b.note}
          <div className="h-px flex-1 bg-line" />
        </div>
      );
    case "turnEnd": {
      const parts = [b.took, b.used, b.atMs ? clock(b.atMs) : null].filter(Boolean);
      return parts.length ? <div className="px-2 text-[12px] text-ink-3">{parts.join(" · ")}</div> : null;
    }
  }
}

function UserMessage({ block: b }: { block: Extract<P.Block, { kind: "user" }> }) {
  const extras = [b.images ? `${b.images} picture${b.images > 1 ? "s" : ""}` : null, b.pastes ? `${b.pastes} paste${b.pastes > 1 ? "s" : ""}` : null, ...b.files].filter(Boolean);
  return (
    <div className="flex flex-col items-end gap-1">
      {b.quote && <div className="max-w-[85%] truncate border-l-2 border-line-strong pl-2 text-[13px] text-ink-3">{b.quote}</div>}
      <div className="max-w-[85%] whitespace-pre-wrap break-words rounded-2xl bg-surface-2 px-3.5 py-2 text-[15px] leading-[1.45]">
        {b.text}
        {extras.length > 0 && <div className="mt-1 text-[12.5px] text-ink-3">{extras.join(" · ")}</div>}
      </div>
    </div>
  );
}

const Reply = memo(function Reply({ markdown: text }: { markdown: string }) {
  return <div className="md px-0.5" dangerouslySetInnerHTML={{ __html: markdown(text) }} />;
});

function Thought({ block: b, open, setOpen }: { block: Extract<P.Block, { kind: "thought" }>; open: boolean; setOpen: (o: boolean) => void }) {
  return (
    <div>
      <button className="flex min-h-9 w-full items-center gap-2 rounded-lg px-2 text-left text-[13.5px] text-ink-3 active:bg-surface" onClick={() => setOpen(!open)} aria-expanded={open}>
        {b.live ? <Spinner size={15} /> : <Icon name="right" size={14} className={`transition-transform duration-150 ${open ? "rotate-90" : ""}`} />}
        <span>{b.live ? "Thinking…" : "Thought"}</span>
      </button>
      {(open || b.live) && b.text.trim() && <div className="whitespace-pre-wrap px-2 pb-1 pl-8 text-[13.5px] leading-relaxed text-ink-3">{b.text}</div>}
    </div>
  );
}

function Tool({ block: b, open, setOpen }: { block: Extract<P.Block, { kind: "tool" }>; open: boolean; setOpen: (o: boolean) => void }) {
  const state = {
    pending: <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-ink-3" />,
    running: <Spinner size={14} />,
    done: <Icon name="check" size={14} className="text-ink-3" />,
    failed: <Icon name="x" size={14} className="text-bad" />,
    held: <span className="shrink-0 text-[12px] text-warn">Paused</span>,
    blocked: <span className="shrink-0 text-[12px] text-bad">Blocked</span>,
  }[b.status];
  const canOpen = Boolean(b.output || b.note);
  return (
    <div>
      <button
        className="flex min-h-9 w-full items-center gap-2 rounded-lg px-2 text-left text-[13.5px] active:bg-surface disabled:active:bg-transparent"
        onClick={() => canOpen && setOpen(!open)}
        disabled={!canOpen}
        aria-expanded={canOpen ? open : undefined}
      >
        <span className="shrink-0 font-medium text-ink-2">{b.name}</span>
        <span className="min-w-0 flex-1 truncate font-mono text-[12.5px] text-ink-3">{b.detail}</span>
        {state}
      </button>
      {open && (
        <div className="mb-1 ml-2 mt-0.5 rounded-lg border border-line bg-side p-2.5">
          {b.note && <div className="mb-1 text-[12.5px] text-warn">{b.note}</div>}
          {b.output && <pre className="overflow-x-auto whitespace-pre font-mono text-[12px] leading-relaxed text-ink-2">{b.output}</pre>}
          {b.moreLines > 0 && <div className="mt-1 text-[12px] text-ink-3">{b.moreLines} more lines</div>}
        </div>
      )}
    </div>
  );
}

export function PlanCard({ steps }: { steps: P.PlanStep[] }) {
  return (
    <div className="rounded-xl border border-line bg-surface px-3.5 py-2.5">
      {steps.map((s, i) => (
        <div key={i} className="flex items-start gap-2 py-0.5 text-[14px]">
          <span className={`mt-[3px] flex h-3.5 w-3.5 shrink-0 items-center justify-center rounded-full border ${s.status === "completed" ? "border-ink-3 bg-ink-3 text-bg" : s.status === "in_progress" ? "border-accent" : "border-line-strong"}`}>
            {s.status === "completed" && <Icon name="check" size={10} stroke={3} />}
          </span>
          <span className={s.status === "completed" ? "text-ink-3 line-through" : ""}>{s.text}</span>
        </div>
      ))}
    </div>
  );
}

function Permission({ threadId, block: b }: { threadId: string; block: Extract<P.Block, { kind: "permission" }> }) {
  const [answered, setAnswered] = useState<string | null>(null);
  return (
    <div className="rounded-2xl border border-warn/40 bg-surface p-4">
      <div className="flex items-center gap-2 text-[13.5px] text-warn">
        <Icon name={b.reason ? "shield" : "alert"} size={16} />
        {b.heading}
      </div>
      <div className="mt-2 flex min-w-0 items-baseline gap-2">
        <span className="shrink-0 font-medium">{b.name}</span>
        <span className="min-w-0 break-all font-mono text-[12.5px] text-ink-2">{b.detail}</span>
      </div>
      {b.reason && <div className="mt-2 text-[13.5px] text-ink-2">{b.reason}</div>}
      <div className="mt-3 flex flex-wrap gap-2">
        {b.options.map((o) => (
          <button
            key={o.id}
            disabled={answered !== null}
            className={`h-9 rounded-lg px-3.5 text-[14px] font-medium disabled:opacity-50 ${o.allow ? "bg-accent text-white active:bg-accent/80" : "bg-surface-2 active:bg-pressed"}`}
            onClick={() => {
              setAnswered(o.id);
              store.answer(threadId, b.requestId, o.id);
            }}
          >
            {o.name}
          </button>
        ))}
      </div>
    </div>
  );
}

function clock(ms: number): string {
  return new Date(ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}
