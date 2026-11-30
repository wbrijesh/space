// What the app shows, kept current from the Mac: the thread list, the open thread's view, and
// messages on their way. The Mac works the views out (crates/space-mobile/src/view.rs); this
// only applies its changes, exactly as `view::apply` does.
//
// After a reconnect the list and the open thread are read again whole, so nothing that changed
// while the phone was away is missed or applied twice.

import { useSyncExternalStore } from "react";

import { Connection, RpcError, type Status } from "./connection";
import * as P from "./generated";
import { type Mac, currentMac, forgetMac, saveMac, socketUrl } from "./macs";

/** A message sent from here, until the thread shows it (or why it couldn't go). */
export interface Outgoing {
  id: string;
  text: string;
  /** Upload ids of what it carries. */
  attachments: string[];
  failed: string | null;
}

export interface State {
  mac: Mac | null;
  status: Status;
  list: P.ThreadList | null;
  /** The thread shown, and its view once read. */
  openId: string | null;
  view: P.ThreadView | null;
  /** Why the open thread couldn't be read. */
  openError: string | null;
  outgoing: Record<string, Outgoing[]>;
  /** A short message about something that didn't work. */
  notice: string | null;
}

export function applyChange(view: P.ThreadView, change: P.ViewChange): P.ThreadView {
  const head = change.head ?? view.head;
  const c = change.blocks;
  switch (c.kind) {
    case "same":
      return { head, blocks: view.blocks };
    case "replace":
      return { head, blocks: [...view.blocks.slice(0, c.from), ...c.blocks] };
    case "appendText": {
      const blocks = view.blocks.slice();
      const b = blocks[c.index];
      if (b?.kind === "reply") blocks[c.index] = { ...b, markdown: b.markdown + c.text };
      return { head, blocks };
    }
  }
}

/** The ids of the messages a view shows, sent or waiting. */
export function shownIds(view: P.ThreadView): Set<string> {
  const ids = new Set<string>(view.head.queued.map((q) => q.id));
  for (const b of view.blocks) if (b.kind === "user" && b.id) ids.add(b.id);
  return ids;
}

const offset = () => -new Date().getTimezoneOffset();

class Store {
  private state: State = { mac: null, status: { kind: "connecting" }, list: null, openId: null, view: null, openError: null, outgoing: {}, notice: null };
  private listeners = new Set<() => void>();
  conn: Connection | null = null;
  private unsubscribe: (() => void)[] = [];

  subscribe = (f: () => void) => {
    this.listeners.add(f);
    return () => this.listeners.delete(f);
  };

  get = () => this.state;

  private set(patch: Partial<State>) {
    this.state = { ...this.state, ...patch };
    for (const f of this.listeners) f();
  }

  /** Connect to the Mac in use (or `mac`). */
  connect(mac: Mac | null = currentMac()) {
    this.disconnect();
    this.set({ mac, list: null, view: null, openError: null, status: { kind: "connecting" } });
    if (!mac) return;
    const conn = new Connection({
      url: socketUrl(mac.host),
      token: mac.token,
      // Another build speaks this Mac's protocol: the loader picks it.
      onOtherProtocol: () => location.replace("/"),
    });
    this.conn = conn;
    this.unsubscribe = [
      conn.onStatus((status) => {
        const wasLive = this.state.status.kind === "live";
        this.set({ status });
        if (status.kind === "live" && !wasLive) this.refresh();
        if (status.kind === "live" && status.macName !== mac.name) saveMac({ ...mac, name: status.macName });
      }),
      conn.onNotification((method, params) => this.note(method, params)),
    ];
    conn.start();
  }

  disconnect() {
    this.unsubscribe.forEach((f) => f());
    this.unsubscribe = [];
    this.conn?.stop();
    this.conn = null;
  }

  /** Stop using this Mac on this phone. */
  forget() {
    const mac = this.state.mac;
    this.disconnect();
    if (mac) forgetMac(mac.host);
    this.connect();
  }

  /** Back in front: check the socket still works. */
  wake() {
    void this.conn?.wake();
  }

  private call<T>(method: string, params: unknown): Promise<T> {
    if (!this.conn) return Promise.reject(new RpcError(0, "not connected"));
    return this.conn.call<T>(method, params);
  }

  /** The list pulled down: make sure the Mac still answers (at once, if it was down), then read
   * the list again. Done once the list is current; what went wrong shows as the status does. */
  async pull() {
    if (!this.conn) return;
    await this.conn.wake();
    await this.readList();
  }

  /** Read the list and the open thread again (after connecting). */
  private refresh() {
    void this.readList();
    if (this.state.openId) void this.readThread(this.state.openId);
  }

