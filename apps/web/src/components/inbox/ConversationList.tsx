import { useQuery } from "@tanstack/react-query";
import { ChevronDown, CircleAlert, Inbox, Mail, Search, Settings, X } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import { api, type ConversationDto, convKey, type SearchHit } from "@/lib/api";
import { useDrafts } from "@/lib/drafts";
import { excerpt, fold } from "@/lib/search";
import { type LabelFilter, useLabels, withLabels } from "@/lib/labels";
import { LabelChip } from "../LabelChip";
import { Avatar } from "./Avatar";
import { relativeTime } from "@/lib/format";

/** Shorter texts only look at customers: they are in nearly every message. Same as the backend. */
const MIN_MESSAGE_CHARS = 3;

export function ConversationList({
  items,
  loaded,
  accepts,
  undelivered,
  labelFilter,
  onLabelFilter,
  isLoading,
  error,
  selected,
  onSelect,
  hasMore,
  loadingMore,
  onLoadMore,
}: {
  items: ConversationDto[];
  /** Every conversation kept up to date by realtime events: newer than a search result. */
  loaded: ConversationDto[];
  /** The channel and the quick filter, for search results. */
  accepts: (c: ConversationDto) => boolean;
  /** convKeys of the conversations with a reply that did not reach the customer. */
  undelivered: ReadonlySet<string>;
  labelFilter: LabelFilter;
  onLabelFilter: (f: LabelFilter) => void;
  isLoading: boolean;
  error: Error | null;
  selected: string | null;
  onSelect: (c: ConversationDto, messageKey?: string) => void;
  hasMore: boolean;
  loadingMore: boolean;
  onLoadMore: () => void;
}) {
  const [q, setQ] = useState("");
  const drafts = useDrafts();
  const labels = useLabels();
  const text = q.trim();
  const searched = useDebounced(text, 250);
  const search = useQuery({
    queryKey: ["search", searched],
    queryFn: ({ signal }) => api.search(searched, signal),
    enabled: searched !== "",
    retry: false,
  });
  const now = useNow(30_000);
  const scrollRef = useRef<HTMLDivElement>(null);
  const sentinelRef = useRef<HTMLDivElement>(null);

  // Load the next page when the end of the list scrolls into view. Re-armed after each page, so a page
  // that does not fill the panel (or a filter hiding most rows) keeps loading until the list is full.
  useEffect(() => {
    const target = sentinelRef.current;
    if (!target || !hasMore || loadingMore || text) return;
    const io = new IntersectionObserver((entries) => entries[0]?.isIntersecting && onLoadMore(), {
      root: scrollRef.current,
      rootMargin: "200px",
    });
    io.observe(target);
    return () => io.disconnect();
  }, [hasMore, loadingMore, onLoadMore, items.length, text]);

  // What is loaded answers at once and knows messages not stored yet; the server knows all the others.
  const visible: { conversation: ConversationDto; message?: SearchHit["message"] }[] = useMemo(() => {
    if (!text) return items.map((conversation) => ({ conversation }));
    const needle = fold(text.replace(/\s+/g, " "));
    const has = (s: string | null) => fold(s ?? "").includes(needle);
    const hits = (searched === text && search.data?.items) || [];
    const current = new Map(loaded.map((c) => [convKey(c), c]));
    const found = new Set(hits.map((h) => convKey(h.conversation)));
    return [
      ...items.filter((c) => !found.has(convKey(c)) && (has(c.externalCustomerId) || has(c.lastMessagePreview))).map((conversation) => ({ conversation })),
      ...hits.map((h) => ({ ...h, conversation: withLabels(labels.states, current.get(convKey(h.conversation)) ?? h.conversation) })).filter((h) => accepts(h.conversation)),
    ];
  }, [items, loaded, accepts, text, searched, search.data, labels.states]);
  const searching = text !== "" && (searched !== text || search.isFetching);

  return (
    <aside className="flex w-[420px] shrink-0 flex-col border-r border-slate-200 bg-white">
      <div className="flex h-14 shrink-0 items-center gap-2 border-b border-slate-300 bg-slate-100 px-2">
        <label className="flex h-9 flex-1 items-center gap-1.5 rounded border border-slate-300 bg-white px-2 focus-within:border-[#3b6fcf]">
          <Search className="size-4 text-slate-500" />
          <ChevronDown className="size-3.5 text-slate-500" />
          <input
            value={q}
            onChange={(e) => setQ(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setQ("")}
            maxLength={100}
            placeholder="Tìm khách, nội dung chat"
            className="ml-1 w-full bg-transparent text-sm outline-none placeholder:text-slate-400"
          />
          {q && (
            <button onClick={() => setQ("")} title="Xóa tìm kiếm (Esc)" className="shrink-0 text-slate-500 hover:text-slate-800">
              <X className="size-4" />
            </button>
          )}
        </label>
        <button disabled title="Ngoài POC" className="flex items-center text-slate-500">
          <Settings className="size-4" />
          <ChevronDown className="size-3" />
        </button>
      </div>

      {labelFilter !== null && (
        <div className="flex shrink-0 flex-wrap items-center gap-1 border-b border-slate-200 bg-blue-50 px-3 py-2 text-xs text-slate-600">
          <span className="mr-1">Đang lọc:</span>
          {labelFilter === "none" ? (
            <span className="font-semibold">Chưa gắn nhãn</span>
          ) : (
            labels.named(labelFilter).map((l) => <LabelChip key={l.id} label={l} />)
          )}
          <button onClick={() => onLabelFilter(null)} className="ml-auto flex items-center gap-0.5 font-medium text-[#3b6fcf] hover:underline">
            <X className="size-3.5" />
            Bỏ lọc
          </button>
        </div>
      )}

      <div ref={scrollRef} className="min-h-0 flex-1 overflow-y-auto">
        {isLoading && <Hint text="Đang tải hội thoại…" />}
        {error && <Hint text={`Lỗi: ${error.message}`} />}
        {text && !searching && search.error && <Hint text="Chưa tìm được trong tin cũ. Hãy gõ cụ thể hơn hoặc thử lại." />}
        {text && [...text].length < MIN_MESSAGE_CHARS && (
          <p className="px-3 py-2 text-xs text-slate-500">Gõ từ {MIN_MESSAGE_CHARS} ký tự để tìm cả trong nội dung tin.</p>
        )}
        {!isLoading && !error && visible.length === 0 && !searching && !(text && search.error) && (
          <Hint text={text ? "Không tìm thấy" : "Không có hội thoại nào"} icon />
        )}
        {visible.map(({ conversation: c, message }) => {
          const key = convKey(c);
          const unread = c.unreadCount > 0;
          const active = selected === key;
          const draft = active ? undefined : drafts.get(key);
          const match = text ? excerpt(message?.content ?? c.lastMessagePreview ?? "", text) : null;
          return (
            <button
              key={key}
              onClick={() => onSelect(c, message?.messageKey)}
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
                  <span className="shrink-0 pt-0.5 text-xs text-slate-500">{relativeTime(message?.sentAt ?? c.lastMessageAt, now)}</span>
                </div>
                <div className="mt-1 flex flex-wrap gap-1 empty:hidden">
                  {undelivered.has(key) && (
                    <Chip className="flex items-center gap-1 bg-red-600">
                      <CircleAlert className="size-3" />
                      Tin chưa tới khách
                    </Chip>
                  )}
                  {labels.named(c.labelIds).map((l) => (
                    <LabelChip key={l.id} label={l} />
                  ))}
                </div>
                <div className="mt-1.5 flex items-center justify-between gap-2">
                  <span className={cn("truncate text-sm", unread ? "font-semibold text-zinc-900" : "text-zinc-600")}>
                    {match ? (
                      <>
                        {match[0]}
                        <mark className="rounded-sm bg-yellow-200 text-inherit">{match[1]}</mark>
                        {match[2]}
                      </>
                    ) : draft ? (
                      <>
                        <span className="font-medium text-red-600">Chưa gửi: </span>
                        {draft.text.trim() || (draft.picked.length > 0
                            ? `${draft.picked.length} tệp đính kèm`
                            : draft.following.length > 0
                              ? draft.following[0].content
                              : "trả lời trích dẫn")}
                      </>
                    ) : (
                      (message?.content ?? c.lastMessagePreview ?? "—")
                    )}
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
        {searching && <Hint text="Đang tìm trong tin cũ…" />}
        {hasMore && !text && (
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

function useDebounced(value: string, ms: number) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return settled;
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
