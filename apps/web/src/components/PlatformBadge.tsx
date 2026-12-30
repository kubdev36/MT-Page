import type { Platform } from "@/lib/pages";
import { cn } from "@/lib/utils";

const BADGE: Record<Platform, [string, string]> = {
  zalo_oa: ["Z", "bg-[#0068ff]"],
  zalo_personal: ["Z", "bg-sky-400"],
  facebook: ["f", "bg-[#1877f2]"],
};

/** The platform's letter in its color: in the column of platforms, and on a page's picture. */
export function PlatformBadge({ platform, className }: { platform: Platform; className?: string }) {
  const [letter, color] = BADGE[platform];
  return (
    <span className={cn("flex items-center justify-center rounded-full text-[10px] leading-none font-bold text-white", color, className)}>
      {letter}
    </span>
  );
}
