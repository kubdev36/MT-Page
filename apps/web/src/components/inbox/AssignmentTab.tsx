"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ArrowDownWideNarrow,
  Check,
  ChevronDown,
  ChevronUp,
  EllipsisVertical,
  Hourglass,
  ListFilter,
  Search,
  UserRound,
  UserRoundCheck,
  Users,
} from "lucide-react";
import { useState } from "react";
import { api, type AssignmentEvent, type ConversationDto, HttpError } from "@/lib/api";
import { personName, STAT_RANGES, useAssignmentMe, usePeople } from "@/lib/assignment";
import { assignChoices, assignTarget, percent, teamChoices as teamsFor, type WatchRow, type WatchSort, watchRows } from "@/lib/assigning";
import { avatarColor, initials } from "@/lib/format";
import { workPages } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { cn } from "@/lib/utils";
import { Menu, MenuItem } from "../settings/Menu";

const REASONS: Record<AssignmentEvent["reason"], string> = {
  auto: "Tự động chia theo tỉ lệ",
  returning: "Khách cũ: về lại người đã chăm sóc",
  reclaim: "Quá thời gian chưa xử lý: chuyển người khác",
  page: "Người giữ bị gỡ page: trả về chờ chia",
  return: "Quá thời gian chưa trả lời: về danh sách chờ",
  manual: "Chia tay",
  transfer: "Nhân viên tự chuyển",
};

const SORTS: { key: WatchSort; label: string }[] = [
  { key: "assigned", label: "Được chia nhiều nhất" },
  { key: "handled", label: "Đã xử lý nhiều nhất" },
  { key: "holding", label: "Đang phụ trách nhiều nhất" },
  { key: "unhandled", label: "Chưa đọc nhiều nhất" },
  { key: "name", label: "Tên A → Z" },
];

/** Like Vpage, the figures come again every 10 s. */
const REFRESH_MS = 10_000;

