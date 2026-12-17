import type { LabelInput } from "@/lib/api";
import { cn } from "@/lib/utils";

/** A label as the settings show it, larger than the LabelChip of the inbox. */
export function LabelBlock({ label, className }: { label: Pick<LabelInput, "name" | "background" | "color">; className?: string }) {
  return (
    <span
      style={{ backgroundColor: label.background, color: label.color }}
      className={cn("inline-flex h-8 min-w-[90px] max-w-md items-center justify-center rounded px-3.5 text-[13px] font-semibold", className)}
    >
      <span className="truncate">{label.name}</span>
    </span>
  );
}
