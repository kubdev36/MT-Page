import { Bell, BellOff, Clock, Pin, PinOff, Search } from "lucide-react";
import { useState } from "react";
import { cn } from "@/lib/utils";
import type { ConversationDto } from "@/lib/api";
import { useMark, useMarks } from "@/lib/marks";
import { AppointmentDialog } from "./Appointments";
import { AssignmentTab } from "./AssignmentTab";
import { CustomerDetails } from "./CustomerDetails";
import { MessageSearch } from "./MessageSearch";
import { Notes } from "./Notes";
import { SharedMedia } from "./SharedMedia";

type TabKey = "customer" | "orders" | "assign";
const TABS: [TabKey, string][] = [
  ["customer", "Khách hàng"],
  ["orders", "Đơn hàng"],
  ["assign", "Chia hội thoại"],
];

const NOT_BUILT = "Ngoài phạm vi POC";

export function CustomerPanel({
  conversation: c,
  onAssignee,
  onGoTo,
}: {
  conversation: ConversationDto;
  onAssignee?: (filter: string) => void;
  /** Show this message in the chat. */
  onGoTo?: (messageKey: string) => void;
}) {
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
        <CustomerTab conversation={c} onGoTo={onGoTo} />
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

/** The customer's details, the notes and the last section work; the others show where things will be. */
function CustomerTab({ conversation: c, onGoTo }: { conversation: ConversationDto; onGoTo?: (messageKey: string) => void }) {
  const marks = useMarks();
  const [error, setError] = useState<string | null>(null);
  const [searching, setSearching] = useState(false);
  const [adding, setAdding] = useState(false);
  const mark = useMark(c, setError);
  const pinned = marks.pinnedIds.has(c.id);
  const muted = marks.muted.has(c.id);
  // A conversation still on its way to the database (id < 0) cannot be marked yet.
  const stored = c.id > 0;
  const actions = [
    { Icon: pinned ? PinOff : Pin, label: pinned ? "Bỏ ghim" : "Ghim hội thoại", on: pinned, run: () => mark.pin(!pinned) },
    { Icon: Clock, label: "Tạo lịch hẹn", on: adding, run: () => setAdding(true) },
    { Icon: Search, label: "Tìm tin nhắn", on: searching, run: () => setSearching((v) => !v) },
    { Icon: muted ? Bell : BellOff, label: muted ? "Bật thông báo" : "Tắt thông báo", on: muted, run: () => mark.mute(!muted) },
  ];
  return (
    <>
      {/* Keyed: a half-typed form does not move to another conversation. */}
      <CustomerDetails key={c.id} conversation={c} />
      <div className="grid grid-cols-4 border-b border-slate-200 py-3 text-center text-xs text-zinc-900">
        {actions.map(({ Icon, label, on, run }) => (
          <button
            key={label}
            disabled={!stored}
            aria-pressed={on}
            onClick={() => {
              setError(null);
              run();
            }}
            className={cn("flex flex-col items-center gap-2.5 disabled:text-slate-400", on && "text-[#1677ff]", stored && "hover:text-[#1677ff]")}
          >
            <Icon className="size-5" strokeWidth={1.75} />
            {label}
          </button>
        ))}
      </div>
      {error && (
        <p role="alert" className="border-b border-slate-200 bg-red-50 px-4 py-2 text-xs text-red-600">
          {error}
        </p>
      )}
      {searching && (
        <MessageSearch conversationId={c.id} onGoTo={(key) => onGoTo?.(key)} onClose={() => setSearching(false)} />
      )}
      {adding && <AppointmentDialog conversation={c} onClose={() => setAdding(false)} />}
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
