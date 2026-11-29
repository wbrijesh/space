import { describe, expect, test } from "bun:test";

import { Connection, type Socket } from "./connection";
import * as P from "./generated";

/** A Mac on the other end: answers the hello and requests as `answer` says. */
class FakeSocket implements Socket {
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: unknown }) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  sent: Record<string, unknown>[] = [];
  closed = false;
  constructor(private mac: FakeMac) {}
  send(data: string) {
    const m = JSON.parse(data);
    this.sent.push(m);
    this.mac.received(this, m);
  }
  close() {
    this.closed = true;
  }
  reply(m: unknown) {
    this.onmessage?.({ data: JSON.stringify(m) });
  }
}

class FakeMac {
  sockets: FakeSocket[] = [];
  protocol = P.MOBILE_PROTOCOL;
  /** Answers by method; `null`: no answer (lost). */
  answer: (method: string, params: any) => unknown = (method) => {
    if (method === P.SIGN_IN) return { result: { macName: "Mac", agent: { models: [], efforts: [] } } };
    return { result: null };
  };
  open = () => {
    const s = new FakeSocket(this);
    this.sockets.push(s);
    queueMicrotask(() => s.onopen?.());
    return s;
  };
  received(s: FakeSocket, m: any) {
    if (m.space === "hello") {
      queueMicrotask(() => s.reply({ space: "hello", protocol: this.protocol, build: "1", updateReady: false }));
      return;
    }
    const a = this.answer(m.method, m.params);
    if (a) queueMicrotask(() => s.reply({ jsonrpc: "2.0", id: m.id, ...(a as object) }));
  }
  last() {
    return this.sockets[this.sockets.length - 1]!;
  }
}

/** Timers run when `tick` says. */
function clock() {
  let now = 0;
  const timers: { at: number; f: () => void; id: number }[] = [];
  let ids = 0;
  return {
    now: () => now,
    setTimer: (f: () => void, ms: number) => {
      const id = ++ids;
      timers.push({ at: now + ms, f, id });
      return id;
    },
    clearTimer: (id: unknown) => {
      const ix = timers.findIndex((t) => t.id === id);
      if (ix >= 0) timers.splice(ix, 1);
    },
    async tick(ms: number) {
      now += ms;
      for (;;) {
        timers.sort((a, b) => a.at - b.at);
        const t = timers[0];
        if (!t || t.at > now) break;
        timers.shift();
        t.f();
        await settle();
      }
      await settle();
    },
  };
}

const settle = () => new Promise((r) => setTimeout(r, 0));

function connection(mac: FakeMac, c = clock(), extra: Partial<ConstructorParameters<typeof Connection>[0]> = {}) {
  const conn = new Connection({ url: "ws://x", token: "t", open: mac.open, ...c, ...extra });
  return conn;
}

describe("connection", () => {
  test("signs in, then requests go out", async () => {
    const mac = new FakeMac();
    const conn = connection(mac);
    conn.start();
    await settle();
    await settle();
    expect(conn.status.kind).toBe("live");
    expect(mac.last().sent.map((m) => m.method ?? m.space)).toEqual(["hello", P.SIGN_IN]);
    await conn.call(P.THREADS, { utcOffsetMinutes: 0 });
    expect(mac.last().sent.at(-1)?.method).toBe(P.THREADS);
  });

  test("a request whose answer was lost goes again on the next socket, and one waiting goes once it's back", async () => {
    const mac = new FakeMac();
    const c = clock();
    const conn = connection(mac, c);
    conn.start();
    await settle();
    await settle();
    let lose = true;
    mac.answer = (method) => {
      if (method === P.SIGN_IN) return { result: { macName: "Mac", agent: { models: [], efforts: [] } } };
      if (method === P.SEND && lose) return null;
      return { result: { queued: false } };
    };
    const sent = conn.call<P.Sent>(P.SEND, { threadId: "a", messageId: "m1", text: "hi" });
    await settle();
    // The socket drops before the answer came.
    mac.last().onclose?.();
    expect(conn.status.kind).toBe("down");
    const waiting = conn.call(P.THREADS, { utcOffsetMinutes: 0 });
    lose = false;
    await c.tick(0);
    await settle();
    expect(conn.status.kind).toBe("live");
    expect(await sent).toEqual({ queued: false });
    await waiting;
    const methods = mac.last().sent.map((m) => m.method ?? m.space);
    expect(methods).toEqual(["hello", P.SIGN_IN, P.SEND, P.THREADS]);
    // The same message, with its id: the Mac sends it once.
    expect(mac.last().sent[2]?.params).toEqual({ threadId: "a", messageId: "m1", text: "hi" });
  });

  test("backs off while the Mac can't be reached, and tries at once when woken", async () => {
    const mac = new FakeMac();
    const c = clock();
    let fail = true;
    const conn = new Connection({
      url: "ws://x",
      token: "t",
      ...c,
      open: () => {
        const s = mac.open();
        if (fail) queueMicrotask(() => s.onerror?.());
        return s;
      },
    });
    conn.start();
    await settle();
    const waits: number[] = [];
    for (let i = 0; i < 4; i++) {
      expect(conn.status.kind).toBe("down");
      if (conn.status.kind === "down") waits.push(conn.status.retryAt - c.now());
      await c.tick(conn.status.kind === "down" ? conn.status.retryAt - c.now() : 0);
      await settle();
    }
    expect(waits).toEqual([0, 1000, 2000, 5000]);
    fail = false;
    await conn.wake();
    await settle();
    await settle();
    expect(conn.status.kind).toBe("live");
  });

  test("a socket that looks open but doesn't answer is replaced when the app comes back", async () => {
    const mac = new FakeMac();
    const c = clock();
    const conn = connection(mac, c);
    conn.start();
    await settle();
    await settle();
    const first = mac.last();
    mac.answer = (method) => (method === P.PING ? null : { result: { macName: "Mac", agent: { models: [], efforts: [] } } });
    const woke = conn.wake();
    await c.tick(2500);
    await woke;
    await settle();
    await settle();
    expect(first.closed).toBe(true);
    expect(mac.sockets.length).toBe(2);
  });

  test("a Mac on another protocol hands over to the loader", async () => {
    const mac = new FakeMac();
    mac.protocol = P.MOBILE_PROTOCOL + 1;
    let other = 0;
    const conn = connection(mac, clock(), { onOtherProtocol: (p) => (other = p) });
    conn.start();
    await settle();
    await settle();
    expect(other).toBe(P.MOBILE_PROTOCOL + 1);
    expect(conn.status).toEqual({ kind: "mismatch", mac: P.MOBILE_PROTOCOL + 1 });
  });

  test("a token the Mac doesn't know: unpaired, and it stops trying", async () => {
    const mac = new FakeMac();
    mac.answer = () => ({ error: { code: P.UNKNOWN_DEVICE, message: "not paired" } });
    const conn = connection(mac);
    conn.start();
    await settle();
    await settle();
    expect(conn.status.kind).toBe("unpaired");
    expect(mac.sockets.length).toBe(1);
  });
});
