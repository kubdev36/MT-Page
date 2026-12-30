"use client";

import { useQuery } from "@tanstack/react-query";
import {
  ArrowLeftRight,
  CalendarDays,
  History,
  LogIn,
  type LucideIcon,
  Mail,
  Megaphone,
  MessageCircle,
  MessageCircleMore,
  MessageSquareText,
  Newspaper,
  Tag,
  UserCog,
  Users,
} from "lucide-react";
import Link from "next/link";
import { TopNav } from "@/components/inbox/TopNav";
import { alertNewMessage } from "@/lib/alerts";
import { api } from "@/lib/api";
import { useCan } from "@/lib/me";
import { qk, useRealtime } from "@/lib/realtime";
import { cn } from "@/lib/utils";

/** The right (Phân quyền) needed to change what a page shows. */
const PAGE_RIGHTS: Record<string, string> = {
  "/settings/labels": "settings.labels",
  "/settings/quick-messages": "settings.quick",
};

/** Those with an address work; the others are out of the POC. */
const MENU: [LucideIcon, string, string?][] = [
  [UserCog, "Tài khoản cá nhân"],
  [MessageCircleMore, "Hội thoại"],
  [MessageSquareText, "Chia hội thoại", "/settings/assignment"],
  [Tag, "Nhãn hội thoại", "/settings/labels"],
  [Mail, "Tin nhắn nhanh", "/settings/quick-messages"],
  [Newspaper, "Bài viết"],
  [CalendarDays, "Danh sách pages", "/settings/pages"],
  [Users, "Nhân viên", "/settings/staff"],
  [MessageCircle, "Mua sắm trên Messenger"],
  [ArrowLeftRight, "Conversions API"],
  [Megaphone, "Liên kết tài khoản quảng cáo"],
  [Users, "Tiếp thị liên kết"],
  [History, "Lịch sử cài đặt"],
  [LogIn, "Lịch sử đăng nhập/đăng xuất", "/settings/login-history"],
];

/** `actions`: buttons on the right of the title, as Vpage puts them. */
export function SettingsShell({
  page,
  title,
  actions,
  children,
}: {
  page: string;
  title: string;
  actions?: React.ReactNode;
  children: React.ReactNode;
}) {
  const { status } = useRealtime(alertNewMessage);
  const unread = useQuery({ queryKey: qk.unreadCount, queryFn: api.unreadCount });
  const canChange = useCan(PAGE_RIGHTS[page] ?? "");
  const readOnly = page in PAGE_RIGHTS && !canChange;
  return (
    <div className="flex h-screen flex-col text-zinc-900">
      <TopNav page="/settings" unread={unread.data?.count ?? 0} status={status} />
      <div className="flex min-h-0 flex-1 bg-[#dfe2e7]">
        <nav className="w-[313px] shrink-0 overflow-y-auto py-3">
          {MENU.map(([Icon, name, href]) => {
            const className = cn(
              "flex h-[43px] items-center gap-3.5 rounded-r-full px-5 font-medium",
              href === page ? "bg-[#c8d8ea] text-[#0d7bff]" : href ? "text-zinc-800 hover:bg-[#d3dbe5]" : "cursor-not-allowed text-zinc-800",
            );
            const content = (
              <>
                <Icon className="size-[18px]" strokeWidth={1.75} />
                {name}
              </>
            );
            return href ? (
              <Link key={name} href={href} className={className}>
                {content}
              </Link>
            ) : (
              <div key={name} title="Ngoài phạm vi POC" className={className}>
                {content}
              </div>
            );
          })}
        </nav>
        <main className="min-w-0 flex-1 overflow-y-auto px-7 py-5">
          <div className="mb-3 flex min-h-10 flex-wrap items-center gap-3">
            <h1 className="text-lg font-semibold">{title}</h1>
            {actions && <div className="ml-auto flex flex-wrap items-center gap-3">{actions}</div>}
          </div>
          {readOnly && (
            <p className="mb-3 rounded-md bg-amber-50 px-4 py-2.5 text-amber-800">
              Nhóm quyền của bạn chỉ được xem mục này: thay đổi sẽ không được lưu.
            </p>
          )}
          {children}
        </main>
      </div>
    </div>
  );
}
