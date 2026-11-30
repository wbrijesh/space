// The app: pairing until there's a Mac, then its threads and the thread you open. What the
// connection is doing shows at the top when it matters: reconnecting (what's shown stays, as
// it was), the Mac not answering, a newer Space on the Mac (which can be switched to from here,
// ui/Update.tsx), the Mac switching to it.

import { useEffect, useState } from "react";

import * as P from "../generated";
import { currentMac, pendingPairing } from "../macs";
import { store, useStore } from "../store";
import { AddToHomeScreen, Pair, inIosBrowser } from "./Pair";
import { Thread } from "./Thread";
import { Threads } from "./Threads";
import { UpdateBar, UpdateSheet, switchingNow, updateLine } from "./Update";

/** The Mac's protocol, when the loader found no build for it (`/p/<latest>/?mac=N`). */
const otherProtocol = Number(new URLSearchParams(location.search).get("mac")) || null;

export function App() {
  const s = useStore();
  const [pairing, setPairing] = useState(() => !currentMac() || pendingPairing() !== null);

  useEffect(() => {
    if (!pairing && !otherProtocol) store.connect();
    return () => store.disconnect();
  }, [pairing]);

  // Back in front, or the network back: is the Mac still there?
  useEffect(() => {
    const wake = () => document.visibilityState === "visible" && store.wake();
    document.addEventListener("visibilitychange", wake);
    window.addEventListener("pageshow", wake);
    window.addEventListener("online", wake);
    return () => {
      document.removeEventListener("visibilitychange", wake);
      window.removeEventListener("pageshow", wake);
      window.removeEventListener("online", wake);
    };
  }, []);

  // The phone's back (and the Mac's ⌘[ in a browser) leaves a thread.
  useEffect(() => {
    const back = () => store.get().openId && store.close();
    window.addEventListener("popstate", back);
    return () => window.removeEventListener("popstate", back);
  }, []);

  if (otherProtocol) return <Mismatch mac={otherProtocol} />;
  if (pairing && inIosBrowser()) return <AddToHomeScreen />;
  if (pairing || s.status.kind === "unpaired") {
    return (
      <Pair
        message={s.status.kind === "unpaired" && !pairing ? `${s.mac?.name ?? "Your computer"} doesn't know this phone any more. Pair it again.` : undefined}
        onCancel={currentMac() && s.status.kind !== "unpaired" ? () => setPairing(false) : undefined}
        onPaired={() => {
          setPairing(false);
          store.connect();
        }}
      />
    );
  }
  if (s.status.kind === "mismatch") return <Mismatch mac={s.status.mac} />;

  const open = (id: string) => {
    history.pushState({ thread: id }, "");
    store.open(id);
  };
  const back = () => {
    if (history.state?.thread) history.back();
    else store.close();
  };
  return (
    <>
      <ConnectionBar />
      {s.openId ? <Thread key={s.openId} id={s.openId} onBack={back} /> : <Threads onOpen={open} onPair={() => setPairing(true)} />}
      {s.updateOpen && <UpdateSheet s={s} />}
      {s.notice && (
        <button className="fixed inset-x-3 bottom-[calc(env(safe-area-inset-bottom)+84px)] z-30 rounded-xl border border-line bg-surface-2 px-4 py-3 text-left text-[14px] shadow-lg" onClick={() => store.clearNotice()}>
          {s.notice}
        </button>
      )}
    </>
  );
}

function ConnectionBar() {
  const s = useStore();
  const [now, setNow] = useState(Date.now());
  const st = s.status;
  useEffect(() => {
    if (st.kind !== "down") return;
    const t = setInterval(() => setNow(Date.now()), 1000);
    return () => clearInterval(t);
  }, [st.kind]);
  // Switching, the Mac doesn't answer for a while: that's expected, and said instead.
  const update = updateLine(s);
  if (update && (st.kind === "live" || switchingNow(s))) return <UpdateBar line={update} />;
  let text: string | null = null;
  let tone = "bg-surface-2 text-ink-2";
  if (st.kind === "connecting" && s.list) text = "Reconnecting…";
  if (st.kind === "down") {
    // A moment: reconnecting. Longer: say what to check.
    if (now - st.since < 8000) text = "Reconnecting…";
    else {
      text = `Can't reach ${s.mac?.name ?? "your computer"}. Is Tailscale on here, and the computer awake with Space running? Trying again${st.retryAt > now ? ` in ${Math.ceil((st.retryAt - now) / 1000)}s` : "…"}`;
      tone = "bg-warn/15 text-warn";
    }
  }
  if (!text) return null;
  return (
    <button className={`safe-top shrink-0 px-4 pb-2 text-left text-[13px] ${tone}`} onClick={() => store.wake()}>
      <div className="pt-2">{text}</div>
    </button>
  );
}

function Mismatch({ mac }: { mac: number }) {
  const newer = mac > P.MOBILE_PROTOCOL;
  return (
    <div className="safe-top flex flex-1 flex-col items-center justify-center px-8 text-center">
      <h1 className="text-[20px] font-semibold">{newer ? "Your computer's Space is newer" : "Update Space on your computer"}</h1>
      <p className="mt-3 text-[15px] leading-relaxed text-ink-2">
        {newer
          ? "This app doesn't have a version for it yet. Try again in a little while."
          : "Your computer runs a Space too old for the app. Update it from its notice or menu bar item, then come back."}
      </p>
      <button className="mt-6 h-11 rounded-xl bg-surface-2 px-5 text-[15px] active:bg-pressed" onClick={() => location.replace("/")}>
        Try again
      </button>
    </div>
  );
}
