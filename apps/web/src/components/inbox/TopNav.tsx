import { Bell, ChevronDown, User, Wifi, WifiOff } from "lucide-react";
import { cn } from "@/lib/utils";
import type { WsStatus } from "@/lib/realtime";

const MENU = [
  { label: "Hội thoại", active: true },
  { label: "Tính năng", dropdown: true },
  { label: "Đơn hàng", dropdown: true },
  { label: "Khách hàng" },
  { label: "Cài đặt" },
  { label: "Báo cáo", dropdown: true },
];

/** Blue top bar: modules (only "Hội thoại" is in the POC), channel picker, realtime status. */
export function TopNav({
  unread,
  channels,
  channel,
  onChannel,
  status,
  lastEventAt,
}: {
  unread: number;
  channels: string[];
  channel: string;
  onChannel: (c: string) => void;
  status: WsStatus;
  lastEventAt: number | null;
}) {
  const ok = status === "open";
  return (
    <header className="flex h-[52px] shrink-0 items-center bg-[#3b6fcf] pr-3 text-white">
      <div className="flex h-full w-12 items-center justify-center bg-[#2f5db5] text-xl font-black">M</div>
      <nav className="ml-6 flex h-full items-center gap-1">
        {MENU.map((m) => (
          <button
            key={m.label}
            disabled={!m.active}
            title={m.active ? undefined : "Ngoài phạm vi POC"}
            className={cn(
              "relative flex h-9 items-center gap-1 rounded px-3 text-sm font-medium",
              m.active ? "bg-[#1f2d4d]" : "text-white/90",
            )}
          >
            {m.label}
            {m.dropdown && <ChevronDown className="size-3.5" />}
            {m.active && unread > 0 && (
              <span className="absolute -top-1.5 -right-2 flex h-[18px] min-w-[18px] items-center justify-center rounded-full bg-red-500 px-1 text-[10px] font-bold tabular-nums">
                {unread > 99 ? "99+" : unread}
              </span>
            )}
          </button>
        ))}
      </nav>
      <div className="flex-1" />

      <div
        title={lastEventAt ? `Sự kiện cuối ${new Date(lastEventAt).toLocaleTimeString("vi-VN")}` : undefined}
        className={cn(
          "mr-4 flex items-center gap-1.5 rounded-full px-2.5 py-1 text-xs",
          ok ? "bg-emerald-500/20 text-emerald-50" : "bg-red-500/80 text-white",
        )}
      >
        {ok ? <Wifi className="size-3.5" /> : <WifiOff className="size-3.5" />}
        {{ open: "Realtime", connecting: "Đang kết nối…", reconnecting: "Mất kết nối…" }[status]}
      </div>

      <div className="mr-3 flex items-center gap-2 text-sm font-semibold">
        <span className="flex size-8 items-center justify-center rounded-full bg-white text-[10px] font-bold text-[#3b6fcf]">
          OA
        </span>
        <select
          value={channel}
          onChange={(e) => onChannel(e.target.value)}
          className="cursor-pointer bg-transparent text-sm font-semibold outline-none [&>option]:text-zinc-900"
        >
          <option value="all">Tất cả kênh</option>
          {channels.map((c) => (
            <option key={c} value={c}>
              {c}
            </option>
          ))}
        </select>
      </div>
      <button disabled className="flex items-center gap-0.5 px-2 opacity-90">
        <User className="size-5" />
        <ChevronDown className="size-3.5" />
      </button>
      <button disabled className="px-2 opacity-90">
        <Bell className="size-5" />
      </button>
    </header>
  );
}
