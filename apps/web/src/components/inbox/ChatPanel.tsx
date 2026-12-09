import {
  Check,
  CircleMinus,
  CreditCard,
  Ellipsis,
  Image,
  Link,
  Mail,
  MapPin,
  MessageSquareText,
  Mic,
  Paperclip,
  Pencil,
  RefreshCw,
  Reply,
  RotateCw,
  Search,
  Send,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Sticker,
  Tag,
} from "lucide-react";
import { Fragment, useEffect, useState } from "react";
import { cn } from "@/lib/utils";
import type { ConversationDto, MessageDto } from "@/lib/api";
import { useMessages } from "@/lib/queries";
import { Avatar } from "./Avatar";
import { channelLabel, clockTime, dayLabel } from "@/lib/format";

const GROUP_GAP_MS = 5 * 60_000; // consecutive messages within 5 min from the same side form one group

/** Classification tags shown above the composer. Display only: tagging is outside the POC scope. */
const TAGS: [string, string][] = [
  ["KHÁCH MỚI", "bg-sky-200 text-sky-800"],
  ["KHÁCH TIỀM NĂNG", "bg-orange-500 text-white"],
  ["ĐÃ TẠO ĐƠN", "bg-emerald-200 text-emerald-800"],
  ["KHÁCH CHỐT ĐƠN", "bg-rose-200 text-rose-800"],
  ["HỎI GIÁ", "bg-amber-200 text-amber-800"],
  ["HẾT HÀNG", "bg-lime-200 text-lime-800"],
  ["BẢO HÀNH", "bg-violet-200 text-violet-800"],
  ["HOÀN CỌC", "bg-yellow-200 text-yellow-800"],
  ["KHÁCH ĐẶT HẸN", "bg-pink-200 text-pink-800"],
  ["KHÁCH SPAM", "bg-slate-300 text-slate-700"],
];

