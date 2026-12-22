import { X } from "lucide-react";
import { useEffect, useRef } from "react";
import { cn } from "@/lib/utils";

/** Open as long as it is rendered. `blue`: a blue title bar, as Vpage's forms in the inbox have. */
export function Dialog({
  title,
  wide,
  blue,
  width,
  onClose,
  children,
}: {
  title: string;
  wide?: boolean;
  blue?: boolean;
  /** A width class of its own, instead of the two above. */
  width?: string;
  onClose: () => void;
  children: React.ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    // It would go to the close button.
    dialog?.querySelector<HTMLElement>("form input:not(.sr-only), form select, form textarea")?.focus();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-label={title}
      // Esc
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      className={cn(
        "mx-auto mt-[10vh] mb-auto max-h-[85vh] max-w-[95vw] overflow-y-auto rounded-md bg-white p-0 text-sm text-zinc-900 shadow-2xl backdrop:bg-black/60",
        width ?? (wide ? "w-[900px]" : "w-[520px]"),
      )}
    >
      <div
        className={cn(
          "sticky top-0 z-10 flex items-center justify-between px-5",
          blue ? "py-2.5" : "py-3",
          blue ? "bg-[#3b6fcf] text-white" : "border-b border-slate-200 bg-slate-100",
        )}
      >
        <h2 className={cn(blue ? "text-base font-normal" : "text-lg font-semibold")}>{title}</h2>
        <button type="button" onClick={onClose} title="Đóng" className={blue ? "text-white/80 hover:text-white" : "text-zinc-700 hover:text-black"}>
          <X className="size-5" />
        </button>
      </div>
      {children}
    </dialog>
  );
}
