import { X } from "lucide-react";
import { useEffect, useRef } from "react";
import { cn } from "@/lib/utils";

/** Open as long as it is rendered. */
export function Dialog({ title, wide, onClose, children }: { title: string; wide?: boolean; onClose: () => void; children: React.ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    // It would go to the close button.
    dialog?.querySelector<HTMLElement>("form input, form select")?.focus();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      // Esc
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      className={cn(
        "mx-auto mt-[10vh] mb-auto max-h-[85vh] max-w-[95vw] overflow-y-auto rounded-md bg-white p-0 text-sm text-zinc-900 shadow-2xl backdrop:bg-black/60",
        wide ? "w-[900px]" : "w-[520px]",
      )}
    >
      <div className="sticky top-0 z-10 flex items-center justify-between border-b border-slate-200 bg-slate-100 px-5 py-3">
        <h2 className="text-lg font-semibold">{title}</h2>
        <button type="button" onClick={onClose} title="Đóng" className="text-zinc-700 hover:text-black">
          <X className="size-5" />
        </button>
      </div>
      {children}
    </dialog>
  );
}
