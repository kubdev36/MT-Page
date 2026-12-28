import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Bell, BellOff, ChevronDown, LayoutGrid, LogOut, User } from "lucide-react";
import Link from "next/link";
import { Menu, MenuItem } from "@/components/settings/Menu";
import { setSound, useSound } from "@/lib/alerts";
import { useAssignmentMe } from "@/lib/assignment";
import { api, toLogin } from "@/lib/api";
import { useMe } from "@/lib/me";
import { choosePagesUrl, pageName } from "@/lib/pages";
import { cn } from "@/lib/utils";
import { qk, useLastEventAt, type WsStatus } from "@/lib/realtime";
import { ReportsMenu } from "./ReportsMenu";

const MENU = [
  { label: "Hội thoại", href: "/" },
  { label: "Tính năng", dropdown: true },
  { label: "Đơn hàng", dropdown: true },
  { label: "Khách hàng" },
  { label: "Cài đặt", href: "/settings/labels" },
  { label: "Báo cáo", reports: true },
];

export function TopNav({
  page,
  unread,
  channels,
  channel,
  onChannel,
  status,
}: {
  /** Any settings page: "/settings"; any report: "/reports". */
  page: "/" | "/settings" | "/reports";
  unread: number;
  channels?: string[];
  channel?: string;
  /** Without it there is no choice of channel. */
  onChannel?: (c: string) => void;
  status: WsStatus;
}) {
  const sound = useSound();
  return (
    <header className="flex h-[60px] z-10 shrink-0 items-center bg-white pr-3 text-slate-600 shadow-[0_1px_6px_rgba(15,23,42,0.18)]">
      {/* eslint-disable-next-line @next/next/no-img-element */}
      <img
        src="/img/logo.png"
        alt="Minh Tuấn Mobile"
        className="ml-3 h-[54px] w-auto shrink-0"
      />
      <nav className="ml-6 flex h-full items-center gap-1">
        {MENU.map((m) => {
          const active =
            m.href === page || (page === "/settings" && m.label === "Cài đặt") || (page === "/reports" && m.label === "Báo cáo");
          const className = cn(
            "flex h-full items-center gap-1 border-y-2 border-transparent px-3 text-sm font-medium whitespace-nowrap",
            active && "border-b-red-600 font-semibold text-red-600",
            (m.href || m.reports) && !active && "hover:text-red-600",
          );
          if (m.reports) return <ReportsMenu key={m.label} className={className} />;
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
            <button
              key={m.label}
              disabled
              title="Ngoài phạm vi POC"
              className={className}
            >
              {m.label}
              {m.dropdown && <ChevronDown className="size-3.5" />}
            </button>
          );
        })}
      </nav>
      <div className="flex-1" />

      <RealtimeBadge status={status} />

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
                {pageName(c)}
              </option>
            ))}
          </select>
        </div>
      )}
      <ReceiveButton />
      <AccountMenu />
      <button
        onClick={() => setSound(!sound)}
        title={
          sound
            ? "Đang bật âm báo tin mới. Bấm để tắt"
            : "Đã tắt âm báo tin mới. Bấm để bật"
        }
        className={cn("px-2 hover:text-[#3b6fcf]", !sound && "text-slate-400")}
      >
        {sound ? <Bell className="size-5" /> : <BellOff className="size-5" />}
      </button>
    </header>
  );
}

/** "Bắt đầu nhận hội thoại" / "Ngừng nhận hội thoại", when Cài đặt > Chia hội thoại lets staff choose. */
function ReceiveButton() {
  const qc = useQueryClient();
  const me = useAssignmentMe();
  const change = useMutation({
    mutationFn: api.setReceiving,
    onSettled: () => qc.invalidateQueries({ queryKey: qk.assignmentMe }),
  });
  if (!me?.selfStatus) return null;
  const on = change.isPending ? !!change.variables : me.receiving;
  return (
    <button
      onClick={() => change.mutate(!on)}
      disabled={change.isPending}
      title={
        on
          ? "Bạn đang được chia hội thoại mới. Bấm để ngừng nhận: hội thoại đã có vẫn trả lời được."
          : "Bạn đang không nhận hội thoại mới. Bấm để bắt đầu nhận."
      }
      className={cn(
        "mr-3 flex h-8 items-center gap-1.5 rounded-full border px-3 text-xs font-semibold whitespace-nowrap",
        on ? "border-emerald-200 bg-emerald-50 text-emerald-700 hover:bg-emerald-100" : "border-amber-200 bg-amber-50 text-amber-700 hover:bg-amber-100",
      )}
    >
      <span className={cn("size-2 rounded-full", on ? "bg-emerald-500" : "bg-amber-400")} />
      {on ? "Ngừng nhận hội thoại" : "Bắt đầu nhận hội thoại"}
    </button>
  );
}

function AccountMenu() {
  const me = useMe();
  const signOut = async () => {
    // Signed out already, or the server cannot be reached: the login page either way.
    await api.logout().catch(() => {});
    toLogin();
  };
  return (
    <Menu
      title={me ? `${me.displayName} (${me.username})` : "Tài khoản"}
      className="flex items-center gap-1 px-2 hover:text-[#3b6fcf]"
      panelClassName="right-0 min-w-52"
      button={
        <>
          <User className="size-5" />
          <ChevronDown className="size-3.5" />
        </>
      }
    >
      {() => (
        <>
          <div className="border-b border-slate-200 px-3 pt-1 pb-2">
            <div className="font-medium">{me?.displayName ?? "…"}</div>
            <div className="text-xs text-slate-500">{me?.username}</div>
          </div>
          <MenuItem onClick={() => window.location.assign(choosePagesUrl(window.location.pathname + window.location.search))}>
            <LayoutGrid className="size-4" />
            Chọn lại page
          </MenuItem>
          <MenuItem onClick={signOut}>
            <LogOut className="size-4" />
            Đăng xuất
          </MenuItem>
        </>
      )}
    </Menu>
  );
}

/** Only this redraws on every event (its tooltip says when the last one came), not the page around it. */
function RealtimeBadge({ status }: { status: WsStatus }) {
  const lastEventAt = useLastEventAt();
  return (
    <div
      title={lastEventAt ? `Sự kiện cuối ${new Date(lastEventAt).toLocaleTimeString("vi-VN")}` : undefined}
      className={cn("mr-4 flex items-center gap-1.5 text-xs whitespace-nowrap", status === "reconnecting" && "font-semibold text-red-600")}
    >
      <span
        className={cn(
          "size-2 rounded-full",
          {
            open: "bg-emerald-500",
            connecting: "bg-amber-400",
            reconnecting: "bg-red-600",
          }[status],
        )}
      />
      {
        {
          open: "Realtime",
          connecting: "Đang kết nối…",
          reconnecting: "Mất kết nối…",
        }[status]
      }
    </div>
  );
}
