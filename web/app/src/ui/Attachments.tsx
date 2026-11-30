// Attachments on the phone: what the composer is about to send (thumbnails with × and a ring
// while each uploads), what a message carried (a picture's thumbnail, a paste's first lines, a
// file's name), and the whole of one, opened on a tap.

import { useEffect, useState } from "react";

import { objectUrl, sizeLabel } from "../attachments";
import type * as P from "../generated";
import { store, useStore } from "../store";
import { Icon, Spinner } from "./icons";
import { ScrollArea } from "./ScrollArea";

/** Something in the composer, uploading or ready to go. */
export interface Draft {
  local: string;
  kind: P.AttachmentKind;
  name: string;
  size: number;
  /** A picture's own preview (an object URL), or a paste's text. */
  preview: string | null;
  /** 0…1 while it uploads. */
  progress: number;
  uploadId: string | null;
  error: string | null;
}

export function DraftStrip({ drafts, onRemove }: { drafts: Draft[]; onRemove: (local: string) => void }) {
  if (drafts.length === 0) return null;
  return (
    <div className="flex gap-2 overflow-x-auto px-0.5 pb-2 pt-1">
      {drafts.map((d) => (
        <div key={d.local} className="relative shrink-0">
          {d.kind === "image" && d.preview ? (
            <img src={d.preview} alt={d.name} className="h-16 w-16 rounded-xl object-cover" />
          ) : (
            <div className="flex h-16 w-36 flex-col justify-between rounded-xl border border-line bg-surface px-2.5 py-2">
              <div className="truncate text-[12.5px] font-medium">{d.kind === "text" ? "Pasted text" : d.name}</div>
              <div className={`truncate text-[11.5px] text-ink-3 ${d.kind === "text" ? "font-mono" : ""}`}>{d.kind === "text" ? (d.preview ?? "").slice(0, 60) : sizeLabel(d.size)}</div>
            </div>
          )}
          {d.uploadId === null && !d.error && <Ring progress={d.progress} />}
          {d.error && (
            <div className="absolute inset-0 flex items-center justify-center rounded-xl bg-black/60 px-1 text-center text-[10.5px] leading-tight text-bad">{d.error}</div>
          )}
          <button
            className="absolute -right-1.5 -top-1.5 flex h-6 w-6 items-center justify-center rounded-full border border-line bg-surface-2 text-ink-2 active:bg-pressed"
            onClick={() => onRemove(d.local)}
            aria-label={`Remove ${d.name}`}
          >
            <Icon name="x" size={13} stroke={2.5} />
          </button>
        </div>
      ))}
    </div>
  );
}

/** A ring over a draft while it uploads. */
function Ring({ progress }: { progress: number }) {
  const r = 11;
  const c = 2 * Math.PI * r;
  return (
    <div className="absolute inset-0 flex items-center justify-center rounded-xl bg-black/45">
      <svg width="28" height="28" viewBox="0 0 28 28" aria-label={`Uploading, ${Math.round(progress * 100)}%`} role="img">
        <circle cx="14" cy="14" r={r} fill="none" stroke="rgba(255,255,255,0.25)" strokeWidth="3" />
        <circle
          cx="14"
          cy="14"
          r={r}
          fill="none"
          stroke="white"
          strokeWidth="3"
          strokeLinecap="round"
          strokeDasharray={c}
          strokeDashoffset={c * (1 - Math.max(0.04, progress))}
          transform="rotate(-90 14 14)"
          className="transition-[stroke-dashoffset] duration-200"
        />
      </svg>
    </div>
  );
}

/** What a message carried, above its bubble: pictures as thumbnails, pastes and files as cards. */
export function MessageAttachments({ threadId, attachments }: { threadId: string; attachments: P.Attachment[] }) {
  const [open, setOpen] = useState<P.Attachment | null>(null);
  if (attachments.length === 0) return null;
  const pictures = attachments.filter((a) => a.kind === "image");
  const others = attachments.filter((a) => a.kind !== "image");
  return (
    <>
      {pictures.length > 0 && (
        <div className="flex max-w-[85%] flex-wrap justify-end gap-1.5">
          {pictures.map((a) => (
            <Thumbnail key={a.id} threadId={threadId} attachment={a} single={pictures.length === 1} onOpen={() => setOpen(a)} />
          ))}
        </div>
      )}
      {others.map((a) => (
        <button key={a.id} className="max-w-[85%] rounded-xl border border-line bg-surface px-3 py-2 text-left active:bg-surface-2" onClick={() => setOpen(a)}>
          {a.kind === "text" ? (
            <>
              <div className="text-[12.5px] text-ink-3">Pasted text · {(a.chars ?? 0).toLocaleString()} characters</div>
              {a.preview && <pre className="mt-1 line-clamp-3 whitespace-pre-wrap break-words font-mono text-[12px] leading-snug text-ink-2">{a.preview}</pre>}
            </>
          ) : (
            <div className="flex items-center gap-2.5">
              <Icon name="file" size={18} className="text-ink-3" />
              <div className="min-w-0">
                <div className="truncate text-[14px]">{a.name ?? "File"}</div>
                <div className="text-[12px] text-ink-3">{a.size == null ? "Not on the computer any more" : sizeLabel(a.size)}</div>
              </div>
            </div>
          )}
        </button>
      ))}
      {open && <Viewer threadId={threadId} attachment={open} onClose={() => setOpen(null)} />}
    </>
  );
}

