// The phone's own say over the list's projects, per Mac: the ones pinned (they lead, in the order
// pinned) and the ones collapsed (the inbox's and Done's apart), kept in localStorage. The Mac
// keeps its own; the list comes laid out from the Mac otherwise (space_core::sidebar).

import { useSyncExternalStore } from "react";

import type * as P from "./generated";

export interface ProjectPrefs {
  pinned: string[];
  collapsed: string[];
  collapsedDone: string[];
}

const EMPTY: ProjectPrefs = { pinned: [], collapsed: [], collapsedDone: [] };
const key = (host: string) => `space.projects.${host}`;

function read(host: string): ProjectPrefs {
  try {
    const p = JSON.parse(localStorage.getItem(key(host)) ?? "null") as Partial<ProjectPrefs> | null;
    const list = (v: unknown) => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
    return { pinned: list(p?.pinned), collapsed: list(p?.collapsed), collapsedDone: list(p?.collapsedDone) };
  } catch {
    return EMPTY;
  }
}

const cache = new Map<string, ProjectPrefs>();
const listeners = new Set<() => void>();

export function projectPrefs(host: string | undefined): ProjectPrefs {
  if (!host) return EMPTY;
  let p = cache.get(host);
  if (!p) {
    p = read(host);
    cache.set(host, p);
  }
  return p;
}

function write(host: string, p: ProjectPrefs) {
  cache.set(host, p);
  localStorage.setItem(key(host), JSON.stringify(p));
  for (const f of listeners) f();
}

const toggled = (list: string[], path: string) => (list.includes(path) ? list.filter((x) => x !== path) : [...list, path]);

/** Pin the project (after those pinned already), or unpin it. */
export function togglePinned(host: string, path: string) {
  const p = projectPrefs(host);
  write(host, { ...p, pinned: toggled(p.pinned, path) });
}

/** Collapse the inbox's project (Done's, with `done`), or expand it. */
export function toggleCollapsed(host: string, path: string, done: boolean) {
  const p = projectPrefs(host);
  write(host, done ? { ...p, collapsedDone: toggled(p.collapsedDone, path) } : { ...p, collapsed: toggled(p.collapsed, path) });
}

export function useProjectPrefs(host: string | undefined): ProjectPrefs {
  return useSyncExternalStore(
    (f) => {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    () => projectPrefs(host),
  );
}

/** The groups with the pinned ones first, in the order they were pinned; the rest as they came. */
export function arrange(groups: P.ProjectGroup[], pinned: string[]): P.ProjectGroup[] {
  const rank = (g: P.ProjectGroup) => {
    const i = pinned.indexOf(g.path);
    return i < 0 ? pinned.length : i;
  };
  return groups.map((g, i) => ({ g, i })).sort((a, b) => rank(a.g) - rank(b.g) || a.i - b.i).map(({ g }) => g);
}

/** Every row of the list, once each. */
export function allRows(list: P.ThreadList): P.ThreadRow[] {
  return [...list.pinned, ...list.inbox.flatMap((g) => g.threads), ...list.done.flatMap((g) => g.threads)];
}

/** The most pressing of `icons`, by the Mac's priority (a collapsed project shows its threads' this way). */
export function mostUrgent(icons: P.RowIcon[]): P.RowIcon {
  const order: P.RowIcon[] = ["none", "unread", "error", "working", "needsYou", "paused"];
  return icons.reduce<P.RowIcon>((a, b) => (order.indexOf(b) > order.indexOf(a) ? b : a), "none");
}
