// The thread list, as the Mac's sidebar has it: the inbox's pinned threads first, then the inbox by
// project. The title bar's Done button swaps it for the Done view (done threads by project, the last
// done first in each), and its search button for thread search. A project's header collapses it (a
// tap), offers Pin Project (a long press), and starts a new thread in it (its +). The title bar's +
// starts one in any folder threads worked in.

import { useEffect, useRef, useState } from "react";

import type * as P from "../generated";
import { macs } from "../macs";
import { arrange, mostUrgent, setDoneView, toggleCollapsed, togglePinned, useProjectPrefs } from "../projects";
import { type SearchState, setSearch, useSearchState } from "../search";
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
  const [newOpen, setNewOpen] = useState(false);
  const [macsOpen, setMacsOpen] = useState(false);
  const [menuFor, setMenuFor] = useState<P.ThreadRow | null>(null);
  const [projectMenu, setProjectMenu] = useState<P.ProjectGroup | null>(null);
  const host = s.mac?.host;
  const prefs = useProjectPrefs(host);
  const search = useSearchState(host);
  // The field gets the keyboard when search is opened here, not when the list comes back to it.
  const [focusSearch, setFocusSearch] = useState(false);
  const newIn = async (path: string) => {
    const id = await store.newThread(path);
    if (id) onOpen(id);
  };
  const groups = (list: P.ProjectGroup[], done: boolean) =>
    arrange(list, prefs.pinned).map((g) => (
      <Project
        key={g.path}
        group={g}
        pinned={prefs.pinned.includes(g.path)}
        collapsed={(done ? prefs.collapsedDone : prefs.collapsed).includes(g.path)}
        done={done}
        onToggle={() => host && toggleCollapsed(host, g.path, done)}
        onMenu={() => setProjectMenu(g)}
        onNew={done ? undefined : () => void newIn(g.path)}
        onOpen={onOpen}
        onRowMenu={setMenuFor}
      />
    ));
  const doneCount = s.list ? s.list.done.reduce((n, g) => n + g.threads.length, 0) : 0;
  // Search and the Done view take turns; search wins if both were left on.
  const doneView = prefs.doneView && !search.open;
  const macName = s.status.kind === "live" ? s.status.macName : s.mac?.name;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <header className="safe-top shrink-0 border-b border-line bg-chrome">
        <div className="flex h-12 items-center gap-2 pl-4 pr-1.5">
          <button className="min-w-0 flex-1 text-left" onClick={() => setMacsOpen(true)}>
            <div className="text-[17px] font-semibold">
              {doneView ? "Done" : "Threads"}
              {doneView && <span className="ml-1.5 font-normal text-ink-3">{doneCount}</span>}
            </div>
            <div className="truncate text-[12px] text-ink-3">{macName}</div>
          </button>
          <button
            className={`flex h-10 w-10 items-center justify-center rounded-lg active:bg-surface disabled:opacity-40 ${doneView ? "bg-surface text-ink" : "text-ink-2"}`}
            onClick={() => {
              if (!host) return;
              setSearch(host, { open: false });
              setDoneView(host, !doneView);
            }}
            disabled={!host}
            aria-label="Done threads"
            aria-pressed={doneView}
          >
            <Icon name="archive" size={20} />
          </button>
          <button
            className={`flex h-10 w-10 items-center justify-center rounded-lg active:bg-surface disabled:opacity-40 ${search.open ? "bg-surface text-ink" : "text-ink-2"}`}
            onClick={() => {
              if (!host) return;
              setFocusSearch(!search.open);
              setDoneView(host, false);
              setSearch(host, { open: !search.open });
            }}
            disabled={!host}
            aria-label="Search threads"
            aria-pressed={search.open}
          >
            <Icon name="search" size={20} />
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
      {search.open && host ? (
        <SearchView host={host} state={search} focus={focusSearch} onOpen={onOpen} />
      ) : (
      <ScrollArea className="min-h-0 flex-1" contentClassName="pb-[env(safe-area-inset-bottom)]" onRefresh={() => store.pull()}>
        {!s.list && (
          <div className="flex justify-center py-16 text-ink-3">
            <Spinner size={20} />
          </div>
        )}
        {s.list && doneView && s.list.done.length === 0 && <div className="px-6 py-16 text-center text-[15px] text-ink-3">No done threads.</div>}
        {s.list && !doneView && s.list.inbox.length === 0 && s.list.pinned.length === 0 && (
          <div className="px-6 py-16 text-center text-[15px] text-ink-3">{s.list.done.length > 0 ? "Nothing in the inbox." : "No threads yet. Start one with +."}</div>
        )}
        {s.list && doneView && <div className="mx-auto max-w-3xl px-2 py-2">{groups(s.list.done, true)}</div>}
        {s.list && !doneView && (
          <div className="mx-auto max-w-3xl px-2 py-2">
            {s.list.pinned.length > 0 && <div className="px-3 pb-1 pt-1 text-[12px] text-ink-3">Pinned</div>}
            {s.list.pinned.map((r) => (
              <Row key={`pinned-${r.id}`} row={r} onOpen={onOpen} onMenu={setMenuFor} />
            ))}
            {groups(s.list.inbox, false)}
          </div>
        )}
      </ScrollArea>
      )}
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
      {projectMenu && host && (
        <Sheet title={projectMenu.name} onClose={() => setProjectMenu(null)}>
          <button
            className="flex h-12 w-full items-center px-4 text-left text-[16px] active:bg-surface-2"
            onClick={() => {
              togglePinned(host, projectMenu.path);
              setProjectMenu(null);
            }}
          >
            {prefs.pinned.includes(projectMenu.path) ? "Unpin Project" : "Pin Project"}
          </button>
        </Sheet>
      )}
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

