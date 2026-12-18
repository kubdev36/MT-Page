import { Bell, BellOff, ChevronDown, User } from "lucide-react";
import Link from "next/link";
import { setSound, useSound } from "@/lib/alerts";
import { cn } from "@/lib/utils";
import type { WsStatus } from "@/lib/realtime";

const MENU = [
  { label: "Hội thoại", href: "/" },
  { label: "Tính năng", dropdown: true },
  { label: "Đơn hàng", dropdown: true },
  { label: "Khách hàng" },
  { label: "Cài đặt", href: "/settings/labels" },
  { label: "Báo cáo", dropdown: true },
];

export function TopNav({
  page,
  unread,
  channels,
  channel,
  onChannel,
  status,
  lastEventAt,
}: {
  /** Any settings page: "/settings". */
  page: "/" | "/settings";
  unread: number;
  channels?: string[];
  channel?: string;
  /** Without it there is no choice of channel. */
  onChannel?: (c: string) => void;
  status: WsStatus;
  lastEventAt: number | null;
}) {
  const sound = useSound();
  return (
    <header className="flex h-[60px] z-10 shrink-0 items-center bg-white pr-3 text-slate-600 shadow-[0_1px_6px_rgba(15,23,42,0.18)]">
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img src="/img/logo.png" alt="Minh Tuấn Mobile" className="ml-3 h-[54px] w-auto shrink-0" />
      <nav className="ml-6 flex h-full items-center gap-1">
        {MENU.map((m) => {
          const active = m.href === page || (page === "/settings" && m.label === "Cài đặt");
          const className = cn(
            "flex h-full items-center gap-1 border-y-2 border-transparent px-3 text-sm font-medium whitespace-nowrap",
            active && "border-b-red-600 font-semibold text-red-600",
            m.href && !active && "hover:text-red-600",
          );
          return m.href ? (
            <Link key={m.label} href={m.href} className={className}>
              {m.label}
              {m.href === "/" && unread > 0 && (
                <span className="ml-1 flex h-[18px] min-w-[18px] items-center justify-center rounded-full bg-red-600 px-1 text-[10px] font-bold text-white tabular-nums">
                  {unread > 99 ? "99+" : unread}
                </span>
              )}
            </Link>
          ) : (
            <button key={m.label} disabled title="Ngoài phạm vi POC" className={className}>
              {m.label}
              {m.dropdown && <ChevronDown className="size-3.5" />}
            </button>
          );
        })}
      </nav>
      <div className="flex-1" />

      <div
        title={lastEventAt ? `Sự kiện cuối ${new Date(lastEventAt).toLocaleTimeString("vi-VN")}` : undefined}
        className={cn(
          "mr-4 flex items-center gap-1.5 text-xs whitespace-nowrap",
          status === "reconnecting" && "font-semibold text-red-600",
        )}
      >
        <span
          className={cn(
            "size-2 rounded-full",
            { open: "bg-emerald-500", connecting: "bg-amber-400", reconnecting: "bg-red-600" }[status],
          )}
        />
        {{ open: "Realtime", connecting: "Đang kết nối…", reconnecting: "Mất kết nối…" }[status]}
      </div>

      {onChannel && (
        <div className="mr-3 flex items-center gap-2 text-sm font-semibold">
          <span className="flex size-8 items-center justify-center rounded-full bg-slate-100 text-[10px] font-bold text-slate-600">
            OA
          </span>
          <select
            value={channel}
            onChange={(e) => onChannel(e.target.value)}
            className="cursor-pointer bg-transparent text-sm font-semibold outline-none"
          >
            <option value="all">Tất cả kênh</option>
            {channels?.map((c) => (
              <option key={c} value={c}>
                {c}
              </option>
            ))}
          </select>
        </div>
      )}
      <button disabled className="flex items-center gap-0.5 px-2 opacity-90">
        <User className="size-5" />
        <ChevronDown className="size-3.5" />
      </button>
      <button
        onClick={() => setSound(!sound)}
        title={sound ? "Đang bật âm báo tin mới. Bấm để tắt" : "Đã tắt âm báo tin mới. Bấm để bật"}
        className={cn("px-2 hover:text-[#3b6fcf]", !sound && "text-slate-400")}
      >
        {sound ? <Bell className="size-5" /> : <BellOff className="size-5" />}
      </button>
    </header>
  );
}
