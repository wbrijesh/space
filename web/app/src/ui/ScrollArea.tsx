// Every part of the app that scrolls is a ScrollArea (scroll.test.ts holds to it). In a Home
// Screen app iOS gives a swipe that nothing of ours can take to the page under the app, and the
// whole app moves (up, when you pull down). So the page is locked (styles.css, viewport.ts) and
// an area's content is always at least a pixel taller than it: there's always something of ours
// to scroll, even when a list is shorter than the screen.
//
// Given `onRefresh`, pulling down from the top refreshes, as iOS's lists do. Home Screen apps
// don't get Safari's own pull to refresh, so it's drawn here: the list follows the finger with
// UIScrollView's rubber band, the spinner's spokes come in as you pull and brighten once letting
// go will refresh, and the list waits a spinner's height down until `onRefresh` is done (at
// least half a second, so it doesn't flash; at most eight, so it never sticks). It moves the
// elements directly, without rendering, so it keeps up with the finger.

import { type ReactNode, type RefObject, type UIEvent, useEffect, useRef } from "react";

/** Pulled this far (after the give), letting go refreshes. */
const ARM = 64;
/** Where the list waits while it refreshes. */
const HOLD = 52;
const MIN_SPIN = 500;
const MAX_SPIN = 8000;

export function ScrollArea({
  ref,
  className = "",
  contentClassName = "",
  onScroll,
  onRefresh,
  children,
}: {
  ref?: RefObject<HTMLDivElement | null>;
  className?: string;
  contentClassName?: string;
  onScroll?: (e: UIEvent<HTMLDivElement>) => void;
  onRefresh?: () => Promise<unknown>;
  children: ReactNode;
}) {
  const own = useRef<HTMLDivElement>(null);
  const area = ref ?? own;
  const content = useRef<HTMLDivElement>(null);
  const indicator = useRef<HTMLDivElement>(null);
  const refresh = useRef(onRefresh);
  refresh.current = onRefresh;
  const pulls = onRefresh !== undefined;

  useEffect(() => {
    const node = area.current;
    const body = content.current;
    const ind = indicator.current;
    if (!pulls || !node || !body || !ind) return;
    const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
    const ease = `${reduced ? 0.15 : 0.4}s cubic-bezier(0.2, 0.8, 0.2, 1)`;
    let state: "idle" | "maybe" | "pulling" | "refreshing" = "idle";
    let startX = 0;
    let startY = 0;
    let pulled = 0;
    let alive = true;
    const timers: number[] = [];

    // How far the list goes for the finger's `x`: UIScrollView's rubber band.
    const give = (x: number) => {
      const h = node.clientHeight || 600;
      return (1 - 1 / ((x * 0.55) / h + 1)) * h;
    };
    const place = (y: number, animate: boolean) => {
      body.style.transition = animate ? `transform ${ease}` : "none";
      body.style.transform = y > 0 ? `translateY(${y}px)` : "";
      ind.style.transition = animate ? `transform ${ease}, opacity ${ease}` : "none";
      // In the middle of the room the list leaves, until there's room for all of it.
      ind.style.transform = `translateY(${Math.min(0, (y - HOLD) / 2)}px)`;
    };
    const show = (progress: number) => {
      ind.style.opacity = "1";
      ind.style.setProperty("--p", String(Math.min(1, progress)));
      ind.dataset.armed = String(progress >= 1);
    };
    const settle = () => {
      place(0, true);
      ind.style.opacity = "0";
      timers.push(
        window.setTimeout(() => {
          ind.dataset.spinning = "false";
          ind.dataset.armed = "false";
          ind.style.setProperty("--p", "0");
        }, 400),
      );
    };

    const run = async () => {
      state = "refreshing";
      place(HOLD, true);
      ind.dataset.spinning = "true";
      const wait = (ms: number) => new Promise<void>((r) => timers.push(window.setTimeout(r, ms)));
      const done = Promise.resolve()
        .then(() => refresh.current?.())
        .catch(() => {});
      await Promise.race([Promise.all([done, wait(MIN_SPIN)]), wait(MAX_SPIN)]);
      if (!alive) return;
      state = "idle";
      settle();
    };

    const start = (e: TouchEvent) => {
      if (state === "refreshing") return;
      const t = e.touches[0];
      // At the top: a short list rests a pixel down (the pixel it always has to scroll).
      state = t && e.touches.length === 1 && node.scrollTop <= 1 ? "maybe" : "idle";
      startX = t?.clientX ?? 0;
      startY = t?.clientY ?? 0;
    };
    const move = (e: TouchEvent) => {
      if (state !== "maybe" && state !== "pulling") return;
      const t = e.touches[0];
      if (!t) return;
      const dx = t.clientX - startX;
      const dy = t.clientY - startY;
      // The first move decides: down from the top is a pull (and iOS mustn't scroll it); up or
      // sideways is iOS's own, for the rest of the touch.
      if (state === "maybe") {
        if (dy > 0 && dy >= Math.abs(dx) && e.cancelable) state = "pulling";
        else {
          state = "idle";
          return;
        }
      }
      e.preventDefault();
      pulled = give(Math.max(0, dy));
      place(pulled, false);
      show(pulled / ARM);
    };
    const end = () => {
      if (state === "maybe") state = "idle";
      if (state !== "pulling") return;
      if (pulled >= ARM) void run();
      else {
        state = "idle";
        settle();
      }
    };

    node.addEventListener("touchstart", start, { passive: true });
    node.addEventListener("touchmove", move, { passive: false });
    node.addEventListener("touchend", end);
    node.addEventListener("touchcancel", end);
    return () => {
      alive = false;
      timers.forEach((t) => clearTimeout(t));
      node.removeEventListener("touchstart", start);
      node.removeEventListener("touchmove", move);
      node.removeEventListener("touchend", end);
      node.removeEventListener("touchcancel", end);
      body.style.transform = "";
    };
  }, [pulls, area]);

  return (
    <div ref={area} onScroll={onScroll} className={`scroll-area ${className}`}>
      {pulls && (
        <div ref={indicator} className="pull" aria-hidden="true">
          <svg width={22} height={22} viewBox="0 0 24 24">
            {Array.from({ length: 8 }, (_, i) => (
              // Spokes come in clockwise from the top as you pull.
              <g key={i} style={{ opacity: `clamp(0, calc(var(--p) * 8 - ${i}), 1)` }}>
                <line
                  x1="12"
                  y1="2.5"
                  x2="12"
                  y2="7"
                  stroke="currentColor"
                  strokeWidth="2"
                  strokeLinecap="round"
                  opacity={0.25 + (0.75 * i) / 7}
                  transform={`rotate(${i * 45} 12 12)`}
                />
              </g>
            ))}
          </svg>
        </div>
      )}
      <div ref={content} className={`scroll-content ${contentClassName}`}>
        {children}
      </div>
    </div>
  );
}
