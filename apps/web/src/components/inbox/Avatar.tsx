import type { Platform } from "@/lib/pages";
import { cn } from "@/lib/utils";
import { avatarColor, initials } from "@/lib/format";

/** The platform of the conversation, at the avatar's corner: the same colours as "Chọn các pages cần quản lý". */
const BADGE: Record<Platform, { text: string; title: string; className: string }> = {
  zalo_oa: { text: "OA", title: "Zalo OA", className: "bg-[#0068ff] text-[7px]" },
  zalo_personal: { text: "Zalo", title: "Zalo cá nhân", className: "bg-sky-400 text-[6px]" },
  facebook: { text: "f", title: "Messenger (page Facebook)", className: "bg-[#1877f2] text-[12px]" },
};

/** `platform`: the badge of the conversation's page; none while the page is not known, or where it would repeat. */
export function Avatar({ id, size = 40, platform = null }: { id: string; size?: number; platform?: Platform | null }) {
  const badge = platform ? BADGE[platform] : null;
  return (
    <div className="relative shrink-0" style={{ width: size, height: size }}>
      <div
        className={cn("flex size-full items-center justify-center rounded-full font-semibold text-white", avatarColor(id))}
        style={{ fontSize: size * 0.36 }}
      >
        {initials(id)}
      </div>
      {badge && (
        <span
          title={badge.title}
          className={cn(
            "absolute -top-1 -left-1 flex size-[18px] items-center justify-center rounded-md border border-white font-bold leading-none text-white",
            badge.className,
          )}
        >
          {badge.text}
        </span>
      )}
    </div>
  );
}
