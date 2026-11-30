// The Mac's new build, from the phone: a line at the top while there's something to do or to
// know (ready, waiting for threads to finish, switching, failed), and a sheet saying what
// switching costs, with the same choices as the Mac's update notice.

import type * as P from "../generated";
import { SWITCH_LIMIT, type State, store } from "../store";
import { Icon, Spinner } from "./icons";
import { Sheet } from "./Sheet";

/** How long the Mac waits for a phone to reach a new build before going back (`PHONE_GRACE`). */
const GRACE_MINUTES = 5;

/** The Mac is switching now (it may not answer meanwhile). */
export function switchingNow(s: State): boolean {
  return s.switching !== null && s.switching.host === s.mac?.host && Date.now() - s.switching.since < SWITCH_LIMIT;
}

/** The top line for the update, if there's one to show. */
export function updateLine(s: State): { text: string; tone: "plain" | "warn"; busy: boolean } | null {
  if (switchingNow(s)) {
    const v = s.switching?.version;
    return { text: `Switching your computer to Space ${v}…`, tone: "plain", busy: true };
  }
  const u = s.update;
  if (s.status.kind !== "live" || !u) return null;
  switch (u.stage) {
    case "getting":
      return null;
    case "switching":
      return { text: `Switching your computer to Space ${u.version}…`, tone: "plain", busy: true };
    case "failed":
      return { text: u.version ? `Space ${u.version} isn't ready.` : "Your computer can't check for updates.", tone: "warn", busy: false };
    case "ready":
      if (u.waitingForIdle) return { text: `Space ${u.version} restarts when every thread is done.`, tone: "plain", busy: true };
      return { text: `Space ${u.version} is ready on your computer.`, tone: "plain", busy: false };
  }
}

export function UpdateBar({ line }: { line: NonNullable<ReturnType<typeof updateLine>> }) {
  const tone = line.tone === "warn" ? "bg-warn/15 text-warn" : "bg-accent/15 text-ink";
  return (
    <button className={`safe-top shrink-0 px-4 pb-2 text-left text-[13px] ${tone}`} onClick={() => store.showUpdate(true)}>
      <div className="flex items-center gap-2 pt-2">
        {line.busy ? <Spinner size={14} /> : <Icon name="up" size={14} />}
        <span className="min-w-0 flex-1">{line.text}</span>
        <Icon name="right" size={14} className="text-ink-3" />
      </div>
    </button>
  );
}

/** What switching to `u` costs, as the Mac's notice says it. */
function cost(u: P.MacUpdate): string {
  switch (u.kind) {
    case "app":
      return "Only the window on your computer relaunches. Nothing stops, and this app stays connected.";
    case "server":
      return "The server restarts. Nothing stops; this app reconnects in a moment.";
    default:
      if (u.waitingForIdle) return `It restarts once every thread is done (${working(u.working)} now). Restarting now stops ${u.working === 1 ? "it" : "them"}.`;
      if (u.working === 0) return "Agents restart; no thread is working.";
      return `Agents restart, so ${u.working === 1 ? "the working thread" : `${u.working} working threads`} would stop.`;
  }
}

const working = (n: number) => (n === 1 ? "1 thread working" : `${n} threads working`);

export function UpdateSheet({ s }: { s: State }) {
  const close = () => store.showUpdate(false);
  const u = s.update;
  const build = s.status.kind === "live" ? s.status.build : s.switching?.from;
  const row = (label: string, f: () => void, tone: "accent" | "bad" | "plain" = "plain") => (
    <button
      key={label}
      className={`flex h-12 w-full items-center px-4 text-left text-[16px] font-medium active:bg-surface-2 ${tone === "accent" ? "text-accent" : tone === "bad" ? "text-bad" : ""}`}
      onClick={f}
    >
      {label}
    </button>
  );
  const apply = (whenIdle: boolean) => {
    if (!u) return;
    store.applyUpdate(u.version, whenIdle);
    // An App update leaves nothing to watch here; the rest show their progress at the top.
    close();
  };

  let body: React.ReactNode;
  let actions: React.ReactNode[] = [];
  const text = (t: string, warn = false) => <p className={`px-4 pb-3 text-[15px] leading-relaxed ${warn ? "text-warn" : "text-ink-2"}`}>{t}</p>;

  if (switchingNow(s) || u?.stage === "switching") {
    const v = s.switching?.version ?? u?.version;
    body = (
      <>
        <div className="flex items-center gap-2 px-4 pb-2 text-[16px]">
          <Spinner size={16} /> Switching to Space {v}…
        </div>
        {text(`Keep this app open: it reconnects once the new build is up. If no phone reaches it within ${GRACE_MINUTES} minutes, your computer goes back to ${s.switching?.from ?? "the build before"}.`)}
      </>
    );
    actions = [row("Close", close)];
  } else if (!u || u.stage === "getting") {
    body = text(u ? `Space ${u.version} is being built.` : "Your computer is on the newest build.");
    actions = [row("Close", close)];
  } else if (u.stage === "failed") {
    body = text(u.error ?? `Space ${u.version} isn't ready.`, true);
    actions = [row("Close", close)];
  } else {
    body = (
      <>
        <div className="px-4 pb-2 font-mono text-[15px]">
          {build ?? "?"} <span className="text-ink-3">→</span> {u.version}
        </div>
        {u.error && text(u.error, true)}
        {text(cost(u))}
        {u.kind !== "app" && text(`If no phone reaches the new build within ${GRACE_MINUTES} minutes, your computer goes back to ${build ?? "this one"}.`)}
      </>
    );
    if (u.kind === "app") actions = [row("Relaunch", () => apply(false), "accent")];
    else if (u.kind === "server") actions = [row("Restart", () => apply(false), "accent")];
    else if (u.waitingForIdle) actions = [row("Restart now", () => apply(false), "bad")];
    else if (u.working === 0) actions = [row("Restart", () => apply(false), "accent")];
    else actions = [row("Restart when idle", () => apply(true), "accent"), row("Restart now", () => apply(false), "bad")];
    actions.push(row("Not now", close));
  }

  return (
    <Sheet title="Update Space" onClose={close}>
      <div className="pt-1">{body}</div>
      <div className="border-t border-line">{actions}</div>
    </Sheet>
  );
}
