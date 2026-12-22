import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { cn } from "@/lib/utils";

/** Space kept between the panel and the edge of the window. */
const EDGE = 8;

/**
 * A button that opens a panel under it. A click elsewhere or Esc closes the panel.
 * The panel floats above the page (fixed, in a portal), so a table or card that hides what overflows it does not
 * cut it off; it opens upward when there is not room below, and stays inside the window. "right-0" in
 * panelClassName lines its right edge up with the button's, otherwise its left edge.
 */
export function Menu({
  button,
  title,
  className,
  panelClassName,
  block,
  children,
}: {
  button: React.ReactNode;
  /** The button takes the whole width it is given. */
  block?: boolean;
  title?: string;
  className?: string;
  panelClassName?: string;
  children: (close: () => void) => React.ReactNode;
}) {
  // Where the open panel goes: inside a modal dialog it must stay in the dialog, as the page under it is inert
  // and painted below. Null = closed.
  const [host, setHost] = useState<Element | null>(null);
  const open = host !== null;
  const box = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<{ top: number; left: number } | null>(null);
  const alignRight = /(^|\s)right-0(\s|$)/.test(panelClassName ?? "");
  const panelClasses = (panelClassName ?? "").replace(/(^|\s)(left|right)-0(?=\s|$)/g, " ");
  // Measured again at the next opening: until then it shows nowhere.
  const close = () => {
    setHost(null);
    setPlace(null);
  };
  const toggle = () => (open ? close() : setHost(box.current?.closest("dialog") ?? document.body));

  useEffect(() => {
    if (!open) return;
    const shut = () => {
      setHost(null);
      setPlace(null);
    };
    const onClick = (e: MouseEvent) => {
      const t = e.target as Node;
      if (!box.current?.contains(t) && !panel.current?.contains(t)) shut();
    };
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && shut();
    document.addEventListener("mousedown", onClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onClick);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  // Measured before paint, again when anything scrolls or the window changes size.
  useLayoutEffect(() => {
    if (!open) return;
    const measure = () => {
      const b = box.current?.getBoundingClientRect();
      const p = panel.current?.getBoundingClientRect();
      if (!b || !p) return;
      const below = window.innerHeight - b.bottom - EDGE;
      const above = b.top - EDGE;
      const top = p.height + 4 <= below || below >= above ? b.bottom + 4 : b.top - 4 - p.height;
      let left = alignRight ? b.right - p.width : b.left;
      left = Math.min(left, window.innerWidth - EDGE - p.width);
      setPlace({ top: Math.max(EDGE, top), left: Math.max(EDGE, left) });
    };
    measure();
    window.addEventListener("scroll", measure, true);
    window.addEventListener("resize", measure);
    return () => {
      window.removeEventListener("scroll", measure, true);
      window.removeEventListener("resize", measure);
    };
  }, [open, alignRight]);

  return (
    <div ref={box} className={cn("relative", block ? "block" : "inline-block")}>
      <button
        type="button"
        title={title}
        aria-expanded={open}
        onClick={toggle}
        className={className}
      >
        {button}
      </button>
      {host &&
        createPortal(
          <div
            ref={panel}
            style={{
              position: "fixed",
              top: place?.top ?? 0,
              left: place?.left ?? 0,
              maxHeight: `calc(100vh - ${2 * EDGE}px)`,
              // Hidden until measured, so it does not flash at the corner.
              visibility: place ? "visible" : "hidden",
            }}
            className={cn(
              "z-50 overflow-y-auto rounded-md border border-slate-200 bg-white py-1 text-left text-sm text-zinc-900 shadow-lg",
              panelClasses,
            )}
          >
            {children(close)}
          </div>,
          host,
        )}
    </div>
  );
}

export function MenuItem({
  danger,
  disabled,
  title,
  onClick,
  children,
}: {
  danger?: boolean;
  disabled?: boolean;
  title?: string;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      title={title}
      onClick={onClick}
      className={cn(
        "flex w-full items-center gap-2 px-3 py-2 whitespace-nowrap hover:bg-slate-100 disabled:cursor-not-allowed disabled:text-zinc-400 disabled:hover:bg-transparent",
        danger && "text-red-600",
      )}
    >
      {children}
    </button>
  );
}
