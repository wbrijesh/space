// The thread list, as the Mac's sidebar has it: pinned first, then by date, done ones folded
// away under Done. A new thread starts in one of the folders threads worked in.

import { useRef, useState } from "react";

import type * as P from "../generated";
import { macs } from "../macs";
import { store, useStore } from "../store";
import { Icon, Spinner } from "./icons";
import { ScrollArea } from "./ScrollArea";
import { Sheet } from "./Sheet";
import { ThreadMenu } from "./Thread";

/** How long a press is held before it's a long press (as iOS's context menus). */
const LONG_PRESS = 450;
/** A finger that moves this far is scrolling, not pressing. */
const SLOP = 10;

export function Threads({ onOpen, onPair }: { onOpen: (id: string) => void; onPair: () => void }) {
  const s = useStore();
  const [doneOpen, setDoneOpen] = useState(false);
  const [newOpen, setNewOpen] = useState(false);
  const [macsOpen, setMacsOpen] = useState(false);
  const [menuFor, setMenuFor] = useState<P.ThreadRow | null>(null);
  const macName = s.status.kind === "live" ? s.status.macName : s.mac?.name;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="safe-top shrink-0 border-b border-line bg-chrome">
        <div className="flex h-12 items-center gap-2 pl-4 pr-1.5">
          <button className="min-w-0 flex-1 text-left" onClick={() => setMacsOpen(true)}>
            <div className="text-[17px] font-semibold">Threads</div>
            <div className="truncate text-[12px] text-ink-3">{macName}</div>
          </button>
          <button
            className="flex h-10 w-10 items-center justify-center rounded-lg text-ink-2 active:bg-surface disabled:opacity-40"
            onClick={() => setNewOpen(true)}
            disabled={s.status.kind !== "live"}
            aria-label="New thread"
          >
            <Icon name="plus" size={22} />
          </button>
        </div>
      </header>
      <ScrollArea className="min-h-0 flex-1" contentClassName="pb-[env(safe-area-inset-bottom)]" onRefresh={() => store.pull()}>
        {!s.list && (
          <div className="flex justify-center py-16 text-ink-3">
            <Spinner size={20} />
          </div>
        )}
        {s.list && s.list.open.length === 0 && s.list.done.length === 0 && <div className="px-6 py-16 text-center text-[15px] text-ink-3">No threads yet. Start one with +.</div>}
        {s.list && (
          <div className="mx-auto max-w-3xl px-2 py-2">
            {s.list.open.map((r, i) => (
              <Row key={r.id} row={r} first={i === 0} onOpen={onOpen} onMenu={setMenuFor} />
            ))}
            {s.list.done.length > 0 && (
              <>
                <button className="mt-4 flex h-9 w-full items-center gap-1.5 px-3 text-left text-[13px] font-medium text-ink-2" onClick={() => setDoneOpen(!doneOpen)} aria-expanded={doneOpen}>
                  Done <span className="text-ink-3">{s.list.done.length}</span>
                  <Icon name="right" size={14} className={`ml-auto transition-transform ${doneOpen ? "rotate-90" : ""}`} />
                </button>
                {doneOpen && s.list.done.map((r, i) => <Row key={r.id} row={r} first={i === 0} onOpen={onOpen} onMenu={setMenuFor} dim />)}
              </>
            )}
          </div>
        )}
      </ScrollArea>
      {newOpen && (
        <NewThread
          onClose={() => setNewOpen(false)}
          onMade={(id) => {
            setNewOpen(false);
            onOpen(id);
          }}
        />
      )}
      {macsOpen && <Macs onClose={() => setMacsOpen(false)} onPair={onPair} />}
      {menuFor && (
        <ThreadMenu head={{ id: menuFor.id, title: menuFor.title, pinned: menuFor.pinned, done: menuFor.doneMs !== null }} onClose={() => setMenuFor(null)} />
      )}
    </div>
  );
}

/** A press held still for [`LONG_PRESS`] calls `onLong` (and the tap that ends it does nothing);
 * a right click does too. */
