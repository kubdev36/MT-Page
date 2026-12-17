import { BellOff, Clock, Phone, Pin, Plus, Search } from "lucide-react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { cn } from "@/lib/utils";
import { api, type ConversationDto } from "@/lib/api";
import { useMessages } from "@/lib/queries";
import { fullTime } from "@/lib/format";

type TabKey = "customer" | "orders" | "assign" | "tech";
const TABS: [TabKey, string][] = [
  ["customer", "Khách hàng"],
  ["orders", "Đơn hàng"],
  ["assign", "Chia hội thoại"],
  ["tech", "Kỹ thuật"],
];

export function CustomerPanel({ conversation: c }: { conversation: ConversationDto }) {
  const [tab, setTab] = useState<TabKey>("customer");
  return (
    <aside className="flex w-[400px] shrink-0 flex-col overflow-y-auto border-l border-slate-200 bg-white">
      <div className="flex h-14 shrink-0 border-b border-slate-300 bg-slate-100 px-2">
        {TABS.map(([key, label]) => (
          <button
            key={key}
            onClick={() => setTab(key)}
            className={cn(
              "border-b-2 px-3 text-sm",
              tab === key ? "border-[#3b6fcf] font-medium text-zinc-900" : "border-transparent text-slate-500 hover:text-zinc-800",
            )}
          >
            {label}
          </button>
        ))}
      </div>
      {tab === "customer" && <CustomerTab c={c} />}
      {tab === "tech" && <TechTab c={c} />}
      {(tab === "orders" || tab === "assign") && <OutOfScope />}
    </aside>
  );
}

function CustomerTab({ c }: { c: ConversationDto }) {
  return (
    <>
      <div className="p-2">
        <div className="flex h-9 items-center gap-2 rounded border border-slate-200 bg-slate-50 px-3 text-sm text-slate-400">
          <Phone className="size-4" />
          <span className="flex-1">Số điện thoại</span>
          <Plus className="size-4 text-emerald-600" />
        </div>
      </div>
      <div className="grid grid-cols-4 border-b border-slate-200 py-3 text-center text-xs text-zinc-700">
        {[
          [Pin, "Ghim hội thoại"],
          [Clock, "Tạo lịch hẹn"],
          [Search, "Tìm tin nhắn"],
          [BellOff, "Tắt thông báo"],
        ].map(([Icon, label]) => {
          const I = Icon as typeof Pin;
          return (
            <button key={label as string} disabled title="Ngoài phạm vi POC" className="flex flex-col items-center gap-1.5">
              <I className="size-5" />
              {label as string}
            </button>
          );
        })}
      </div>
      <div className="border-b border-slate-200 p-2">
        <textarea
          disabled
          rows={3}
          placeholder="Nhập ghi chú (ngoài phạm vi POC)"
          className="w-full resize-none rounded border border-slate-200 p-2 text-sm placeholder:text-slate-400"
        />
      </div>

      <div className="flex border-b border-slate-200 px-2 text-sm">
        <span className="border-b-2 border-[#3b6fcf] px-3 py-2 font-medium">Đơn gần nhất</span>
        <span className="px-3 py-2 text-slate-500">Đơn nháp</span>
      </div>
      <div className="grid grid-cols-3 border-b border-slate-200 px-4 py-2 text-center text-sm font-medium">
        <span>Ngày</span>
        <span>Tổng thu</span>
        <span>Trạng thái</span>
      </div>
      <p className="px-4 py-3 text-center text-xs italic text-slate-400">Chưa có đơn (module Bán hàng ngoài POC)</p>

      <div className="border-t border-slate-200 px-3 py-2">
        <div className="mb-2 text-sm font-medium">Thông tin hội thoại</div>
        <Row label="Mã khách trên kênh" value={c.externalCustomerId} />
        <Row label="Mã hội thoại trên kênh" value={c.externalConversationId} />
        <Row label="Kênh" value={c.channelId} />
        <Row label="Tin gần nhất" value={fullTime(c.lastMessageAt)} />
        <Row label="Chưa đọc" value={String(c.unreadCount)} />
      </div>
      <LabelHistory c={c} />
    </>
  );
}

