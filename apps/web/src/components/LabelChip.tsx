import type { LabelInput } from "@/lib/api";
import { cn } from "@/lib/utils";

export function LabelChip({
  label,
  className,
}: {
  label: Pick<LabelInput, "name" | "background" | "color">;
  className?: string;
}) {
  return (
    <span
      style={{ backgroundColor: label.background, color: label.color }}
      className={cn("inline-flex max-w-48 items-center rounded-sm px-1.5 py-px text-[11px] leading-4 font-semibold", className)}
    >
      <span className="truncate">{label.name}</span>
    </span>
  );
}