function stamp(iso: string) {
  const d = new Date(iso);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(d.getHours())}:${two(d.getMinutes())} ${d.getDate()}/${d.getMonth() + 1}`;
}

/**
 * Tab "Chia hội thoại" of the right column, as Vpage has it: the people (or teams) with their figures of the range,
 * handled / held / given; the menu of a line gives them the conversation or shows what they hold. Above, who holds
 * it; below, its history.
 */
export function AssignmentTab({ conversation: c, onAssignee }: { conversation: ConversationDto; onAssignee?: (filter: string) => void }) {
  const qc = useQueryClient();
  const me = useAssignmentMe();
  const people = usePeople();
  const state = useQuery({
    queryKey: qk.assignment(c.id),
    queryFn: () => api.conversationAssignment(c.id),
    enabled: c.id > 0,
  });
  const [range, setRange] = useState<(typeof STAT_RANGES)[number]["key"]>("today");
  const [sort, setSort] = useState<WatchSort>("assigned");
  const r = STAT_RANGES.find((x) => x.key === range) ?? STAT_RANGES[0];
  const [from, to] = [r.from(), r.to()];
  const stats = useQuery({
    queryKey: qk.assignmentStats(from, to),
    queryFn: () => api.assignmentStats(from, to, workPages()),
    enabled: !!me?.seesStats,
    refetchInterval: REFRESH_MS,
  });
  const [q, setQ] = useState("");
  const [open, setOpen] = useState<string | null>(null);
  const [showHistory, setShowHistory] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  if (c.id < 0) return <Hint text="Tin nhắn đang được lưu. Chia được sau giây lát." />;
  if (state.isPending) return <Hint text="Đang tải…" />;
  if (state.error || !state.data) return <Hint text="Chưa tải được. Hãy thử lại." />;

  const { conversation: now, can, history } = state.data;
  const teams = me?.teams ?? [];
  const teamMode = me?.mode === "team";
  const teamName = (id: number) => teams.find((t) => t.id === id)?.name ?? `Nhóm #${id}`;
  const owner = now.assigneeId != null ? people.byId.get(now.assigneeId) : undefined;
  const seesStats = !!me?.seesStats;
  const rows = watchRows({
    stats: seesStats ? stats.data : undefined,
    teamMode,
    people: people.list,
    choices: assignChoices(people.list, state.data, ""),
    teamChoices: teamsFor(teams, state.data, me?.mode, ""),
    conversation: now,
    query: q,
    sort,
  });
  const total = rows.reduce((t, x) => ({ assigned: t.assigned + (x.stat?.assigned ?? 0), handled: t.handled + (x.stat?.handled ?? 0) }), {
    assigned: 0,
    handled: 0,
  });

  const give = async (target: string, name: string | null) => {
    setBusy(true);
    setMessage(null);
    try {
      await api.assign(c.id, assignTarget(target), now.assignmentVersion ?? 0);
      setMessage({ ok: true, text: target === "none" ? "Đã đưa về danh sách chờ." : `Đã chia hội thoại cho ${name}.` });
    } catch (e) {
      setMessage({
        ok: false,
        text: e instanceof HttpError && e.status !== 0 && e.status < 500 ? e.message : "Chưa chia được. Hãy thử lại.",
      });
    } finally {
      setBusy(false);
      qc.invalidateQueries({ queryKey: qk.assignment(c.id) });
      qc.invalidateQueries({ queryKey: qk.assignmentStats(from, to) });
    }
  };

  return (
    <div className="text-sm">
      <section className="flex items-center gap-2.5 border-b border-slate-200 px-4 py-3">
        <span className="text-xs text-slate-500">Người phụ trách:</span>
        {owner || now.assigneeId != null ? (
          <span className="flex min-w-0 items-center gap-1.5 font-medium">
            <span className={cn("size-2 shrink-0 rounded-full", owner?.online ? "bg-emerald-500" : "bg-slate-300")} />
            <span className="truncate">{personName(people.byId, now.assigneeId)}</span>
            {now.assigneeId === me?.staffId && <span className="rounded bg-blue-100 px-1.5 text-xs text-blue-700">Bạn</span>}
          </span>
        ) : now.teamId != null ? (
          <span className="flex items-center gap-1.5 font-medium text-violet-800">
            <Users className="size-4" />
            {teamName(now.teamId)}
          </span>
        ) : (
          <span className="flex items-center gap-1.5 text-amber-700">
            <Hourglass className="size-4" />
            Chưa được chia (đang ở danh sách chờ)
          </span>
        )}
        {can === "any" && (now.assigneeId != null || now.teamId != null) && (
          <button
            onClick={() => give("none", null)}
            disabled={busy}
            className="ml-auto shrink-0 text-xs text-[#3b6fcf] hover:underline disabled:opacity-50"
          >
            Về danh sách chờ
          </button>
        )}
      </section>
      {me && !me.enabled && (
        <p className="border-b border-slate-200 bg-slate-50 px-4 py-2 text-xs text-slate-500">
          Tính năng chia hội thoại đang tắt: mọi người vẫn thấy mọi hội thoại.
        </p>
      )}

      <div className="flex items-center gap-2 px-4 py-3">
        {seesStats && (
          <Menu
            title="Khoảng thời gian"
            className="flex h-9 items-center gap-1.5 rounded border border-[#3b6fcf] px-3 text-[#3b6fcf] hover:bg-blue-50"
            panelClassName="min-w-36"
            button={
              <>
                {r.label}
                <ChevronDown className="size-4" />
              </>
            }
          >
            {(close) =>
              STAT_RANGES.map((x) => (
                <MenuItem
                  key={x.key}
                  onClick={() => {
                    close();
                    setRange(x.key);
                  }}
                >
                  <Check className={cn("size-4", x.key !== range && "invisible")} />
                  {x.label}
                </MenuItem>
              ))
            }
          </Menu>
        )}
        <Menu
          title={`Sắp xếp: ${SORTS.find((s) => s.key === sort)?.label}`}
          className="flex h-9 items-center gap-1 rounded border border-[#3b6fcf] px-2.5 text-[#3b6fcf] hover:bg-blue-50"
          panelClassName="min-w-52"
          button={
            <>
              <ArrowDownWideNarrow className="size-4" />
              <ChevronDown className="size-4" />
            </>
          }
        >
          {(close) =>
            SORTS.filter((s) => seesStats || s.key === "name").map((s) => (
              <MenuItem
                key={s.key}
                onClick={() => {
                  close();
                  setSort(s.key);
                }}
              >
                <Check className={cn("size-4", s.key !== sort && "invisible")} />
                {s.label}
              </MenuItem>
            ))
          }
        </Menu>
        <label className="flex h-9 min-w-0 flex-1 items-center gap-1.5 rounded border border-slate-300 px-2 focus-within:border-[#3b6fcf]">
          <Search className="size-4 shrink-0 text-slate-400" />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm nhân viên" className="w-full min-w-0 outline-none" />
        </label>
      </div>

      {seesStats && (
        <div className="bg-slate-100 px-4 py-3">
          <div>
            Tổng số hội thoại đã xử lý:{" "}
            <span className="font-semibold text-[#3b6fcf] tabular-nums">
              {stats.data ? `${total.handled} / ${total.assigned}` : "…"}
            </span>
          </div>
          <div className="mt-1 flex gap-6 font-semibold">
            <span className="text-emerald-600">Khách mới: {stats.data?.newCustomers ?? "…"}</span>
            <span>Khách cũ: {stats.data?.oldCustomers ?? "…"}</span>
          </div>
          {stats.error && <p className="mt-1 text-xs text-red-600">Chưa tải được số liệu. Hệ thống sẽ thử lại.</p>}
        </div>
      )}
      {message && <p className={cn("px-4 pt-2 text-xs", message.ok ? "text-emerald-700" : "text-red-600")}>{message.text}</p>}

      <ul className="divide-y divide-slate-200 border-b border-slate-200">
        {rows.map((x) => (
          <Line
            key={x.key}
            row={x}
            seesStats={seesStats}
            online={x.team ? undefined : people.byId.get(x.id)?.online}
            username={x.username ?? undefined}
            expanded={open === x.key}
            onExpand={() => setOpen(open === x.key ? null : x.key)}
            canGive={can !== "none" && x.assignable && !busy}
            giveLabel={can === "transfer" ? "Chuyển hội thoại này cho" : "Chia hội thoại này cho"}
            onGive={() => give(x.key, x.name)}
            onHolding={onAssignee && (() => onAssignee(x.key))}
          />
        ))}
        {rows.length === 0 && (
          <li className="px-4 py-4 text-xs text-slate-500">{q.trim() ? "Không tìm thấy nhân viên nào." : "Chưa có ai để chia hội thoại."}</li>
        )}
      </ul>

      <section className="p-4">
        <button onClick={() => setShowHistory(!showHistory)} className="flex w-full items-center gap-1.5 font-semibold">
          Lịch sử chia ({history.length})
          {showHistory ? <ChevronUp className="ml-auto size-4" /> : <ChevronDown className="ml-auto size-4" />}
        </button>
        {showHistory && (
          <ol className="mt-3 space-y-2.5">
            {history.length === 0 && <p className="text-xs text-slate-500">Chưa được chia lần nào.</p>}
            {history.map((h) => (
              <li key={h.id} className="flex gap-2.5">
                <UserRound className="mt-0.5 size-4 shrink-0 text-slate-400" />
                <div className="min-w-0">
                  <div>
                    {h.toStaff || h.toTeam ? (
                      <>
                        Cho <span className="font-medium">{h.toStaff ?? h.toTeam}</span>
                      </>
                    ) : (
                      "Về danh sách chờ"
                    )}
                    {(h.fromStaff || h.fromTeam) && <span className="text-slate-500"> (từ {h.fromStaff ?? h.fromTeam})</span>}
                  </div>
                  <div className="text-xs text-slate-500">
                    {stamp(h.at)} · {h.byStaff ? `${REASONS[h.reason]} bởi ${h.byStaff}` : REASONS[h.reason]}
                  </div>
                </div>
              </li>
            ))}
          </ol>
        )}
      </section>
    </div>
  );
}

