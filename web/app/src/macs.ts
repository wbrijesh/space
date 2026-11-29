// The Macs this phone is paired with, kept where the loader (root/loader.js) reads them. These
// keys and their shapes are a contract with the loader and every other build: add fields,
// never rename or remove one.

export interface Mac {
  /** `mac.tailnet.ts.net`, with `:port` when not 443 (or `127.0.0.1:port` while developing). */
  host: string;
  token: string;
  name: string;
}

export interface PendingPairing {
  host: string;
  code: string;
}

const MACS = "space.macs";
const CURRENT = "space.mac";
const PAIRING = "space.pairing";

function read<T>(key: string): T | null {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "null") as T | null;
  } catch {
    return null;
  }
}

export function macs(): Mac[] {
  const list = read<Mac[]>(MACS);
  return Array.isArray(list) ? list.filter((m) => m && typeof m.host === "string" && typeof m.token === "string") : [];
}

export function currentMac(): Mac | null {
  const host = localStorage.getItem(CURRENT);
  const all = macs();
  return all.find((m) => m.host === host) ?? all[0] ?? null;
}

export function saveMac(mac: Mac) {
  const rest = macs().filter((m) => m.host !== mac.host);
  localStorage.setItem(MACS, JSON.stringify([...rest, mac]));
  localStorage.setItem(CURRENT, mac.host);
}

export function useMac(host: string) {
  localStorage.setItem(CURRENT, host);
}

export function forgetMac(host: string) {
  const rest = macs().filter((m) => m.host !== host);
  localStorage.setItem(MACS, JSON.stringify(rest));
  if (localStorage.getItem(CURRENT) === host) {
    if (rest[0]) localStorage.setItem(CURRENT, rest[0].host);
    else localStorage.removeItem(CURRENT);
  }
}

export function pendingPairing(): PendingPairing | null {
  const p = read<PendingPairing>(PAIRING);
  return p && typeof p.host === "string" && typeof p.code === "string" ? p : null;
}

export function setPendingPairing(p: PendingPairing | null) {
  if (p) localStorage.setItem(PAIRING, JSON.stringify(p));
  else localStorage.removeItem(PAIRING);
}

/** `ws://` on this computer (developing), `wss://` on the tailnet. */
export function socketUrl(host: string): string {
  return (/^(127\.0\.0\.1|localhost)(:|$)/.test(host) ? "ws://" : "wss://") + host;
}

/**
 * What a pairing QR code holds: `https://space.brijesh.dev/pair#<host>/<code>` (the Mac's
 * Settings ▸ Mobile). `null`: not one.
 */
export function parsePairingLink(text: string): PendingPairing | null {
  const m = /\/pair#([^/\s]+)\/([A-Za-z0-9-]+)\s*$/.exec(text.trim());
  if (!m || !m[1] || !m[2]) return null;
  return { host: decodeURIComponent(m[1]), code: m[2] };
}

/** A Mac's address as typed: without a scheme or a trailing slash. */
export function cleanHost(typed: string): string {
  return typed.trim().replace(/^(wss?|https?):\/\//, "").replace(/\/+$/, "");
}