  private readList(): Promise<void> {
    return this.call<P.ThreadList>(P.THREADS, { utcOffsetMinutes: offset() } satisfies P.ThreadsParams).then(
      (list) => this.set({ list }),
      (e) => this.notify(e),
    );
  }

  private note(method: string, params: unknown) {
    if (method === P.THREADS_CHANGED) {
      this.set({ list: params as P.ThreadList });
    } else if (method === P.THREAD_CHANGED) {
      const { threadId, change } = params as P.ThreadChanged;
      const view = this.state.view;
      if (threadId !== this.state.openId || !view) return;
      const next = applyChange(view, change);
      this.set({ view: next, outgoing: this.settled(threadId, next) });
    }
  }

  /** Messages on their way that the view now shows are done. */
  private settled(threadId: string, view: P.ThreadView): Record<string, Outgoing[]> {
    const mine = this.state.outgoing[threadId];
    if (!mine?.length) return this.state.outgoing;
    const shown = shownIds(view);
    return { ...this.state.outgoing, [threadId]: mine.filter((o) => !shown.has(o.id)) };
  }

  open(id: string) {
    if (this.state.openId === id && this.state.view) return;
    this.set({ openId: id, view: null, openError: null });
    void this.readThread(id);
  }

  private async readThread(id: string) {
    try {
      const view = await this.call<P.ThreadView>(P.OPEN, { threadId: id } satisfies P.ThreadRef);
      if (this.state.openId === id) this.set({ view, openError: null, outgoing: this.settled(id, view) });
    } catch (e) {
      if (this.state.openId === id) this.set({ openError: e instanceof Error ? e.message : String(e) });
    }
  }

  close() {
    const id = this.state.openId;
    this.set({ openId: null, view: null, openError: null });
    if (id) this.call(P.CLOSE, { threadId: id }).catch(() => {});
  }

  async newThread(project: string): Promise<string | null> {
    try {
      const row = await this.call<P.ThreadRow>(P.NEW_THREAD, { project } satisfies P.NewThreadParams);
      this.open(row.id);
      return row.id;
    } catch (e) {
      this.notify(e);
      return null;
    }
  }

  projects(): Promise<P.Project[]> {
    return this.call<P.Project[]>(P.PROJECTS, {});
  }

  /** Requests as the attachments code makes them. */
  readonly caller = { call: <T>(method: string, params: unknown) => this.call<T>(method, params) };

  send(threadId: string, text: string, attachments: string[] = [], id: string = crypto.randomUUID()) {
    const mine = (this.state.outgoing[threadId] ?? []).filter((o) => o.id !== id);
    this.set({ outgoing: { ...this.state.outgoing, [threadId]: [...mine, { id, text, attachments, failed: null }] } });
    this.call<P.Sent>(P.SEND, { threadId, messageId: id, text, attachments } satisfies P.SendParams).catch((e) => {
      const why = e instanceof Error ? e.message : String(e);
      const list = (this.state.outgoing[threadId] ?? []).map((o) => (o.id === id ? { ...o, failed: why } : o));
      this.set({ outgoing: { ...this.state.outgoing, [threadId]: list } });
    });
  }

  /** Take back a message that couldn't go. */
  dropOutgoing(threadId: string, id: string) {
    const list = (this.state.outgoing[threadId] ?? []).filter((o) => o.id !== id);
    this.set({ outgoing: { ...this.state.outgoing, [threadId]: list } });
  }

  /** Stop the turn: what waited for it comes back. */
  async stop(threadId: string): Promise<P.QueuedMessage[]> {
    try {
      return await this.call<P.QueuedMessage[]>(P.STOP, { threadId } satisfies P.ThreadRef);
    } catch (e) {
      this.notify(e);
      return [];
    }
  }

  unqueue(threadId: string, messageId: string) {
    this.call(P.UNQUEUE, { threadId, messageId } satisfies P.UnqueueParams).catch((e) => this.notify(e));
  }

  answer(threadId: string, requestId: number, optionId: string | null) {
    this.call(P.ANSWER, { threadId, requestId, optionId } satisfies P.AnswerParams).catch((e) => {
      // Sent again after a reconnect, the first one had gone through.
      if (!(e instanceof RpcError && e.code === P.CANT_NOW)) this.notify(e);
    });
  }

  update(params: P.UpdateParams) {
    this.call(P.UPDATE, params).catch((e) => this.notify(e));
  }

  configure(params: P.ConfigureParams) {
    this.call(P.CONFIGURE, params).catch((e) => this.notify(e));
  }

  notify(e: unknown) {
    const message = e instanceof Error ? e.message : String(e);
    if (message === "closed") return;
    this.set({ notice: message });
  }

  clearNotice() {
    this.set({ notice: null });
  }
}

export const store = new Store();

export function useStore(): State {
  return useSyncExternalStore(store.subscribe, store.get);
}
