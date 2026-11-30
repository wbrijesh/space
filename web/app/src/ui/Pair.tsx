// Pairing with a Mac: scan the QR code its Settings ▸ Mobile shows, or type its address and
// code. On an iPhone this happens in the app on the Home Screen, never in Safari: the two keep
// separate storage, so a token kept in Safari would be no use to the app.

import { useEffect, useRef, useState } from "react";

import { Connection } from "../connection";
import * as P from "../generated";
import { cleanHost, parsePairingLink, pendingPairing, saveMac, setPendingPairing, socketUrl } from "../macs";
import { Icon, SpaceMark, Spinner } from "./icons";
import { ScrollArea } from "./ScrollArea";

/** How long pairing keeps trying to reach the Mac. */
const PAIR_PATIENCE = 25_000;

/** Running in Safari on an iPhone or iPad, not from the Home Screen. */
export function inIosBrowser(): boolean {
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1);
  const standalone = (navigator as { standalone?: boolean }).standalone === true || matchMedia("(display-mode: standalone)").matches;
  return ios && !standalone;
}

function deviceName(): string {
  const ua = navigator.userAgent;
  if (/iPhone/.test(ua)) return "iPhone";
  if (/iPad/.test(ua) || (navigator.platform === "MacIntel" && navigator.maxTouchPoints > 1)) return "iPad";
  if (/Android/.test(ua)) return "Android phone";
  return "Browser";
}

export function AddToHomeScreen() {
  return (
    <ScrollArea className="min-h-0 flex-1" contentClassName="flex flex-col items-center px-8 pb-10 pt-[calc(env(safe-area-inset-top)+4rem)] text-center">
      <SpaceMark size={64} />
      <h1 className="mt-6 text-[24px] font-semibold">Space on your iPhone</h1>
      <p className="mt-3 text-[15px] leading-relaxed text-ink-2">Add it to your Home Screen, then open it from there to pair it with your computer.</p>
      <ol className="mt-8 w-full max-w-sm space-y-4 text-left text-[15px]">
        <li className="flex items-start gap-3">
          <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-surface-2 text-[13px]">1</span>
          <span>
            Tap <Icon name="share" size={16} className="inline align-[-3px]" /> Share in Safari's toolbar.
          </span>
        </li>
        <li className="flex items-start gap-3">
          <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-surface-2 text-[13px]">2</span>
          <span>Choose Add to Home Screen.</span>
        </li>
        <li className="flex items-start gap-3">
          <span className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full bg-surface-2 text-[13px]">3</span>
          <span>Open Space from your Home Screen and tap Pair.</span>
        </li>
      </ol>
      <p className="mt-10 max-w-sm text-[13px] leading-relaxed text-ink-3">Your phone reaches your computer over Tailscale: have the Tailscale app on, signed in to the same tailnet.</p>
    </ScrollArea>
  );
}

