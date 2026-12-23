"use client";

import { useQuery } from "@tanstack/react-query";
import { ChartColumn, Users } from "lucide-react";
import Link from "next/link";
import { useState } from "react";
import type { AssignmentStat } from "@/lib/api";
import { api } from "@/lib/api";
import { STAT_RANGES, percent, useAssignmentMe, usePeople } from "@/lib/assignment";
import { avatarColor, initials } from "@/lib/format";
import { workPages } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { cn } from "@/lib/utils";

/** Like Vpage, the numbers come again every 10 s. */
const REFRESH_MS = 10_000;

type Sort = "assigned" | "unhandled";

/**
 * "Theo dõi nhân viên", for leaders and those who may split: per person, how many conversations they were given,
 * answered and still hold. Clicking a person shows the conversations they hold.
 */
export function StaffWatch({ onAssignee }: { onAssignee?: (filter: string) => void }) {
  const me = useAssignmentMe();
  const people = usePeople();
  const [range, setRange] = useState<(typeof STAT_RANGES)[number]["key"]>("today");
  const [sort, setSort] = useState<Sort>("assigned");
  const r = STAT_RANGES.find((x) => x.key === range) ?? STAT_RANGES[0];
  const [from, to] = [r.from(), r.to()];
  const stats = useQuery({
    queryKey: qk.assignmentStats(from, to),
    queryFn: () => api.assignmentStats(from, to, workPages()),
    enabled: !!me?.seesStats,
    refetchInterval: REFRESH_MS,
  });
  if (!me?.seesStats || !me.enabled) return null;

  const teamMode = me.mode === "team";
  const rows = [...((teamMode ? stats.data?.teams : stats.data?.staff) ?? [])].sort(
    (a, b) => b[sort] - a[sort] || a.name.localeCompare(b.name, "vi"),
  );
  const total = rows.reduce((t, x) => ({ assigned: t.assigned + x.assigned, handled: t.handled + x.handled }), { assigned: 0, handled: 0 });

  return (
    <section className="border-t-8 border-slate-100 p-4">
      <div className="mb-3 flex items-center gap-2">
        <h3 className="font-semibold">Theo dõi nhân viên</h3>
        <Link href="/reports/assignment" className="ml-auto flex items-center gap-1 text-xs text-[#3b6fcf] hover:underline" title="Báo cáo > Chia hội thoại">
          <ChartColumn className="size-3.5" />
          Báo cáo
        </Link>
      </div>
      <div className="mb-3 flex gap-2">
        <select value={range} onChange={(e) => setRange(e.target.value as typeof range)} className="h-8 flex-1 rounded border border-slate-300 px-2">
          {STAT_RANGES.map((x) => (
            <option key={x.key} value={x.key}>
              {x.label}
            </option>
          ))}
        </select>
        <select value={sort} onChange={(e) => setSort(e.target.value as Sort)} className="h-8 flex-1 rounded border border-slate-300 px-2" title="Sắp xếp">
          <option value="assigned">Nhiều hội thoại được chia nhất</option>
          <option value="unhandled">Nhiều hội thoại chưa đọc nhất</option>
        </select>
      </div>

      {stats.isPending ? (
        <p className="text-xs text-slate-400 italic">Đang tải…</p>
      ) : stats.error || !stats.data ? (
        <p className="text-xs text-red-600">Chưa tải được số liệu. Hệ thống sẽ thử lại.</p>
      ) : (
        <>
          <div className="mb-3 grid grid-cols-3 gap-2 text-center">
            <Figure label="Đã xử lý / đã chia" value={`${total.handled}/${total.assigned}`} />
            <Figure label="Khách mới" value={String(stats.data.newCustomers)} />
            <Figure label="Khách cũ" value={String(stats.data.oldCustomers)} />
          </div>
          <div className="mb-1 flex px-2 text-[11px] text-slate-500">
            <span>{teamMode ? "Nhóm" : "Nhân viên"}</span>
            <span className="ml-auto" title="Đã xử lý / Đang phụ trách / Đã chia">
              Xử lý / Phụ trách / Đã chia
            </span>
          </div>
          {rows.length === 0 && <p className="px-2 text-xs text-slate-500">Chưa có ai trong cấu hình chia hội thoại.</p>}
          <ul className="divide-y divide-slate-100 rounded border border-slate-200">
            {rows.map((x) => (
              <Row
                key={x.id}
                stat={x}
                team={teamMode}
                online={people.byId.get(x.id)?.online}
                username={people.byId.get(x.id)?.username}
                onClick={onAssignee && (() => onAssignee(teamMode ? `team:${x.id}` : String(x.id)))}
              />
            ))}
          </ul>
          {onAssignee && <p className="mt-2 text-[11px] text-slate-400">Bấm vào một dòng để xem các hội thoại đang phụ trách.</p>}
        </>
      )}
    </section>
  );
}

function Figure({ label, value }: { label: string; value: string }) {
  return (
    <div className="rounded bg-slate-50 px-1 py-2">
      <div className="text-base font-semibold tabular-nums">{value}</div>
      <div className="text-[11px] text-slate-500">{label}</div>
    </div>
  );
}

function Row({
  stat: x,
  team,
  online,
  username,
  onClick,
}: {
  stat: AssignmentStat;
  team: boolean;
  online?: boolean;
  username?: string;
  onClick?: () => void;
}) {
  return (
    <li>
      <button
        onClick={onClick}
        disabled={!onClick}
        className="flex w-full items-center gap-2.5 px-2 py-2 text-left hover:bg-slate-50 disabled:hover:bg-transparent"
        title={`Đã chia ${x.assigned} · đã xử lý ${x.handled} (${percent(x.handled, x.assigned)}) · đang phụ trách ${x.holding} · chưa đọc ${x.unhandled} · bị chuyển ${x.movedOffline + x.movedLate + x.movedManual}`}
      >
        {team ? (
          <span className="flex size-8 shrink-0 items-center justify-center rounded-full bg-violet-100 text-violet-700">
            <Users className="size-4" />
          </span>
        ) : (
          <span className={cn("relative flex size-8 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white", avatarColor(username ?? String(x.id)))}>
            {initials(x.name)}
            <span className={cn("absolute right-0 bottom-0 size-2.5 rounded-full border-2 border-white", online ? "bg-emerald-500" : "bg-slate-300")} />
          </span>
        )}
        <span className="min-w-0 flex-1">
          <span className="block truncate">{x.name}</span>
          {x.unhandled > 0 && <span className="block text-[11px] text-amber-700">{x.unhandled} chưa đọc</span>}
        </span>
        <span className="shrink-0 text-xs tabular-nums text-slate-600">
          <span className="font-semibold text-emerald-700">{x.handled}</span> / {x.holding} / {x.assigned}
        </span>
      </button>
    </li>
  );
}