/** One person or team: who, whether they are online, handled / held / given, and what can be done. */
function Line({
  row: x,
  seesStats,
  online,
  username,
  expanded,
  onExpand,
  canGive,
  giveLabel,
  onGive,
  onHolding,
}: {
  row: WatchRow;
  seesStats: boolean;
  online?: boolean;
  username?: string;
  expanded: boolean;
  onExpand: () => void;
  canGive: boolean;
  giveLabel: string;
  onGive: () => void;
  onHolding?: () => void;
}) {
  const s = x.stat;
  return (
    <li className={cn(x.owner && "bg-blue-50/60")}>
      <div className="flex items-center gap-3 py-2.5 pr-2 pl-4">
        {x.team ? (
          <span className="flex size-10 shrink-0 items-center justify-center rounded-full bg-violet-100 text-violet-700">
            <Users className="size-5" />
          </span>
        ) : (
          <span className={cn("flex size-10 shrink-0 items-center justify-center rounded-full text-sm font-semibold text-white", avatarColor(username ?? String(x.id)))}>
            {initials(x.name)}
          </span>
        )}
        <div className="min-w-0 flex-1">
          <div className="truncate font-medium uppercase" title={x.username ? `${x.name} - ${x.username}` : x.name}>
            {x.name}
            {x.username && ` - ${x.username}`}
          </div>
          <div className="mt-0.5 flex items-center gap-1.5 text-xs text-slate-500">
            {x.team ? (
              <span>Nhóm</span>
            ) : (
              <>
                <span className={cn("size-2 rounded-full", online ? "bg-emerald-500" : "bg-slate-300")} />
                {online ? "Hoạt động" : "Không hoạt động"}
              </>
            )}
            {x.owner && (
              <span className="flex items-center gap-0.5 text-[#3b6fcf]">
                <UserRoundCheck className="size-3.5" />
                Đang giữ hội thoại này
              </span>
            )}
          </div>
        </div>
        <div className="flex shrink-0 flex-col items-end gap-0.5">
          <div className="flex items-center">
            <Menu
              title="Thao tác"
              className="flex size-6 items-center justify-center rounded text-slate-500 hover:bg-slate-200"
              panelClassName="right-0 min-w-56"
              button={<EllipsisVertical className="size-4" />}
            >
              {(close) => (
                <>
                  <MenuItem
                    disabled={!canGive}
                    title={canGive ? undefined : x.owner ? "Đang giữ hội thoại này" : "Không chia được hội thoại này cho người này"}
                    onClick={() => {
                      close();
                      onGive();
                    }}
                  >
                    <UserRoundCheck className="size-4" />
                    {giveLabel} {x.team ? "nhóm" : "người"} này
                  </MenuItem>
                  {onHolding && (
                    <MenuItem
                      onClick={() => {
                        close();
                        onHolding();
                      }}
                    >
                      <ListFilter className="size-4" />
                      Xem hội thoại đang phụ trách
                    </MenuItem>
                  )}
                </>
              )}
            </Menu>
            {seesStats && (
              <button
                onClick={onExpand}
                title={expanded ? "Thu gọn" : "Xem chi tiết"}
                className="flex size-6 items-center justify-center rounded text-[#3b6fcf] hover:bg-slate-200"
              >
                {expanded ? <ChevronUp className="size-4" /> : <ChevronDown className="size-4" />}
              </button>
            )}
          </div>
          {seesStats && (
            <span className="pr-1 text-sm tabular-nums" title="Đã xử lý / Đang phụ trách / Đã chia">
              <span className="text-emerald-600">{s?.handled ?? 0}</span>
              <span className="text-slate-400"> / </span>
              <span className="text-slate-600">{s?.holding ?? 0}</span>
              <span className="text-slate-400"> / </span>
              <span className="text-[#3b6fcf]">{s?.assigned ?? 0}</span>
            </span>
          )}
        </div>
      </div>
      {expanded && seesStats && (
        <dl className="mx-4 mb-3 grid grid-cols-2 gap-x-4 gap-y-1 rounded bg-slate-50 px-3 py-2 text-xs">
          <Detail label="Đã chia" value={s?.assigned ?? 0} />
          <Detail label="Đã xử lý" value={`${s?.handled ?? 0} (${percent(s?.handled ?? 0, s?.assigned ?? 0)})`} />
          <Detail label="Khách mới" value={s?.newCustomers ?? 0} />
          <Detail label="Nhận từ người khác" value={s?.fromOthers ?? 0} />
          <Detail label="Đang phụ trách" value={s?.holding ?? 0} />
          <Detail label="Đang xử lý" value={s?.processing ?? 0} />
          <Detail label="Chưa đọc" value={s?.unhandled ?? 0} warn={(s?.unhandled ?? 0) > 0} />
          <Detail label="Bị chuyển đi" value={(s?.movedOffline ?? 0) + (s?.movedLate ?? 0) + (s?.movedManual ?? 0)} />
        </dl>
      )}
    </li>
  );
}

function Detail({ label, value, warn }: { label: string; value: number | string; warn?: boolean }) {
  return (
    <div className="flex justify-between gap-2">
      <dt className="text-slate-500">{label}</dt>
      <dd className={cn("font-medium tabular-nums", warn && "text-amber-700")}>{value}</dd>
    </div>
  );
}

function Hint({ text }: { text: string }) {
  return <p className="p-6 text-center text-xs text-slate-400 italic">{text}</p>;
}