export function Pair({ onPaired, onCancel, message }: { onPaired: () => void; onCancel?: () => void; message?: string }) {
  const [scanning, setScanning] = useState(false);
  const [host, setHost] = useState(() => pendingPairing()?.host ?? "");
  const [code, setCode] = useState(() => pendingPairing()?.code ?? "");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const pair = async (h: string, c: string) => {
    setBusy(true);
    setError(null);
    // The first connection to a Mac's name can take a while (Tailscale gets its certificate
    // then): keep trying for a while before saying it can't be reached.
    const giveUpAt = Date.now() + PAIR_PATIENCE;
    const conn = new Connection({
      url: socketUrl(h),
      token: null,
      pairing: { code: c.trim(), deviceName: deviceName() },
      // That Mac needs another build: keep the code for it, and let the loader pick.
      onOtherProtocol: () => {
        setPendingPairing({ host: h, code: c });
        localStorage.setItem("space.mac", h);
        location.replace("/");
      },
    });
    const done = new Promise<void>((resolve) => {
      const stop = conn.onStatus((st) => {
        if (st.kind === "live" && conn.paired) {
          saveMac({ host: h, token: conn.paired.token, name: conn.paired.macName });
          setPendingPairing(null);
          stop();
          conn.stop();
          resolve();
          onPaired();
        } else if (conn.authError) {
          const e = conn.authError;
          setError(e.code === P.BAD_CODE || e.code === P.SLOW_DOWN ? e.message : `Couldn't pair: ${e.message}`);
          setBusy(false);
          stop();
          conn.stop();
          resolve();
        } else if (st.kind === "down" && Date.now() < giveUpAt) {
          setError(null);
        } else if (st.kind === "down") {
          setError(
            `Can't reach ${h}. Check that Tailscale is connected on this phone with "Use Tailscale DNS settings" on, that iCloud Private Relay is off, and that the computer is awake with Space on your phone turned on. Opening https://${h} in Safari should show a page from Space, not an error.`,
          );
          setBusy(false);
          stop();
          conn.stop();
          resolve();
        }
      });
    });
    conn.start();
    await done;
  };

  // Opened from a pairing link: pair with it now.
  useEffect(() => {
    const p = pendingPairing();
    if (p) void pair(p.host, p.code);
  }, []);

  return (
    <ScrollArea className="min-h-0 flex-1" contentClassName="flex flex-col px-6 pb-10 pt-[calc(env(safe-area-inset-top)+3rem)]">
      <div className="flex items-center gap-3">
        {onCancel && (
          <button className="-ml-2 flex h-10 w-10 items-center justify-center rounded-lg text-ink-2 active:bg-surface" onClick={onCancel} aria-label="Back">
            <Icon name="back" size={22} />
          </button>
        )}
        <SpaceMark size={36} />
        <h1 className="text-[22px] font-semibold">Pair with your computer</h1>
      </div>
      <p className="mt-4 text-[15px] leading-relaxed text-ink-2">On your computer, open Space's Settings ▸ Mobile, turn on Space on your phone and click Show code.</p>
      {message && <div className="mt-4 rounded-xl border border-warn/40 bg-warn/10 px-3.5 py-3 text-[14px]">{message}</div>}

      {scanning ? (
        <Scanner
          onCode={(text) => {
            const p = parsePairingLink(text);
            if (!p) return false;
            setScanning(false);
            setHost(p.host);
            setCode(p.code);
            void pair(p.host, p.code);
            return true;
          }}
          onCancel={() => setScanning(false)}
        />
      ) : (
        <button className="mt-6 flex h-12 items-center justify-center gap-2 rounded-xl bg-accent text-[16px] font-medium text-white active:bg-accent/80 disabled:opacity-50" disabled={busy} onClick={() => setScanning(true)}>
          <Icon name="scan" size={20} />
          Scan the code
        </button>
      )}

      <div className="mt-8 text-[13px] text-ink-3">Or type what the computer shows</div>
      <form
        className="mt-2 flex flex-col gap-2"
        onSubmit={(e) => {
          e.preventDefault();
          if (cleanHost(host) && code.trim()) void pair(cleanHost(host), code);
        }}
      >
        <input
          className="h-12 rounded-xl border border-line bg-surface px-3.5 font-mono text-[15px] outline-none placeholder:text-ink-3 focus:border-line-strong"
          placeholder="mac.tailnet.ts.net"
          autoCapitalize="none"
          autoCorrect="off"
          spellCheck={false}
          value={host}
          onChange={(e) => setHost(e.target.value)}
        />
        <input
          className="h-12 rounded-xl border border-line bg-surface px-3.5 font-mono text-[15px] uppercase tracking-wider outline-none placeholder:normal-case placeholder:tracking-normal placeholder:text-ink-3 focus:border-line-strong"
          placeholder="Code"
          autoCapitalize="characters"
          autoCorrect="off"
          spellCheck={false}
          value={code}
          onChange={(e) => setCode(e.target.value)}
        />
        <button type="submit" className="mt-1 flex h-12 items-center justify-center gap-2 rounded-xl bg-surface-2 text-[16px] font-medium active:bg-pressed disabled:opacity-50" disabled={busy || !cleanHost(host) || !code.trim()}>
          {busy ? (
            <span className="flex items-center gap-2 text-ink-2">
              <Spinner size={18} /> Reaching your computer…
            </span>
          ) : (
            "Pair"
          )}
        </button>
      </form>
      {error && <div className="mt-4 text-[14px] leading-relaxed text-bad">{error}</div>}
    </ScrollArea>
  );
}

/** The camera, looking for a pairing QR code. `onCode` says whether it was one. */
function Scanner({ onCode, onCancel }: { onCode: (text: string) => boolean; onCancel: () => void }) {
  const video = useRef<HTMLVideoElement>(null);
  const [error, setError] = useState<string | null>(null);
  // The camera starts once; the latest callback is read when a code is seen.
  const handler = useRef(onCode);
  handler.current = onCode;
  useEffect(() => {
    let stream: MediaStream | null = null;
    let frame = 0;
    let stopped = false;
    // The decoder is loaded only for scanning (it's most of what pairing weighs).
    let decode: typeof import("jsqr").default | null = null;
    void import("jsqr").then((m) => (decode = m.default));
    const canvas = document.createElement("canvas");
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    const look = () => {
      if (stopped) return;
      const v = video.current;
      if (v && ctx && decode && v.readyState >= 2 && v.videoWidth) {
        // A smaller copy is plenty for a code filling part of the picture, and much faster.
        const scale = Math.min(1, 640 / v.videoWidth);
        canvas.width = Math.round(v.videoWidth * scale);
        canvas.height = Math.round(v.videoHeight * scale);
        ctx.drawImage(v, 0, 0, canvas.width, canvas.height);
        const found = decode(ctx.getImageData(0, 0, canvas.width, canvas.height).data, canvas.width, canvas.height, { inversionAttempts: "dontInvert" });
        if (found && handler.current(found.data)) return;
      }
      frame = requestAnimationFrame(look);
    };
    navigator.mediaDevices
      ?.getUserMedia({ video: { facingMode: "environment" }, audio: false })
      .then((s) => {
        stream = s;
        if (stopped) return s.getTracks().forEach((t) => t.stop());
        const v = video.current!;
        v.srcObject = s;
        void v.play();
        frame = requestAnimationFrame(look);
      })
      .catch(() => setError("Space can't use the camera. Allow it in Settings, or type the code below."));
    if (!navigator.mediaDevices) setError("This browser can't use the camera here. Type the code below.");
    return () => {
      stopped = true;
      cancelAnimationFrame(frame);
      stream?.getTracks().forEach((t) => t.stop());
    };
  }, []);
  return (
    <div className="mt-6">
      <div className="relative aspect-square overflow-hidden rounded-2xl bg-black">
        <video ref={video} className="h-full w-full object-cover" playsInline muted />
        <div className="pointer-events-none absolute inset-[18%] rounded-2xl border-2 border-white/70" />
      </div>
      {error && <div className="mt-3 text-[14px] text-bad">{error}</div>}
      <button className="mt-3 h-11 w-full rounded-xl bg-surface-2 text-[15px] active:bg-pressed" onClick={onCancel}>
        Cancel
      </button>
    </div>
  );
}

