import { useQuery } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { BellOff, ChevronDown, CircleAlert, CornerUpLeft, Hourglass, Inbox, Mail, Phone, Pin, Search, Settings, Users, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import { api, type ConversationDto, convKey, customerLabel, type Person, type SearchHit } from "@/lib/api";
import { useDrafts } from "@/lib/drafts";
import { pagePlatform } from "@/lib/pages";
import { excerpt, fold } from "@/lib/search";
import { LABEL_MATCHES, type LabelFilter, type LabelMatch, useLabels, withLabels } from "@/lib/labels";
import { LabelChip } from "../LabelChip";
import { Avatar } from "./Avatar";
import { StaffAvatar } from "./StaffAvatar";
import { relativeTime } from "@/lib/format";
import { readAssignees } from "@/lib/assignee-filter";
import { personName, useAssignmentMe, usePeople } from "@/lib/assignment";
import type { AppointmentTab } from "@/lib/api";
import { explain } from "@/lib/errors";
import { type HeldRow, rowToKeep } from "@/lib/list-anchor";
import { timeDate } from "@/lib/appointments";
import { DueNotices, useAppointmentMarks } from "./Appointments";

/** Shorter texts only look at customers: they are in nearly every message. Same as the backend. */
const MIN_MESSAGE_CHARS = 3;
/** A row with a label line, before it is measured. */
const ROW_HEIGHT = 112;

export function ConversationList({
  items,
  loaded,
  accepts,
  undelivered,
  labelFilter,
  onLabelFilter,
  labelMatch,
  assignee,
  onAssignee,
  withPhone,
  onWithPhone,
  unreplied,
  onUnreplied,
  pinned,
  muted,
  isLoading,
  error,
  selected,
  onSelect,
  hasMore,
  loadingMore,
  onLoadMore,
  onAppointments,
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
  labelMatch: LabelMatch;
  /** See AssigneeFilterPanel. */
  assignee: string;
  onAssignee: (f: string) => void;
  withPhone: boolean;
  onWithPhone: (on: boolean) => void;
  unreplied: boolean;
  onUnreplied: (on: boolean) => void;
  /** The person's own: pinned ones come first (in `items` already), muted ones ring no sound. */
  pinned: ReadonlySet<number>;
  muted: ReadonlySet<number>;
  isLoading: boolean;
  error: Error | null;
  selected: string | null;
  onSelect: (c: ConversationDto, messageKey?: string) => void;
  hasMore: boolean;
  loadingMore: boolean;
  onLoadMore: () => void;
  /** Opens "Lịch hẹn" on a tab, from its notice. */
  onAppointments: (tab: AppointmentTab) => void;
}) {
  const [q, setQ] = useState("");
  const drafts = useDrafts();
  const labels = useLabels();
  const assignment = useAssignmentMe();
  const people = usePeople();
  const teamName = (id: number) => assignment?.teams.find((t) => t.id === id)?.name ?? `Nhóm #${id}`;
  const chosen = readAssignees(assignee, assignment?.staffId);
  const assigneeLabel = [
    ...(chosen.unassigned ? ["Chưa được chia"] : []),
    ...chosen.staff.map((id) => (id === assignment?.staffId ? "Tôi" : personName(people.byId, id))),
    ...chosen.teams.map(teamName),
  ].join(", ");
  const text = q.trim();
  const searched = useDebounced(text, 250);
  const search = useQuery({
    queryKey: ["search", searched],
    queryFn: ({ signal }) => api.search(searched, signal),
    enabled: searched !== "",
    retry: false,
  });
  const now = useNow(30_000);
  const appointmentMarks = useAppointmentMarks();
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
      ...items.filter((c) => !found.has(convKey(c)) && (has(c.externalCustomerId) || has(c.customerName ?? null) || has(c.customerPhone ?? null) || has(c.lastMessagePreview))).map((conversation) => ({ conversation })),
      ...hits.map((h) => ({ ...h, conversation: withLabels(labels.states, current.get(convKey(h.conversation)) ?? h.conversation) })).filter((h) => accepts(h.conversation)),
    ];
  }, [items, loaded, accepts, text, searched, search.data, labels.states]);
  const searching = text !== "" && (searched !== text || search.isFetching);

  // Only the rows in view (and a few around) are in the page: an agent who scrolled far down has thousands loaded.
  // The hints above the rows move them down: the virtualizer is told where they start.
  const rowsRef = useRef<HTMLDivElement>(null);
  const [rowsTop, setRowsTop] = useState(0);
  // What shows a hint above the rows.
  useLayoutEffect(() => {
    setRowsTop(rowsRef.current?.offsetTop ?? 0);
  }, [isLoading, error, text, searching, search.error, visible.length]);
  const rowKey = useCallback((i: number) => convKey(visible[i].conversation), [visible]);
  // The React Compiler is not on: nothing here is memoized behind the virtualizer's back.
  // eslint-disable-next-line react-hooks/incompatible-library
  const rows = useVirtualizer({
    count: visible.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ROW_HEIGHT,
    getItemKey: rowKey,
    overscan: 6,
    scrollMargin: rowsTop,
  });

  // A conversation with a new message goes to the top. Below the top, the rows the agent looks at stay where they are,
  // as the browser did before (it cannot for rows placed by the virtualizer): not one row down under the pointer, and
  // not to the top with the row that got the message (see rowToKeep). At the very top the new one shows, as it did.
  const held = useRef<HeldRow[]>([]);
  const holdRows = useCallback(() => {
    const view = scrollRef.current;
    // Rows' start and end count from the top of the scrolled content, as scrollTop does.
    const top = view?.scrollTop ?? 0;
    held.current = [];
    if (!view || top <= 0) return;
    const bottom = top + view.clientHeight;
    for (const r of rows.measurementsCache) {
      if (r.start >= bottom) break;
      if (r.end > top) held.current.push({ key: String(r.key), index: r.index, offset: top - r.start });
    }
  }, [rows]);
  useLayoutEffect(() => {
    const view = scrollRef.current;
    if (!view) return;
    const at = new Map(visible.map((v, i) => [convKey(v.conversation), i]));
    const keep = rowToKeep(held.current, (key) => at.get(key));
    const row = keep && rows.measurementsCache[keep.index];
    if (keep && row) {
      const want = row.start + keep.offset;
      if (Math.abs(view.scrollTop - want) > 1) view.scrollTop = want;
    }
    // Again from the new rows: a second change may come before the next scroll event.
    holdRows();
  }, [visible, rows, holdRows]);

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
      <DueNotices onShow={() => onAppointments("all")} />

      {labelFilter !== null && (
        <div className="flex shrink-0 flex-wrap items-center gap-1 border-b border-slate-200 bg-blue-50 px-3 py-2 text-xs text-slate-600">
          <span className="mr-1">
            Đang lọc{labelFilter !== "none" && labelFilter.length > 1 ? ` (${LABEL_MATCHES.find(([m]) => m === labelMatch)?.[1].toLowerCase()})` : ""}:
          </span>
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

      {assignee !== "" && (
        <div className="flex shrink-0 items-center gap-1 border-b border-slate-200 bg-blue-50 px-3 py-2 text-xs text-slate-600">
          <span className="mr-1">Nhân viên được phân công:</span>
          <span className="truncate font-semibold" title={assigneeLabel}>
            {assigneeLabel}
          </span>
          <button onClick={() => onAssignee("")} className="ml-auto flex items-center gap-0.5 font-medium text-[#3b6fcf] hover:underline">
            <X className="size-3.5" />
            Bỏ lọc
          </button>
        </div>
      )}

      {withPhone && (
        <div className="flex shrink-0 items-center gap-1 border-b border-slate-200 bg-blue-50 px-3 py-2 text-xs text-slate-600">
          <span className="mr-1">Đang lọc:</span>
          <span className="font-semibold">Hội thoại có số điện thoại</span>
          <button onClick={() => onWithPhone(false)} className="ml-auto flex items-center gap-0.5 font-medium text-[#3b6fcf] hover:underline">
            <X className="size-3.5" />
            Bỏ lọc
          </button>
        </div>
      )}

      {unreplied && (
        <div className="flex shrink-0 items-center gap-1 border-b border-slate-200 bg-blue-50 px-3 py-2 text-xs text-slate-600">
          <span className="mr-1">Đang lọc:</span>
          <span className="font-semibold">Chưa trả lời</span>
          <button onClick={() => onUnreplied(false)} className="ml-auto flex items-center gap-0.5 font-medium text-[#3b6fcf] hover:underline">
            <X className="size-3.5" />
            Bỏ lọc
          </button>
        </div>
      )}

      <div
        ref={scrollRef}
        onScroll={holdRows}
        className="relative min-h-0 flex-1 overflow-y-auto bg-[#eceef1] pt-1.5 [overflow-anchor:none]"
      >
        {isLoading && <Hint text="Đang tải hội thoại…" />}
        {error && <Hint text={`${explain(error, "Chưa tải được danh sách hội thoại.")}`} />}
        {text && !searching && search.error && <Hint text="Chưa tìm được trong tin cũ. Hãy gõ cụ thể hơn hoặc thử lại." />}
        {text && [...text].length < MIN_MESSAGE_CHARS && (
          <p className="px-3 py-2 text-xs text-slate-500">Gõ từ {MIN_MESSAGE_CHARS} ký tự để tìm cả trong nội dung tin.</p>
        )}
        {!isLoading && !error && visible.length === 0 && !searching && !(text && search.error) && (
          <Hint text={text ? "Không tìm thấy" : "Không có hội thoại nào"} icon />
        )}
        <div ref={rowsRef} className="relative w-full" style={{ height: rows.getTotalSize() }}>
        {rows.getVirtualItems().map((row) => {
          const { conversation: c, message } = visible[row.index];
          const key = convKey(c);
          const unread = c.unreadCount > 0;
          const active = selected === key;
          const draft = active ? undefined : drafts.get(key);
          const match = text ? excerpt(message?.content ?? c.lastMessagePreview ?? "", text) : null;
          // A search hit shows that message, whose sender is not known here.
          const outbound = !message && !!c.lastMessageOutbound;
          const replier = c.lastStaffId;
          const alarm = appointmentMarks.get(c.id);
          return (
            // The gap below a row is padding of its box: the virtualizer measures the box, margins outside it.
            <div
              key={row.key}
              ref={rows.measureElement}
              data-index={row.index}
              className="absolute top-0 left-0 w-full pb-1.5"
              style={{ transform: `translateY(${row.start - rowsTop}px)` }}
            >
            <button
              onClick={() => onSelect(c, message?.messageKey)}
              className={cn(
                "flex w-full gap-3 border-l-4 py-3 pr-3 pl-2.5 text-left",
                unread ? "bg-[#e4e7ec]" : "bg-white hover:bg-slate-50",
                active ? "border-l-[#3b6fcf]" : unread ? "border-l-[#8fb04a]" : "border-l-transparent",
              )}
            >
              <div className="flex shrink-0 flex-col items-center gap-1.5">
                <Avatar id={c.externalCustomerId} size={50} platform={pagePlatform(c.channelId)} />
                {assignment?.enabled && (
                  <Owner c={c} me={assignment.staffId} person={c.assigneeId != null ? people.byId.get(c.assigneeId) : undefined} team={c.teamId != null ? teamName(c.teamId) : null} waiting={assignment.canAssign} />
                )}
              </div>
              <div className="min-w-0 flex-1">
                <span className={cn("block truncate text-base leading-6", unread ? "font-semibold text-[#f0643c]" : "text-[#4a4f57]")}>
                  {customerLabel(c)}
                </span>
                <div className="mt-1 flex flex-wrap gap-1 empty:hidden">
                  {undelivered.has(key) && (
                    <Chip className="flex items-center gap-1 bg-red-600">
                      <CircleAlert className="size-3" />
                      Tin chưa tới khách
                    </Chip>
                  )}
                  {labels.named(c.labelIds).map((l) => (
                    <LabelChip key={l.id} label={l} className="rounded px-2 py-0.5 text-xs uppercase" />
                  ))}
                </div>
                {alarm && (
                  <span
                    title={`Lịch hẹn ${timeDate(alarm.remindAt)}${alarm.count > 1 ? ` (và ${alarm.count - 1} lịch khác)` : ""}`}
                    className="mt-1 flex items-center gap-1 text-sm text-zinc-800"
                  >
                    {/* The emoji, as Vpage shows it. */}
                    <span role="img" aria-label="Có lịch hẹn" className="shrink-0 text-[13px] leading-none">
                      ⏰
                    </span>
                    <span className="truncate">{alarm.content}</span>
                    {alarm.count > 1 && <span className="shrink-0 text-xs text-slate-500">+{alarm.count - 1}</span>}
                  </span>
                )}
                <div className="mt-1.5 flex items-center gap-1">
                  {outbound && !draft && !match && <CornerUpLeft className="size-3.5 shrink-0 text-slate-500" aria-label="Page đã trả lời" />}
                  <span className={cn("truncate text-sm", unread ? "font-semibold text-zinc-900" : "text-zinc-700")}>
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
                </div>
              </div>
              <div className="flex w-[74px] shrink-0 flex-col items-end gap-1.5">
                <span className="flex items-center gap-1 text-xs whitespace-nowrap text-slate-600">
                  {muted.has(c.id) && <BellOff className="size-3.5 text-slate-500" aria-label="Đã tắt thông báo" />}
                  {pinned.has(c.id) && <Pin className="size-3.5 fill-current text-[#3b6fcf]" aria-label="Đã ghim" />}
                  {relativeTime(message?.sentAt ?? c.lastMessageAt, now)}
                </span>
                <span className="mt-0.5 flex items-center gap-1.5">
                  {c.customerPhone && (
                    <span
                      title={`Có số điện thoại: ${c.customerPhone}`}
                      aria-label="Có số điện thoại"
                      className="flex size-[18px] items-center justify-center rounded-[4px] bg-emerald-600"
                    >
                      <Phone className="size-3 text-white" fill="currentColor" strokeWidth={0} />
                    </span>
                  )}
                  <span className="flex items-center gap-1" title={unread ? `${c.unreadCount} tin chưa đọc` : "Đã đọc"}>
                    {unread && c.unreadCount > 1 && <span className="text-[11px] font-semibold text-[#f0643c] tabular-nums">{c.unreadCount > 99 ? "99+" : c.unreadCount}</span>}
                    <Mail className={cn("size-[18px]", unread ? "text-[#f0643c]" : "text-slate-700")} strokeWidth={1.6} />
                  </span>
                </span>
                {replier != null && <StaffAvatar person={people.byId.get(replier)} id={replier} size={20} hint="Người trả lời gần nhất" />}
              </div>
            </button>
            </div>
          );
        })}
        </div>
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

/** Who has the conversation (Chia hội thoại), as a small round picture under the customer's; "Chờ chia" only for those who can split. */
function Owner({ c, me, person, team, waiting }: { c: ConversationDto; me: number; person: Person | undefined; team: string | null; waiting: boolean }) {
  const dot = "flex size-[22px] items-center justify-center rounded-full ring-2 ring-white";
  if (c.assigneeId != null)
    return <StaffAvatar person={person} id={c.assigneeId} size={22} hint={c.assigneeId === me ? "Phụ trách: bạn" : "Phụ trách"} mine={c.assigneeId === me} />;
  if (team)
    return (
      <span className={cn(dot, "bg-violet-100 text-violet-700")} title={`Nhóm phụ trách: ${team}`}>
        <Users className="size-3" />
      </span>
    );
  if (!waiting || c.id < 0) return null;
  return (
    <span className={cn(dot, "bg-amber-100 text-amber-700")} title="Chờ chia: chưa được chia cho ai">
      <Hourglass className="size-3" />
    </span>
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
