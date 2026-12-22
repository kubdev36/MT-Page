import {
  Calendar,
  CircleAlert,
  Download,
  EyeOff,
  Funnel,
  ListChecks,
  Mail,
  Megaphone,
  MessagesSquare,
  Phone,
  RefreshCw,
  Reply,
  Settings,
  ShoppingCart,
  Tag,
  Users,
  type LucideIcon,
} from "lucide-react";
import Link from "next/link";
import { useState } from "react";
import type { LabelFilter, LabelMatch } from "@/lib/labels";
import { cn } from "@/lib/utils";
import { AssigneeFilterPanel } from "./AssigneeFilterPanel";
import { LabelFilterPanel } from "./LabelFilterPanel";

export type QuickFilter = "all" | "unread" | "undelivered";

const LABEL_TITLE = "Lọc theo nhãn";

export function SideBar({
  filter,
  onFilter,
  onRefresh,
  undelivered,
  labelFilter,
  onLabelFilter,
  labelMatch,
  onLabelMatch,
  assignee,
  onAssignee,
  withPhone,
  onWithPhone,
  unreplied,
  onUnreplied,
  onAppointments,
}: {
  filter: QuickFilter;
  onFilter: (f: QuickFilter) => void;
  onRefresh: () => void;
  /** How many conversations have a reply that did not reach the customer. */
  undelivered: number;
  labelFilter: LabelFilter;
  onLabelFilter: (f: LabelFilter) => void;
  labelMatch: LabelMatch;
  onLabelMatch: (m: LabelMatch) => void;
  /** See AssigneeFilterPanel. */
  assignee: string;
  onAssignee: (f: string) => void;
  /** "Có SĐT": only those whose customer has a phone. Goes with the other filters. */
  withPhone: boolean;
  onWithPhone: (on: boolean) => void;
  /** "Chưa trả lời": only those whose last message is the customer's. Goes with the other filters. */
  unreplied: boolean;
  onUnreplied: (on: boolean) => void;
  /** Opens "Lịch hẹn". */
  onAppointments: () => void;
}) {
  const [choosing, setChoosing] = useState(false);
  const [choosingAssignee, setChoosingAssignee] = useState(false);
  const items: { icon: LucideIcon; title: string; onClick?: () => void; active?: boolean; count?: number }[] = [
    { icon: RefreshCw, title: "Tải lại", onClick: onRefresh },
    { icon: Funnel, title: "Bộ lọc (ngoài POC)" },
    { icon: Mail, title: "Chưa đọc", onClick: () => onFilter(filter === "unread" ? "all" : "unread"), active: filter === "unread" },
    {
      icon: CircleAlert,
      title: "Tin gửi lỗi hoặc chưa rõ đã gửi",
      onClick: () => onFilter(filter === "undelivered" ? "all" : "undelivered"),
      active: filter === "undelivered",
      count: undelivered,
    },
    { icon: MessagesSquare, title: "Tất cả hội thoại", onClick: () => onFilter("all"), active: filter === "all" },
    {
      icon: Users,
      title: "Tìm theo nhân viên được phân công",
      onClick: () => {
        setChoosing(false);
        setChoosingAssignee((open) => !open);
      },
      active: choosingAssignee || assignee !== "",
    },
    { icon: EyeOff, title: "Đã ẩn (ngoài POC)" },
    { icon: Megaphone, title: "Quảng cáo (ngoài POC)" },
    { icon: Phone, title: "Hội thoại có số điện thoại", onClick: () => onWithPhone(!withPhone), active: withPhone },
    { icon: Reply, title: "Chưa trả lời", onClick: () => onUnreplied(!unreplied), active: unreplied },
    { icon: Calendar, title: "Lịch hẹn", onClick: onAppointments },
    {
      icon: Tag,
      title: LABEL_TITLE,
      onClick: () => {
        setChoosingAssignee(false);
        setChoosing((open) => !open);
      },
      active: choosing || labelFilter !== null,
    },
    { icon: ShoppingCart, title: "Có đơn (ngoài POC)" },
    { icon: ListChecks, title: "Công việc (ngoài POC)" },
  ];
  return (
    <aside className="relative z-20 flex w-12 shrink-0 flex-col items-center gap-0.5 bg-[#3d4a5c] py-2 text-slate-300">
      {items.map(({ icon: Icon, title, onClick, active, count = 0 }) => (
        <button
          key={title}
          title={title}
          onClick={onClick}
          disabled={!onClick}
          className={cn(
            "relative flex size-10 items-center justify-center rounded-md",
            onClick ? "hover:bg-white/10 hover:text-white" : "opacity-50",
            active && "bg-white/15 text-white",
          )}
        >
          <Icon className="size-5" />
          {count > 0 && (
            <span className="absolute top-0.5 right-0 flex h-4 min-w-4 items-center justify-center rounded-full bg-red-600 px-1 text-[10px] font-bold text-white tabular-nums">
              {count > 99 ? "99+" : count}
            </span>
          )}
        </button>
      ))}
      {choosing && <LabelFilterPanel filter={labelFilter} onFilter={onLabelFilter} match={labelMatch} onMatch={onLabelMatch} onClose={() => setChoosing(false)} />}
      {choosingAssignee && <AssigneeFilterPanel filter={assignee} onFilter={onAssignee} onClose={() => setChoosingAssignee(false)} />}
      <div className="flex-1" />
      <Link href="/settings/labels" title="Cài đặt" className="flex size-10 items-center justify-center rounded-md hover:bg-white/10 hover:text-white">
        <Settings className="size-5" />
      </Link>
      <button disabled title="Ngoài POC" className="flex size-10 items-center justify-center opacity-50">
        <Download className="size-5" />
      </button>
    </aside>
  );
}
