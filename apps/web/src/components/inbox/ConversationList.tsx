import { ChevronDown, Inbox, Mail, Search, Settings } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import type { ConversationDto } from "@/lib/api";
import { Avatar } from "./Avatar";
import { relativeTime } from "@/lib/format";

export function ConversationList({
  items,
  isLoading,
  error,
  selected,
  onSelect,
  hasMore,
  loadingMore,
  onLoadMore,
}: {
  items: ConversationDto[];
  isLoading: boolean;
  error: Error | null;
  selected: number | null;
  onSelect: (c: ConversationDto) => void;
  hasMore: boolean;
  loadingMore: boolean;
  onLoadMore: () => void;
}) {
  const [q, setQ] = useState("");
  const now = useNow(30_000);
  const scrollRef = useRef<HTMLDivElement>(null);
  const sentinelRef = useRef<HTMLDivElement>(null);

  // Load the next page when the end of the list scrolls into view. Re-armed after each page, so a page
  // that does not fill the panel (or a filter hiding most rows) keeps loading until the list is full.
  useEffect(() => {
    const target = sentinelRef.current;
    if (!target || !hasMore || loadingMore) return;
    const io = new IntersectionObserver((entries) => entries[0]?.isIntersecting && onLoadMore(), {
      root: scrollRef.current,
      rootMargin: "200px",
    });
    io.observe(target);
    return () => io.disconnect();
  }, [hasMore, loadingMore, onLoadMore, items.length]);

  const visible = useMemo(() => {
    const needle = q.trim().toLowerCase();
    if (!needle) return items;
    return items.filter(
      (c) =>
        c.externalCustomerId.toLowerCase().includes(needle) || (c.lastMessagePreview ?? "").toLowerCase().includes(needle),
    );
  }, [items, q]);

  return (
    <aside className="flex w-[420px] shrink-0 flex-col border-r border-slate-200 bg-white">
      <div className="flex h-14 shrink-0 items-center gap-2 border-b border-slate-300 bg-slate-100 px-2">
        <label className="flex h-9 flex-1 items-center gap-1.5 rounded border border-slate-300 bg-white px-2 focus-within:border-[#3b6fcf]">
          <Search className="size-4 text-slate-500" />
          <ChevronDown className="size-3.5 text-slate-500" />
          <input
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder="Tìm mã khách, nội dung chat"
            className="ml-1 w-full bg-transparent text-sm outline-none placeholder:text-slate-400"
          />
        </label>
        <button disabled title="Ngoài POC" className="flex items-center text-slate-500">
          <Settings className="size-4" />
          <ChevronDown className="size-3" />
        </button>
      </div>

      <div ref={scrollRef} className="min-h-0 flex-1 overflow-y-auto">
        {isLoading && <Hint text="Đang tải hội thoại…" />}
        {error && <Hint text={`Lỗi: ${error.message}`} />}
        {!isLoading && !error && visible.length === 0 && <Hint text="Không có hội thoại nào" icon />}
        {visible.map((c) => {
          const unread = c.unreadCount > 0;
          const active = selected === c.id;
          return (
            <button
              key={c.id}
              onClick={() => onSelect(c)}
              className={cn(
                "flex w-full gap-3 border-b border-slate-200 border-l-4 py-3 pr-3 pl-2 text-left",
                active ? "border-l-[#3b6fcf] bg-[#dbeafe]" : unread ? "border-l-emerald-500 hover:bg-slate-50" : "border-l-transparent hover:bg-slate-50",
              )}
            >
              <Avatar id={c.externalCustomerId} size={46} />
              <div className="min-w-0 flex-1">
                <div className="flex items-start justify-between gap-2">
                  <span className={cn("truncate text-[15px]", unread ? "font-bold text-zinc-900" : "text-zinc-800")}>
                    {c.externalCustomerId}
                  </span>
                  <span className="shrink-0 pt-0.5 text-xs text-slate-500">{relativeTime(c.lastMessageAt, now)}</span>
                </div>
                <div className="mt-1 flex flex-wrap gap-1">
                  <Chip className="bg-[#2f5db5]">{c.channelId.toUpperCase()}</Chip>
                </div>
                <div className="mt-1.5 flex items-center justify-between gap-2">
                  <span className={cn("truncate text-sm", unread ? "font-semibold text-zinc-900" : "text-zinc-600")}>
                    {c.lastMessagePreview ?? "—"}
                  </span>
                  <span className="flex shrink-0 items-center gap-1.5">
                    {unread && (
                      <span className="flex h-5 min-w-5 items-center justify-center rounded-full bg-red-500 px-1.5 text-[10px] font-bold text-white tabular-nums">
                        {c.unreadCount > 99 ? "99+" : c.unreadCount}
                      </span>
                    )}
                    <Mail className={cn("size-4", unread ? "text-[#3b6fcf]" : "text-slate-400")} />
                  </span>
                </div>
              </div>
            </button>
          );
        })}
        {hasMore && (
          <div ref={sentinelRef}>
            <Hint text={loadingMore ? "Đang tải thêm…" : " "} />
          </div>
        )}
      </div>
    </aside>
  );
}

export function Chip({ className, children }: { className?: string; children: React.ReactNode }) {
  return (
    <span className={cn("rounded-sm px-1.5 py-px text-[11px] font-semibold uppercase leading-4 text-white", className)}>
      {children}
    </span>
  );
}

function useNow(everyMs: number) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(t);
  }, [everyMs]);
  return now;
}

function Hint({ text, icon }: { text: string; icon?: boolean }) {
  return (
    <div className="flex flex-col items-center gap-2 p-8 text-center text-xs text-slate-500">
      {icon && <Inbox className="size-8 opacity-40" />}
      {text}
    </div>
  );
}