const SHORT_HISTORY = 5;

function LabelHistory({ c }: { c: ConversationDto }) {
  const [all, setAll] = useState(false);
  const { data, error } = useQuery({
    queryKey: ["label-events", c.id, c.labelsVersion],
    queryFn: () => api.labelEvents(c.id),
    enabled: c.id > 0 && c.labelsVersion > 0,
    placeholderData: keepPreviousData,
  });
  const items = data?.items ?? [];
  return (
    <div className="border-t border-slate-200 px-3 py-2">
      <div className="mb-2 text-sm font-medium">Lịch sử nhãn</div>
      {error && <p className="text-xs text-red-600">Chưa tải được lịch sử nhãn</p>}
      {!error && items.length === 0 && <p className="text-xs text-slate-400 italic">Chưa có thay đổi</p>}
      <ul className="space-y-1.5 text-xs">
        {(all ? items : items.slice(0, SHORT_HISTORY)).map((e) => (
          <li key={e.id} className="flex justify-between gap-3">
            <span className="min-w-0">
              {e.actor === "agent" ? "Nhân viên" : e.actor} {e.action === "added" ? "gắn" : "gỡ"}{" "}
              <span className={cn("font-semibold", e.action === "removed" && "text-slate-500 line-through")}>{e.labelName}</span>
            </span>
            <span className="shrink-0 text-slate-500">{fullTime(e.createdAt)}</span>
          </li>
        ))}
      </ul>
      {!all && items.length > SHORT_HISTORY && (
        <button onClick={() => setAll(true)} className="mt-1.5 text-xs font-medium text-[#3b6fcf] hover:underline">
          Xem thêm {items.length - SHORT_HISTORY} thay đổi
        </button>
      )}
    </div>
  );
}

function TechTab({ c }: { c: ConversationDto }) {
  const { messages } = useMessages(c.id);
  const newest = messages.at(-1); // sorted oldest -> newest
  const ms = (a?: string | null, b?: string | null) =>
    a && b ? `${new Date(b).getTime() - new Date(a).getTime()} ms` : "—";
  return (
    <div className="space-y-1 p-3">
      <p className="mb-2 text-xs text-slate-500">
        Dữ liệu thật của luồng xử lý cho tin mới nhất.
      </p>
      <Row label="Conversation id (DB)" value={c.id > 0 ? `#${c.id}` : "tạm (chưa ghi DB)"} />
      <Row label="Message id (DB)" value={newest?.id ? `#${newest.id}` : "—"} />
      <Row label="Mã tin trên kênh" value={newest?.externalMessageId ?? "—"} />
      <Row label="Trace id" value={newest?.traceId ?? "—"} mono />
      <Row label="Gửi lúc (sentAt)" value={fullTime(newest?.sentAt ?? null)} />
      <Row label="API nhận lúc" value={fullTime(newest?.receivedAt ?? null)} />
      <Row label="Lưu DB lúc" value={fullTime(newest?.persistedAt ?? null)} />
      <Row label="Nhận → lưu DB" value={ms(newest?.receivedAt, newest?.persistedAt)} />
      <Row label="Trạng thái" value={newest?.state ?? "—"} />
      <Row label="Tin đã tải" value={String(messages.length)} />
    </div>
  );
}

function Row({ label, value, mono }: { label: string; value: string; mono?: boolean }) {
  return (
    <div className="flex justify-between gap-3 py-0.5 text-xs">
      <span className="shrink-0 text-slate-500">{label}</span>
      <span className={mono ? "truncate font-mono text-[10px]" : "truncate text-right"} title={value}>
        {value}
      </span>
    </div>
  );
}

function OutOfScope() {
  return <p className="p-6 text-center text-xs italic text-slate-400">Chưa có trong phạm vi POC</p>;
}