function useLongPress(onLong: () => void) {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const start = useRef<{ x: number; y: number } | null>(null);
  const fired = useRef(false);
  const cancel = () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
  };
  return {
    fired,
    handlers: {
      onTouchStart: (e: React.TouchEvent) => {
        const t = e.touches[0];
        fired.current = false;
        start.current = t ? { x: t.clientX, y: t.clientY } : null;
        cancel();
        timer.current = setTimeout(() => {
          timer.current = null;
          fired.current = true;
          onLong();
        }, LONG_PRESS);
      },
      onTouchMove: (e: React.TouchEvent) => {
        const t = e.touches[0];
        if (t && start.current && Math.hypot(t.clientX - start.current.x, t.clientY - start.current.y) > SLOP) cancel();
      },
      onTouchEnd: (e: React.TouchEvent) => {
        cancel();
        // No tap after a long press: it would land on the menu that just opened.
        if (fired.current) e.preventDefault();
      },
      onTouchCancel: cancel,
      onContextMenu: (e: React.MouseEvent) => {
        e.preventDefault();
        cancel();
        fired.current = true;
        onLong();
      },
    },
  };
}

function Row({ row: r, first, onOpen, onMenu, dim = false }: { row: P.ThreadRow; first: boolean; onOpen: (id: string) => void; onMenu: (row: P.ThreadRow) => void; dim?: boolean }) {
  const press = useLongPress(() => onMenu(r));
  return (
    <>
      {r.header && <div className={`px-3 pb-1 text-[12px] text-ink-3 ${first ? "pt-1" : "pt-4"}`}>{r.header}</div>}
      <button
        className="flex min-h-12 w-full items-center gap-3 rounded-lg px-3 py-2 text-left active:bg-surface"
        {...press.handlers}
        onClick={() => {
          // The tap that ended a long press doesn't open the thread.
          if (press.fired.current) press.fired.current = false;
          else onOpen(r.id);
        }}
      >
        <div className="min-w-0 flex-1">
          <div className={`truncate text-[15.5px] ${dim ? "text-ink-2" : ""}`}>{r.title}</div>
          <div className="truncate text-[12.5px] text-ink-3">{r.projectName}</div>
        </div>
        {r.needsYou ? <span className="h-2 w-2 shrink-0 rounded-full bg-warn" aria-label="Needs you" /> : r.running ? <Spinner size={16} /> : null}
      </button>
    </>
  );
}

function NewThread({ onClose, onMade }: { onClose: () => void; onMade: (id: string) => void }) {
  const [projects, setProjects] = useState<P.Project[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  if (projects === null && !error) {
    store.projects().then(setProjects, (e) => setError(String(e?.message ?? e)));
  }
  return (
    <Sheet title="New thread in" onClose={onClose}>
      {!projects && !error && (
        <div className="flex justify-center py-6 text-ink-3">
          <Spinner size={18} />
        </div>
      )}
      {error && <div className="px-4 py-3 text-[14px] text-bad">{error}</div>}
      <ScrollArea className="max-h-[60vh]">
        {projects?.map((p) => (
          <button
            key={p.path}
            className="flex min-h-12 w-full items-center gap-3 px-4 py-2 text-left active:bg-surface-2"
            onClick={async () => {
              const id = await store.newThread(p.path);
              if (id) onMade(id);
            }}
          >
            <Icon name="folder" size={18} className="text-ink-3" />
            <div className="min-w-0">
              <div className="truncate text-[16px]">{p.name}</div>
              <div className="truncate text-[12.5px] text-ink-3">{p.label}</div>
            </div>
          </button>
        ))}
      </ScrollArea>
    </Sheet>
  );
}

function Macs({ onClose, onPair }: { onClose: () => void; onPair: () => void }) {
  const s = useStore();
  const all = macs();
  return (
    <Sheet title="Computers" onClose={onClose}>
      {all.map((m) => (
        <button
          key={m.host}
          className="flex min-h-12 w-full items-center gap-3 px-4 text-left active:bg-surface-2"
          onClick={() => {
            onClose();
            if (m.host !== s.mac?.host) store.connect(m);
          }}
        >
          <Icon name="laptop" size={18} className="text-ink-3" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-[16px]">{m.name}</div>
            <div className="truncate text-[12.5px] text-ink-3">{m.host}</div>
          </div>
          {m.host === s.mac?.host && <Icon name="check" size={18} className="text-accent" />}
        </button>
      ))}
      <button className="flex h-12 w-full items-center px-4 text-left text-[16px] active:bg-surface-2" onClick={() => { onClose(); onPair(); }}>
        Pair another computer
      </button>
      {s.mac && (
        <button
          className="flex h-12 w-full items-center px-4 text-left text-[16px] text-bad active:bg-surface-2"
          onClick={() => {
            if (window.confirm(`Stop using ${s.mac?.name} on this phone? You can pair it again from its Settings.`)) {
              onClose();
              store.forget();
            }
          }}
        >
          Unpair {s.mac.name}
        </button>
      )}
    </Sheet>
  );
}
