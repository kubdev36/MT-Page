import { type ReactNode, useEffect, useRef } from "react";
import { cn } from "@/lib/utils";

/** Floats above the composer's toolbar. The button that toggles it needs `data-panel-toggle`. `onClose` must be stable. */
export function ComposerPanel({ onClose, className, children }: { onClose: () => void; className?: string; children: ReactNode }) {
  const panel = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    const onDown = (e: PointerEvent) => {
      const target = e.target as Element;
      // The toolbar button closes it itself.
      if (!panel.current?.contains(target) && !target.closest("[data-panel-toggle]")) onClose();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onDown);
    };
  }, [onClose]);

  return (
    <div
      ref={panel}
      className={cn(
        "absolute right-3 bottom-14 z-20 w-96 max-w-[calc(100%-1.5rem)] overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xl",
        className,
      )}
    >
      {children}
    </div>
  );
}
