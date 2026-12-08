import { cn } from "@/lib/utils";
import { avatarColor, initials } from "@/lib/format";

/** Customer avatar; optional channel badge in the top-left corner (Zalo OA style). */
export function Avatar({ id, size = 40, badge = true }: { id: string; size?: number; badge?: boolean }) {
  return (
    <div className="relative shrink-0" style={{ width: size, height: size }}>
      <div
        className={cn("flex size-full items-center justify-center rounded-full font-semibold text-white", avatarColor(id))}
        style={{ fontSize: size * 0.36 }}
      >
        {initials(id)}
      </div>
      {badge && (
        <span className="absolute -top-1 -left-1 flex size-[18px] items-center justify-center rounded-md border border-white bg-[#0068ff] text-[7px] font-bold leading-none text-white">
          OA
        </span>
      )}
    </div>
  );
}
