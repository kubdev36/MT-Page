import { useEffect, useRef } from "react";
import { cn } from "@/lib/utils";

/**
 * A panel over the inbox, open as long as it is rendered: a native modal `<dialog>`, as settings' Dialog, so Tab
 * stays inside it, the inbox behind cannot be reached, Esc closes it and focus goes back to the button that opened
 * it. A click on the dark backdrop closes it too. `className`: the panel's own box (size, layout).
 */
export function ModalPanel({ label, className, onClose, children }: { label: string; className?: string; onClose: () => void; children: React.ReactNode }) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-label={label}
      // Esc
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
      // Only the backdrop: a click inside the panel has a target inside it.
      onClick={(e) => e.target === e.currentTarget && onClose()}
      className={cn("mx-auto mb-auto max-h-none max-w-none overflow-hidden bg-white p-0 shadow-2xl backdrop:bg-black/40 open:flex", className)}
    >
      {children}
    </dialog>
  );
}
