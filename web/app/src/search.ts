// Thread search on the phone: whether it's shown, what was typed and whether done threads are
// searched too, per Mac, kept in localStorage so the list comes back to it (after opening a
// result, or the next time the app opens).

import { useSyncExternalStore } from "react";

export interface SearchState {
  open: boolean;
  query: string;
  done: boolean;
}

const CLOSED: SearchState = { open: false, query: "", done: false };
const key = (host: string) => `space.search.${host}`;
const cache = new Map<string, SearchState>();
const listeners = new Set<() => void>();

export function searchState(host: string | undefined): SearchState {
  if (!host) return CLOSED;
  let s = cache.get(host);
  if (!s) {
    try {
      const v = JSON.parse(localStorage.getItem(key(host)) ?? "null") as Partial<SearchState> | null;
      s = { open: v?.open === true, query: typeof v?.query === "string" ? v.query : "", done: v?.done === true };
    } catch {
      s = CLOSED;
    }
    cache.set(host, s);
  }
  return s;
}

export function setSearch(host: string, patch: Partial<SearchState>) {
  const s = { ...searchState(host), ...patch };
  cache.set(host, s);
  localStorage.setItem(key(host), JSON.stringify(s));
  for (const f of listeners) f();
}

export function useSearchState(host: string | undefined): SearchState {
  return useSyncExternalStore(
    (f) => {
      listeners.add(f);
      return () => listeners.delete(f);
    },
    () => searchState(host),
  );
}
