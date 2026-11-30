// The connection to a Mac: a WebSocket straight to it over Tailscale, kept up for as long as
// the app is in front.
//
// - It opens with the hello (the protocol the Mac speaks). A Mac on another protocol needs
//   another build of the app: the loader is asked to pick it.
// - Then it signs in (or pairs). Until then nothing else is sent.
// - Requests wait while it's down and go out once it's back. Every one the app makes can be
//   sent again safely (a message carries its own id), so one whose answer was lost is sent
//   again after reconnecting.
// - iOS freezes a web app in the background, and its socket may still look open when it comes
//   back. Coming back to the front, it asks the Mac (`ping`) and reconnects at once if no answer
//   comes.
// - Down, it tries again after 0, 1, 2, 5, 10, then every 30 seconds, and at once when the app
//   comes to the front or the network comes back.

import * as P from "./generated";

export type Status =
  | { kind: "connecting" }
  /** `update`: the Mac's new build as signing in found it (the store follows it from there). */
  | { kind: "live"; macName: string; agent: P.AgentOffer; build: string; update: P.MacUpdate | null }
  /** It can't be reached; trying again at `retryAt` (ms). */
  | { kind: "down"; since: number; retryAt: number }
  /** The Mac speaks another protocol than this build (and the loader has no build for it). */
  | { kind: "mismatch"; mac: number }
  /** The token was refused: this phone isn't paired with it (any more). */
  | { kind: "unpaired" };

export class RpcError extends Error {
  constructor(readonly code: number, message: string) {
    super(message);
  }
}

/** The socket, as far as this needs it (a fake one in tests). */
export interface Socket {
  send(data: string): void;
  close(): void;
  onopen: (() => void) | null;
  onmessage: ((e: { data: unknown }) => void) | null;
  onclose: (() => void) | null;
  onerror: (() => void) | null;
}

export interface Options {
  url: string;
  /** Sign in with this; `null`: pair with `pairing`. */
  token: string | null;
  pairing?: { code: string; deviceName: string };
  open?: (url: string) => Socket;
  now?: () => number;
  setTimer?: (f: () => void, ms: number) => unknown;
  clearTimer?: (t: unknown) => void;
  /** The Mac speaks another protocol: let the loader choose the build (it reloads the page). */
  onOtherProtocol?: (protocol: number) => void;
}

const BACKOFF = [0, 1000, 2000, 5000, 10000, 30000];
const HELLO_WAIT = 8000;
const PING_WAIT = 2500;

interface Pending {
  method: string;
  params: unknown;
  resolve: (v: unknown) => void;
  reject: (e: Error) => void;
  /** Sent on the current socket (else it waits for the next). */
  sentOn: number | null;
}

export class Connection {
  status: Status = { kind: "connecting" };
  /** Paired here: the token to keep. */
  paired: P.Paired | null = null;
  private socket: Socket | null = null;
  /** Which socket this is, so a late event from an old one changes nothing. */
  private generation = 0;
  private stage: "hello" | "auth" | "live" | "closed" = "closed";
  private nextId = 1;
  private pending = new Map<number, Pending>();
  private attempts = 0;
  private timer: unknown = null;
  private stopped = false;
  private statusListeners = new Set<(s: Status) => void>();
  private noteListeners = new Set<(method: string, params: unknown) => void>();
  private readonly o: Required<Omit<Options, "pairing" | "onOtherProtocol">> & Pick<Options, "pairing" | "onOtherProtocol">;

  constructor(options: Options) {
    this.o = {
      open: (url) => new WebSocket(url) as unknown as Socket,
      now: () => Date.now(),
      setTimer: (f, ms) => setTimeout(f, ms),
      clearTimer: (t) => clearTimeout(t as number),
      ...options,
    };
  }

  onStatus(f: (s: Status) => void): () => void {
    this.statusListeners.add(f);
    return () => this.statusListeners.delete(f);
  }

  onNotification(f: (method: string, params: unknown) => void): () => void {
    this.noteListeners.add(f);
    return () => this.noteListeners.delete(f);
  }

  start() {
    this.stopped = false;
    this.connect();
  }

  stop() {
    this.stopped = true;
    this.o.clearTimer(this.timer);
    this.drop();
    for (const p of this.pending.values()) p.reject(new RpcError(0, "closed"));
    this.pending.clear();
  }

  /** The app came to the front, or the network came back: make sure the socket still works. */
  async wake() {
    if (this.stopped) return;
    if (this.status.kind === "down" || this.stage === "closed") {
      this.attempts = 0;
      this.o.clearTimer(this.timer);
      this.connect();
      return;
    }
    if (this.stage !== "live") return;
    const gen = this.generation;
    const answered = await Promise.race([
      this.call(P.PING, {}).then(() => true, () => false),
      new Promise<boolean>((r) => this.o.setTimer(() => r(false), PING_WAIT)),
    ]);
    if (!answered && gen === this.generation && !this.stopped) {
      this.drop();
      this.attempts = 0;
      this.connect();
    }
  }

