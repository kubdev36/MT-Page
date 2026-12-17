import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";

/** A button that opens a panel under it. A click elsewhere or Esc closes the panel. */
export function Menu({
  button,
  title,
  className,
  panelClassName,
  children,
}: {
  button: React.ReactNode;
  title?: string;
  className?: string;
  panelClassName?: string;
  children: (close: () => void) => React.ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const onClick = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onClick);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);
  return (
    <div ref={box} className="relative inline-block">
      <button type="button" title={title} aria-expanded={open} onClick={() => setOpen(!open)} className={className}>
        {button}
      </button>
      {open && (
        <div className={cn("absolute top-full z-20 mt-1 rounded-md border border-slate-200 bg-white py-1 text-left shadow-lg", panelClassName)}>
          {children(() => setOpen(false))}
        </div>
      )}
    </div>
  );
}

export function MenuItem({ danger, onClick, children }: { danger?: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      onClick={onClick}
      className={cn("flex w-full items-center gap-2 px-3 py-2 whitespace-nowrap hover:bg-slate-100", danger && "text-red-600")}
    >
      {children}
    </button>
  );
}
