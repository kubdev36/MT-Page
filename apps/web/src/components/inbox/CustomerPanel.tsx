import { BellOff, Clock, Phone, Pin, Plus, Search } from "lucide-react";
import { useState } from "react";
import { cn } from "@/lib/utils";
import type { ConversationDto } from "@/lib/api";
import { AssignmentTab } from "./AssignmentTab";
import { Notes } from "./Notes";
import { SharedMedia } from "./SharedMedia";

type TabKey = "customer" | "orders" | "assign";
const TABS: [TabKey, string][] = [
  ["customer", "Khách hàng"],
  ["orders", "Đơn hàng"],
  ["assign", "Chia hội thoại"],
];

const ACTIONS = [
  [Pin, "Ghim hội thoại"],
  [Clock, "Tạo lịch hẹn"],
  [Search, "Tìm tin nhắn"],
  [BellOff, "Tắt thông báo"],
] as const;

const NOT_BUILT = "Ngoài phạm vi POC";

export function CustomerPanel({ conversation: c, onAssignee }: { conversation: ConversationDto; onAssignee?: (filter: string) => void }) {
  const [tab, setTab] = useState<TabKey>("customer");
  return (
    <aside className="flex w-[400px] shrink-0 flex-col overflow-y-auto border-l border-slate-200 bg-white">
      <div className="flex h-11 shrink-0 border-b border-slate-200 bg-slate-100">
        {TABS.map(([key, label]) => (
          <button key={key} onClick={() => setTab(key)} className={cn("hover:text-zinc-800", tabStyle(tab === key))}>
            {label}
          </button>
        ))}
      </div>
      {tab === "customer" ? (
        <CustomerTab conversation={c} />
      ) : tab === "assign" ? (
        <AssignmentTab conversation={c} onAssignee={onAssignee} />
      ) : (
        <p className="p-6 text-center text-xs text-slate-400 italic">Chưa có trong phạm vi POC</p>
      )}
    </aside>
  );
}

const tabStyle = (active: boolean) =>
  cn("flex items-center border-b-2 px-4 text-sm", active ? "border-[#1677ff] font-medium text-zinc-900" : "border-transparent text-slate-500");

/** Only the notes and the last section work; the others show where things will be. */
function CustomerTab({ conversation: c }: { conversation: ConversationDto }) {
  return (
    <>
      <div className="border-b border-slate-200 p-2.5" title={NOT_BUILT}>
        <div className="flex h-9 items-center overflow-hidden rounded border border-slate-300 bg-slate-100 text-sm text-slate-500">
          <span className="flex h-full w-10 items-center justify-center bg-slate-50">
            <Phone className="size-3.5" />
          </span>
          <span className="flex-1 px-3">Số điện thoại</span>
          <Plus className="mx-3 size-4 text-emerald-600" />
        </div>
      </div>
      <div className="grid grid-cols-4 border-b border-slate-200 py-3 text-center text-xs text-zinc-900">
        {ACTIONS.map(([Icon, label]) => (
          <button key={label} disabled title={NOT_BUILT} className="flex flex-col items-center gap-2.5">
            <Icon className="size-5" strokeWidth={1.75} />
            {label}
          </button>
        ))}
      </div>
      <Notes conversation={c} />

      <div className="flex h-11 shrink-0 border-b border-slate-200 bg-slate-100" title={NOT_BUILT}>
        <span className={tabStyle(true)}>Đơn gần nhất</span>
        <span className={tabStyle(false)}>Đơn nháp</span>
      </div>
      <div className="grid shrink-0 grid-cols-3 border-b border-slate-400 px-4 py-3 text-center text-sm font-medium">
        <span>Ngày</span>
        <span>Tổng thu</span>
        <span>Trạng thái</span>
      </div>

      <SharedMedia conversationId={c.id} />
    </>
  );
}