function Thumbnail({ threadId, attachment: a, single, onOpen }: { threadId: string; attachment: P.Attachment; single: boolean; onOpen: () => void }) {
  const host = useStore().mac?.host ?? "";
  const [url, setUrl] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let live = true;
    objectUrl(store.caller, host, threadId, a.id, true).then(
      (u) => live && setUrl(u),
      () => live && setFailed(true),
    );
    return () => {
      live = false;
    };
  }, [host, threadId, a.id]);
  // One picture shows at its shape; several as squares.
  const ratio = a.width && a.height ? a.width / a.height : 1;
  const style = single ? { width: ratio >= 1 ? 220 : Math.round(220 * ratio), height: ratio >= 1 ? Math.round(220 / ratio) : 220 } : { width: 96, height: 96 };
  return (
    <button className="overflow-hidden rounded-xl bg-surface" style={style} onClick={onOpen} aria-label={a.name ?? "Picture"}>
      {url ? (
        <img src={url} alt={a.name ?? ""} className="h-full w-full object-cover" />
      ) : (
        <div className="flex h-full w-full items-center justify-center text-ink-3">{failed ? <Icon name="alert" size={16} /> : <Spinner size={16} />}</div>
      )}
    </button>
  );
}

/** The whole of an attachment: a picture full size, a paste's text, a file opened by iOS. */
function Viewer({ threadId, attachment: a, onClose }: { threadId: string; attachment: P.Attachment; onClose: () => void }) {
  const host = useStore().mac?.host ?? "";
  const [url, setUrl] = useState<string | null>(null);
  const [text, setText] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    objectUrl(store.caller, host, threadId, a.id, false).then(
      async (u) => {
        if (!live) return;
        if (a.kind === "text") setText(await (await fetch(u)).text());
        else setUrl(u);
      },
      (e) => live && setError(e instanceof Error ? e.message : String(e)),
    );
    return () => {
      live = false;
    };
  }, [host, threadId, a.id, a.kind]);
  return (
    <div className="fixed inset-0 z-50 flex flex-col bg-bg" role="dialog" aria-modal="true" aria-label={a.name ?? "Attachment"}>
      <div className="safe-top flex shrink-0 items-center gap-2 px-2 py-2">
        <button className="flex h-10 w-10 items-center justify-center rounded-lg text-ink-2 active:bg-surface" onClick={onClose} aria-label="Close">
          <Icon name="x" size={22} />
        </button>
        <div className="min-w-0 flex-1 truncate text-[14px] text-ink-2">{a.kind === "text" ? `Pasted text · ${(a.chars ?? 0).toLocaleString()} characters` : (a.name ?? "")}</div>
        {url && a.kind === "file" && (
          <a className="rounded-lg bg-surface-2 px-3 py-1.5 text-[14px] active:bg-pressed" href={url} download={a.name ?? "file"}>
            Open
          </a>
        )}
      </div>
      <ScrollArea className="min-h-0 flex-1" contentClassName="h-full">
        {error && <div className="p-6 text-center text-[14px] text-bad">{error}</div>}
        {!url && !text && !error && (
          <div className="flex h-full items-center justify-center text-ink-3">
            <Spinner size={22} />
          </div>
        )}
        {url && a.kind === "image" && <img src={url} alt={a.name ?? ""} className="mx-auto max-h-full max-w-full object-contain" />}
        {url && a.kind === "file" && (
          <div className="flex h-full flex-col items-center justify-center gap-2 px-8 text-center">
            <Icon name="file" size={40} className="text-ink-3" />
            <div className="text-[15px]">{a.name}</div>
            <div className="text-[13px] text-ink-3">{sizeLabel(a.size)}</div>
          </div>
        )}
        {text !== null && <pre className="whitespace-pre-wrap break-words p-4 font-mono text-[12.5px] leading-relaxed text-ink-2">{text}</pre>}
      </ScrollArea>
    </div>
  );
}
