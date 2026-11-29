// A sheet from the bottom of the screen: a title and choices, dismissed by tapping outside it.

import { type ReactNode, useEffect } from "react";

export function Sheet({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  useEffect(() => {
    const key = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [onClose]);
  return (
    <div className="fixed inset-0 z-40 flex flex-col justify-end bg-black/50" onClick={onClose} role="dialog" aria-modal="true" aria-label={title}>
      <div className="safe-bottom-tight mx-auto w-full max-w-lg rounded-t-2xl border-t border-line bg-surface" onClick={(e) => e.stopPropagation()}>
        <div className="truncate px-4 pb-1 pt-4 text-[13px] text-ink-3">{title}</div>
        {children}
      </div>
    </div>
  );
}