export function ChatPanel({ conversation }: { conversation: ConversationDto }) {
  const { q, messages } = useMessages(conversation.id);

  const [bottom, setBottom] = useState<HTMLDivElement | null>(null);
  const newestKey = messages.at(-1)?.messageKey;
  useEffect(() => {
    // Braces matter: newer browsers return a Promise from scrollIntoView, and an effect must not return one.
    bottom?.scrollIntoView({ block: "end" });
  }, [bottom, newestKey]);

  return (
    <section className="flex min-w-0 flex-1 flex-col bg-[#eceff1]">
      {/* Header */}
      <header className="flex h-[60px] shrink-0 items-center gap-3 border-b border-slate-200 bg-white px-3">
        <Avatar id={conversation.externalCustomerId} size={40} badge={false} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="truncate text-[15px] font-semibold">{conversation.externalCustomerId}</span>
            <RefreshCw className="size-3.5 text-[#3b6fcf]" />
            <Pencil className="size-3.5 text-[#3b6fcf]" />
          </div>
          <div className="truncate text-xs text-slate-500">{channelLabel(conversation.channelId)}</div>
          <div className="mt-0.5 flex gap-2 text-[#3b6fcf]">
            <Link className="size-3" />
          </div>
        </div>
        <div className="flex items-center gap-1 text-[#3b6fcf]">
          {[Search, RotateCw, CircleMinus, Sparkles, Mail, Reply, Ellipsis].map((Icon, i) => (
            <button key={i} disabled title="Ngoài phạm vi POC" className="rounded p-2 hover:bg-blue-50">
              <Icon className="size-5" />
            </button>
          ))}
        </div>
      </header>

      {/* Messages */}
      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-3">
        {q.hasNextPage && (
          <div className="mb-3 text-center">
            <button
              onClick={() => q.fetchNextPage()}
              disabled={q.isFetchingNextPage}
              className="rounded-full bg-white px-4 py-1.5 text-xs font-medium text-[#3b6fcf] shadow-sm hover:bg-blue-50 disabled:opacity-50"
            >
              {q.isFetchingNextPage ? "Đang tải…" : "Xem tin nhắn cũ hơn"}
            </button>
          </div>
        )}
        {q.isLoading && <p className="py-8 text-center text-xs text-slate-500">Đang tải tin nhắn…</p>}
        {q.error && <p className="py-8 text-center text-xs text-red-600">Lỗi: {(q.error as Error).message}</p>}

        {messages.map((m, i) => {
          const prev = messages[i - 1];
          const next = messages[i + 1];
          const newDay = !prev || new Date(prev.sentAt).toDateString() !== new Date(m.sentAt).toDateString();
          const firstOfGroup = newDay || !sameGroup(prev, m);
          const lastOfGroup = !next || !sameGroup(m, next);
          return (
            <Fragment key={m.messageKey}>
              {newDay && (
                <div className="my-3 flex justify-center">
                  <span className="rounded-full bg-slate-400/60 px-3 py-0.5 text-[11px] text-white">{dayLabel(m.sentAt)}</span>
                </div>
              )}
              <Bubble message={m} customerId={conversation.externalCustomerId} first={firstOfGroup} last={lastOfGroup} />
            </Fragment>
          );
        })}
        <div ref={setBottom} />
      </div>

      {/* Tag strip */}
      <div className="shrink-0 border-t border-slate-200 bg-white">
        <div className="flex items-center justify-end gap-3 px-3 py-1 text-slate-500">
          <span className="rounded border border-slate-300 px-1.5 text-[10px]">Alt + phím</span>
          <Tag className="size-3.5" />
          <Settings className="size-3.5" />
        </div>
        <div className="flex flex-wrap" title="Gắn thẻ: ngoài phạm vi POC">
          {TAGS.map(([name, color]) => (
            <span key={name} className={cn("cursor-not-allowed px-2 py-0.5 text-xs font-medium opacity-80", color)}>
              {name}
            </span>
          ))}
        </div>
      </div>

      {/* Composer: sending replies is outside the POC scope (inbound pipeline only). */}
      <div className="flex shrink-0 items-start gap-3 bg-white px-3 py-3">
        <span className="mt-0.5 flex size-7 items-center justify-center rounded-full bg-[#0068ff] text-[8px] font-bold text-white">OA</span>
        <div className="flex-1 text-sm leading-6 text-slate-400">
          <div>Trả lời từ {conversation.channelId}</div>
          <div>POC chỉ nhận tin: gửi trả lời chưa nằm trong phạm vi</div>
        </div>
        <button disabled className="mt-2 text-slate-300">
          <Send className="size-5" />
        </button>
      </div>
      <div className="flex h-11 shrink-0 items-center border-t border-slate-200 bg-slate-50 px-3 text-slate-500">
        <SlidersHorizontal className="size-4" />
        <div className="flex-1" />
        <div className="flex gap-4">
          {[MessageSquareText, Image, Paperclip, Sticker, CreditCard, MapPin, Mic].map((Icon, i) => (
            <button key={i} disabled title="Ngoài phạm vi POC">
              <Icon className="size-5" />
            </button>
          ))}
        </div>
      </div>
    </section>
  );
}

function sameGroup(a: MessageDto, b: MessageDto) {
  return a.direction === b.direction && Math.abs(new Date(b.sentAt).getTime() - new Date(a.sentAt).getTime()) < GROUP_GAP_MS;
}

function Bubble({ message: m, customerId, first, last }: { message: MessageDto; customerId: string; first: boolean; last: boolean }) {
  const inbound = m.direction === "inbound";
  const pending = m.state === "pending";
  return (
    <div className={cn("flex items-end gap-2", inbound ? "justify-start" : "justify-end", first ? "mt-3" : "mt-1")}>
      {inbound && <div className="w-8 shrink-0">{last && <Avatar id={customerId} size={32} badge={false} />}</div>}
      <div
        title={`${clockTime(m.sentAt)} · ${m.state} · trace ${m.traceId}`}
        className={cn(
          "max-w-[60%] rounded px-3 py-2 text-[15px] leading-snug shadow-sm",
          inbound ? "bg-white text-zinc-900" : "bg-[#1e88e5] text-white",
        )}
      >
        <p className="whitespace-pre-wrap break-words">{m.content}</p>
        {/* Mode C: a pending message (before the DB commit) looks like any other; only the check mark waits
            for the persisted version, which replaces it in place (same messageKey). */}
        {last && (
          <div className={cn("mt-1 flex items-center gap-1 text-[11px]", inbound ? "text-slate-400" : "text-blue-100")}>
            {clockTime(m.sentAt)}
            {!pending && <Check className="size-3" aria-label="Đã lưu" />}
          </div>
        )}
      </div>
      {!inbound && <div className="w-8 shrink-0" />}
    </div>
  );
}
