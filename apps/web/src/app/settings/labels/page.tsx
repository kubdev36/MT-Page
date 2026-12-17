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
import { TopNav } from "@/components/inbox/TopNav";
import { LabelSettings } from "@/components/settings/LabelSettings";
import { alertNewMessage } from "@/lib/alerts";
import { api } from "@/lib/api";
import { qk, useRealtime } from "@/lib/realtime";
import { cn } from "@/lib/utils";

const ACTIVE = "Nhãn hội thoại";
const MENU: [LucideIcon, string][] = [
  [UserCog, "Tài khoản cá nhân"],
  [MessageCircleMore, "Hội thoại"],
  [MessageSquareText, "Chia hội thoại"],
  [Tag, ACTIVE],
  [Mail, "Tin nhắn nhanh"],
  [Newspaper, "Bài viết"],
  [CalendarDays, "Danh sách pages"],
  [Users, "Nhân viên"],
  [MessageCircle, "Mua sắm trên Messenger"],
  [ArrowLeftRight, "Conversions API"],
  [Megaphone, "Liên kết tài khoản quảng cáo"],
  [Users, "Tiếp thị liên kết"],
  [History, "Lịch sử cài đặt"],
  [LogIn, "Lịch sử đăng nhập/đăng xuất"],
];

export default function LabelSettingsPage() {
  const { status, lastEventAt } = useRealtime(alertNewMessage);
  const unread = useQuery({ queryKey: qk.unreadCount, queryFn: api.unreadCount });
  return (
    <div className="flex h-screen flex-col text-zinc-900">
      <TopNav page="/settings/labels" unread={unread.data?.count ?? 0} status={status} lastEventAt={lastEventAt} />
      <div className="flex min-h-0 flex-1 bg-[#dfe2e7]">
        <nav className="w-[313px] shrink-0 overflow-y-auto py-3">
          {MENU.map(([Icon, name]) => (
            <div
              key={name}
              title={name === ACTIVE ? undefined : "Ngoài phạm vi POC"}
              className={cn(
                "flex h-[43px] items-center gap-3.5 rounded-r-full px-5 font-medium",
                name === ACTIVE ? "bg-[#c8d8ea] text-[#0d7bff]" : "cursor-not-allowed text-zinc-800",
              )}
            >
              <Icon className="size-[18px]" strokeWidth={1.75} />
              {name}
            </div>
          ))}
        </nav>
        <main className="min-w-0 flex-1 overflow-y-auto px-7 py-5">
          <h1 className="mb-3 text-lg font-semibold">Nhãn hội thoại</h1>
          <LabelSettings />
        </main>
      </div>
    </div>
  );
}