/** Thread search: the field and Include Done, then the threads that match by project (the phone's
 * pinned projects first), each with the line it matched in. A result opens its thread; coming back,
 * the search is still here. */
function SearchView({ host, state, focus, onOpen }: { host: string; state: SearchState; focus: boolean; onOpen: (id: string) => void }) {
  const prefs = useProjectPrefs(host);
  const [results, setResults] = useState<P.SearchResults | null>(null);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (!state.query.trim()) {
      setResults(null);
      setBusy(false);
      return;
    }
    let live = true;
    setBusy(true);
    const t = setTimeout(() => {
      store
        .search(state.query, state.done)
        .then(
          (r) => live && setResults(r),
          () => live && setResults({ groups: [] }),
        )
        .finally(() => live && setBusy(false));
    }, 200);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [state.query, state.done]);
  const groups = results ? arrange(results.groups, prefs.pinned) : [];
  const hint = !state.query.trim() ? "Search titles, projects and what was said" : busy && !results ? "Searching…" : groups.length === 0 ? "No threads match" : null;
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="shrink-0 px-3 pt-2">
        <div className="flex h-10 items-center gap-2 rounded-lg bg-surface px-3">
          <Icon name="search" size={16} className="text-ink-3" />
          <input
            className="min-w-0 flex-1 bg-transparent text-[16px] outline-none placeholder:text-ink-3"
            placeholder="Search threads"
            value={state.query}
            autoFocus={focus}
            enterKeyHint="search"
            onChange={(e) => setSearch(host, { query: e.target.value })}
          />
          {state.query && (
            <button className="text-ink-3" onClick={() => setSearch(host, { query: "" })} aria-label="Clear">
              <Icon name="x" size={16} />
            </button>
          )}
        </div>
        <button className="flex h-10 w-full items-center px-1 text-left text-[13px] text-ink-2" role="switch" aria-checked={state.done} onClick={() => setSearch(host, { done: !state.done })}>
          <span className="flex-1">Include Done</span>
          <span className={`flex h-5 w-9 items-center rounded-full p-0.5 transition-colors ${state.done ? "bg-accent" : "bg-surface-2"}`}>
            <span className={`h-4 w-4 rounded-full bg-ink transition-transform ${state.done ? "translate-x-4" : ""}`} />
          </span>
        </button>
      </div>
      <ScrollArea className="min-h-0 flex-1" contentClassName="pb-[env(safe-area-inset-bottom)]">
        <div className="mx-auto max-w-3xl px-2 pb-2">
          {hint && <div className="px-3 py-4 text-[14px] text-ink-3">{hint}</div>}
          {groups.map((g) => (
            <div key={g.path}>
              <div className="mt-3 flex min-h-8 items-center gap-1.5 px-3 text-[13px] font-medium text-ink-2">
                <span className="shrink-0">{g.name}</span>
                {g.parent && <span className="truncate font-normal text-ink-3">{g.parent}</span>}
                {prefs.pinned.includes(g.path) && <Icon name="pin" size={14} className="ml-auto text-ink-3" />}
              </div>
              {g.threads.map((r) => (
                <button key={r.id} className="flex min-h-11 w-full flex-col justify-center rounded-lg px-3 py-2 text-left active:bg-surface" onClick={() => onOpen(r.id)}>
                  <div className={`w-full truncate text-[15.5px] ${r.done ? "text-ink-2" : ""}`}>{r.title}</div>
                  {r.snippet && <div className="w-full truncate text-[12.5px] text-ink-3">{r.snippet}</div>}
                </button>
              ))}
            </div>
          ))}
        </div>
      </ScrollArea>
    </div>
  );
}