  /** A request, sent now or once the connection is back (again, if its answer was lost). */
  call<T = unknown>(method: string, params: unknown): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const id = this.nextId++;
      this.pending.set(id, { method, params, resolve: resolve as (v: unknown) => void, reject, sentOn: null });
      if (this.stage === "live") this.send(id);
    });
  }

  private setStatus(s: Status) {
    this.status = s;
    for (const f of this.statusListeners) f(s);
  }

  private connect() {
    if (this.stopped) return;
    this.drop();
    const gen = ++this.generation;
    this.stage = "hello";
    if (this.status.kind !== "down") this.setStatus({ kind: "connecting" });
    let socket: Socket;
    try {
      socket = this.o.open(this.o.url);
    } catch {
      this.lost(gen);
      return;
    }
    this.socket = socket;
    const helloTimer = this.o.setTimer(() => gen === this.generation && this.stage === "hello" && this.lost(gen), HELLO_WAIT);
    socket.onopen = () => {
      if (gen === this.generation) socket.send(JSON.stringify({ space: P.HELLO }));
    };
    socket.onmessage = (e) => {
      if (gen !== this.generation || typeof e.data !== "string") return;
      let m: Record<string, unknown>;
      try {
        m = JSON.parse(e.data);
      } catch {
        return;
      }
      if (this.stage === "hello") {
        this.o.clearTimer(helloTimer);
        this.welcomed(gen, m as unknown as P.Welcome);
      } else {
        this.message(m);
      }
    };
    socket.onclose = () => this.lost(gen);
    socket.onerror = () => this.lost(gen);
  }

  private welcomed(gen: number, w: P.Welcome) {
    if (w.space !== P.HELLO || typeof w.protocol !== "number") return this.lost(gen);
    if (w.protocol !== P.MOBILE_PROTOCOL) {
      this.stopped = true;
      this.drop();
      this.setStatus({ kind: "mismatch", mac: w.protocol });
      this.o.onOtherProtocol?.(w.protocol);
      return;
    }
    this.stage = "auth";
    const auth = this.o.token
      ? this.raw<P.SignedIn>(P.SIGN_IN, { token: this.o.token } satisfies P.SignInParams)
      : this.raw<P.Paired>(P.PAIR, this.o.pairing satisfies P.PairParams | undefined).then((paired) => {
          this.paired = paired;
          this.o.token = paired.token;
          return this.raw<P.SignedIn>(P.SIGN_IN, { token: paired.token });
        });
    auth.then(
      (signed) => {
        if (gen !== this.generation) return;
        this.stage = "live";
        this.attempts = 0;
        this.setStatus({ kind: "live", macName: signed.macName, agent: signed.agent, build: w.build, update: signed.update });
        // What waited, and what was sent on the last socket without an answer.
        for (const id of [...this.pending.keys()].sort((a, b) => a - b)) this.send(id);
      },
      (e: RpcError) => {
        if (gen !== this.generation) return;
        if (e.code === P.UNKNOWN_DEVICE || e.code === P.BAD_CODE || e.code === P.SLOW_DOWN) {
          this.stopped = true;
          this.drop();
          if (e.code === P.UNKNOWN_DEVICE) this.setStatus({ kind: "unpaired" });
          for (const p of this.pending.values()) p.reject(e);
          this.pending.clear();
          this.authError = e;
          for (const f of this.statusListeners) f(this.status);
        } else {
          this.lost(gen);
        }
      },
    );
  }

  /** Why pairing or signing in was refused (shown on the pairing screen). */
  authError: RpcError | null = null;

  /** A request before signing in: not kept for later. */
  private raw<T>(method: string, params: unknown): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const id = this.nextId++;
      this.pending.set(id, { method, params, resolve: resolve as (v: unknown) => void, reject, sentOn: null });
      this.send(id);
    });
  }

  private send(id: number) {
    const p = this.pending.get(id);
    if (!p || !this.socket) return;
    p.sentOn = this.generation;
    try {
      this.socket.send(JSON.stringify({ jsonrpc: "2.0", id, method: p.method, params: p.params }));
    } catch {
      // It went down: sent again once it's back.
    }
  }

  private message(m: Record<string, unknown>) {
    if (typeof m.id === "number") {
      const p = this.pending.get(m.id);
      if (!p) return;
      this.pending.delete(m.id);
      const error = m.error as { code: number; message: string } | undefined;
      if (error) p.reject(new RpcError(error.code, error.message));
      else p.resolve(m.result);
    } else if (typeof m.method === "string") {
      for (const f of this.noteListeners) f(m.method, m.params);
    }
  }

  private drop() {
    const s = this.socket;
    this.socket = null;
    this.stage = "closed";
    if (s) {
      s.onopen = s.onmessage = s.onclose = s.onerror = null;
      try {
        s.close();
      } catch {
        // Already closed.
      }
    }
  }

  private lost(gen: number) {
    if (gen !== this.generation || this.stopped) return;
    this.drop();
    // Requests from before signing in go; the rest wait for the next socket.
    for (const [id, p] of this.pending) {
      if (p.method === P.PAIR || p.method === P.SIGN_IN) {
        this.pending.delete(id);
        p.reject(new RpcError(0, "disconnected"));
      }
    }
    const wait = BACKOFF[Math.min(this.attempts, BACKOFF.length - 1)] ?? 30000;
    this.attempts++;
    const since = this.status.kind === "down" ? this.status.since : this.o.now();
    this.setStatus({ kind: "down", since, retryAt: this.o.now() + wait });
    this.o.clearTimer(this.timer);
    this.timer = this.o.setTimer(() => this.connect(), wait);
  }
}
