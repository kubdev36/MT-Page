import {
  Calendar,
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
} from "lucide-react";
import { cn } from "@/lib/utils";

export type QuickFilter = "all" | "unread";

/** Dark icon column. Refresh, "Tất cả" and "Chưa đọc" work; the rest are placeholders outside the POC scope. */
export function SideBar({
  filter,
  onFilter,
  onRefresh,
}: {
  filter: QuickFilter;
  onFilter: (f: QuickFilter) => void;
  onRefresh: () => void;
}) {
  const items = [
    { icon: RefreshCw, title: "Tải lại", onClick: onRefresh },
    { icon: Funnel, title: "Bộ lọc (ngoài POC)" },
    { icon: Mail, title: "Chưa đọc", onClick: () => onFilter(filter === "unread" ? "all" : "unread"), active: filter === "unread" },
    { icon: MessagesSquare, title: "Tất cả hội thoại", onClick: () => onFilter("all"), active: filter === "all" },
    { icon: Users, title: "Nhóm (ngoài POC)" },
    { icon: EyeOff, title: "Đã ẩn (ngoài POC)" },
    { icon: Megaphone, title: "Quảng cáo (ngoài POC)" },
    { icon: Phone, title: "Có SĐT (ngoài POC)" },
    { icon: Reply, title: "Chưa trả lời (ngoài POC)" },
    { icon: Calendar, title: "Lịch hẹn (ngoài POC)" },
    { icon: Tag, title: "Thẻ (ngoài POC)" },
    { icon: ShoppingCart, title: "Có đơn (ngoài POC)" },
    { icon: ListChecks, title: "Công việc (ngoài POC)" },
  ];
  return (
    <aside className="flex w-12 shrink-0 flex-col items-center gap-0.5 bg-[#3d4a5c] py-2 text-slate-300">
      {items.map(({ icon: Icon, title, onClick, active }) => (
        <button
          key={title}
          title={title}
          onClick={onClick}
          disabled={!onClick}
          className={cn(
            "flex size-10 items-center justify-center rounded-md",
            onClick ? "hover:bg-white/10 hover:text-white" : "opacity-50",
            active && "bg-white/15 text-white",
          )}
        >
          <Icon className="size-5" />
        </button>
      ))}
      <div className="flex-1" />
      {[Settings, Download].map((Icon, i) => (
        <button key={i} disabled title="Ngoài POC" className="flex size-10 items-center justify-center opacity-50">
          <Icon className="size-5" />
        </button>
      ))}
    </aside>
  );
}