/** A project's header and, unless it's collapsed, its threads. */
function Project(props: {
  group: P.ProjectGroup;
  pinned: boolean;
  collapsed: boolean;
  done: boolean;
  onToggle: () => void;
  onMenu: () => void;
  onNew?: () => void;
  onOpen: (id: string) => void;
  onRowMenu: (row: P.ThreadRow) => void;
}) {
  const { group: g, pinned, collapsed, done } = props;
  const press = useLongPress(props.onMenu);
  const icon = collapsed ? mostUrgent(g.threads.map((r) => r.icon)) : "none";
  return (
    <>
      <div className="mt-3 flex min-h-10 items-center">
        <button
          className="flex min-h-10 min-w-0 flex-1 items-center gap-1.5 rounded-lg px-3 text-left text-[13px] font-medium text-ink-2 active:bg-surface"
          {...press.handlers}
          onClick={() => {
            if (press.fired.current) press.fired.current = false;
            else props.onToggle();
          }}
          aria-expanded={!collapsed}
        >
          <span className="shrink-0">{g.name}</span>
          {g.parent && <span className="truncate font-normal text-ink-3">{g.parent}</span>}
          {collapsed && <Icon name="right" size={14} className="text-ink-3" />}
          <span className="flex-1" />
          {collapsed && <span className="font-normal text-ink-3">{g.threads.length}</span>}
          {icon !== "none" ? <RowMark icon={icon} /> : pinned ? <Icon name="pin" size={14} className="text-ink-3" /> : null}
        </button>
        {props.onNew && (
          <button className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg text-ink-3 active:bg-surface" onClick={props.onNew} aria-label={`New thread in ${g.name}`}>
            <Icon name="plus" size={18} />
          </button>
        )}
      </div>
      {!collapsed && g.threads.map((r) => <Row key={r.id} row={r} onOpen={props.onOpen} onMenu={props.onRowMenu} dim={done} pin={r.pinned && !done} />)}
    </>
  );
}

/** What a row shows on its right ([`P.RowIcon`]). */
function RowMark({ icon }: { icon: P.RowIcon }) {
  switch (icon) {
    case "working":
      return <Spinner size={16} />;
    case "needsYou":
      return <span className="h-2 w-2 shrink-0 rounded-full bg-warn" aria-label="Needs you" />;
    case "paused":
      return <Icon name="pause" size={16} className="text-warn" />;
    case "unread":
      return <span className="h-2 w-2 shrink-0 rounded-full bg-accent" aria-label="New reply" />;
    case "error":
      return <span className="h-2 w-2 shrink-0 rounded-full bg-bad" aria-label="Failed" />;
    case "none":
      return null;
  }
}

function Row({ row: r, onOpen, onMenu, dim = false, pin = false }: { row: P.ThreadRow; onOpen: (id: string) => void; onMenu: (row: P.ThreadRow) => void; dim?: boolean; pin?: boolean }) {
  const press = useLongPress(() => onMenu(r));
  return (
    <button
      className="flex min-h-11 w-full items-center gap-3 rounded-lg px-3 py-2 text-left active:bg-surface"
      {...press.handlers}
      onClick={() => {
        // The tap that ended a long press doesn't open the thread.
        if (press.fired.current) press.fired.current = false;
        else onOpen(r.id);
      }}
    >
      <div className={`min-w-0 flex-1 truncate text-[15.5px] ${dim ? "text-ink-2" : ""}`}>{r.title}</div>
      {r.icon !== "none" ? <RowMark icon={r.icon} /> : pin ? <Icon name="pin" size={14} className="text-ink-3" /> : null}
    </button>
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
