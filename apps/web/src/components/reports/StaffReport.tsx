"use client";

import { useQuery } from "@tanstack/react-query";
import { ChevronDown, CircleHelp, Download, Save, Search } from "lucide-react";
import { useState } from "react";
import { Dialog } from "@/components/settings/Dialog";
import { Menu, MenuItem } from "@/components/settings/Menu";
import { api, HttpError, type StaffReportRow } from "@/lib/api";
import { useAssignmentMe, vietnamDay } from "@/lib/assignment";
import { avatarColor, initials } from "@/lib/format";
import { workPages } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import {
  ASSIGNMENT_COLUMNS,
  type AssignmentRow,
  assignmentRows,
  assignmentTotal,
  type Column,
  count,
  GROUP_LABEL,
  type Group,
  groupsOf,
  INTERACTION_COLUMNS,
  reportCsv,
  type Tab,
  TABS,
} from "@/lib/staff-report";
import { cn } from "@/lib/utils";
import { ColumnsIcon, PagePicker } from "./AssignmentReport";
import { DateRangePicker } from "./DateRangePicker";
import { LabelPie, type Slice, slicesOf } from "./LabelPie";

/** The categorical slots, in order: a person keeps the colour of their place in the pie. */
const PALETTE = ["#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647"];
const BAR = "#257de0";

const GROUP_LOOK: Record<Group, { head: string; cell: string }> = {
  interact: { head: "bg-[#eef6fd] text-[#1a9bb3]", cell: "bg-[#eef6fd]" },
  customers: { head: "bg-[#fff7e9] text-[#ec8a35]", cell: "bg-[#fff7e9]" },
  assignment: { head: "bg-[#eef6fd] text-[#1a9bb3]", cell: "bg-[#eef6fd]" },
};

/** One line of a table, whichever the tab: `avatar` keys the colour of the round initials. */
type Line = { key: string; name: string; avatar: string | null };

const refusedOf = (e: unknown) => (e instanceof HttpError && e.status >= 400 && e.status < 500 ? e.message : null);
const retry = (n: number, e: unknown) => !(e instanceof HttpError && e.status >= 400 && e.status < 500) && n < 2;

/**
 * Báo cáo > Nhân viên > Báo cáo nhân viên, like Vpage's: "Tương tác theo nhân viên" (who wrote to how many
 * customers, how fast they answered) and "Chia hội thoại" (given, answered, moved on).
 */
export function StaffReport() {
  const me = useAssignmentMe();
  const [tab, setTab] = useState<Tab>("interactions");
  // Vpage opens on the current month.
  const [draft, setDraft] = useState({ from: `${vietnamDay().slice(0, 8)}01`, to: vietnamDay(), channels: workPages() });
  const [applied, setApplied] = useState(draft);
  const [who, setWho] = useState<"staff" | "teams">("staff");
  const [hidden, setHidden] = useState<Record<Tab, string[]>>({ interactions: [], assignment: [] });
  const [choosing, setChoosing] = useState(false);

  // Always the pages asked for: without them the server counts every connected page, not only the chosen ones.
  const picked = applied.channels;
  const key = applied.channels.join(",");
  const report = useQuery({
    queryKey: qk.staffReport(applied.from, applied.to, key),
    queryFn: () => api.staffReport(applied.from, applied.to, picked),
    enabled: tab === "interactions" && applied.channels.length > 0,
    retry,
  });
  const stats = useQuery({
    queryKey: qk.assignmentStats(applied.from, applied.to, key),
    queryFn: () => api.assignmentStats(applied.from, applied.to, picked),
    enabled: tab === "assignment" && applied.channels.length > 0,
    retry,
  });
  const query = tab === "interactions" ? report : stats;
  const refused = refusedOf(query.error);
  const badRange = draft.from === "" || draft.to === "" || draft.from > draft.to;
  const teams = stats.data?.teams ?? [];

  const people = (report.data?.rows ?? []).map((r): StaffReportRow & Line => ({ ...r, key: `staff-${r.staffId}`, avatar: String(r.staffId) }));
  const total: (StaffReportRow & Line) | null = report.data ? { ...report.data.total, key: "total", avatar: null } : null;
  const given = assignmentRows((who === "teams" ? teams : stats.data?.staff) ?? [], who).map((r) => ({ ...r, avatar: who === "teams" ? null : r.key }));
  const givenTotal = { ...assignmentTotal(given), avatar: null };

  const first = tab === "assignment" && who === "teams" ? "Nhóm" : "Nhân viên";
  const exportCsv = () => {
    const csv =
      tab === "interactions"
        ? reportCsv(first, shownColumns(INTERACTION_COLUMNS, hidden.interactions), total ? [total, ...people] : people)
        : reportCsv(first, shownColumns(ASSIGNMENT_COLUMNS, hidden.assignment), [givenTotal, ...given]);
    const url = URL.createObjectURL(new Blob([csv], { type: "text/csv;charset=utf-8" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${tab === "interactions" ? "tuong-tac-theo-nhan-vien" : "chia-hoi-thoai"}_${applied.from}_${applied.to}.csv`;
    a.click();
    URL.revokeObjectURL(url);
  };
  const rowsShown = tab === "interactions" ? people.length : given.length;

  return (
    <div className="flex min-h-full flex-col bg-white text-sm">
      <nav className="flex border-b border-slate-200 px-2">
        {TABS.map(([k, l]) => (
          <button
            key={k}
            onClick={() => setTab(k)}
            aria-pressed={tab === k}
            className={cn("-mb-px border-b-2 px-4 py-3", tab === k ? "border-[#1677ff] text-[#1677ff]" : "border-transparent text-zinc-700 hover:text-[#1677ff]")}
          >
            {l}
          </button>
        ))}
      </nav>

      <div className="bg-[#eef0f3]">
        <div className="flex flex-wrap items-center justify-end gap-3 px-5 pt-5">
          <PagePicker picked={draft.channels} onPick={(channels) => setDraft({ ...draft, channels })} />
          <DateRangePicker from={draft.from} to={draft.to} onChange={(from, to) => setDraft({ ...draft, from, to })} />
          <button
            onClick={() => setApplied(draft)}
            disabled={badRange || draft.channels.length === 0}
            className="h-10 rounded-md bg-[#1ea59a] px-5 font-medium text-white hover:bg-[#178f85] disabled:opacity-50"
          >
            Lọc
          </button>
        </div>
        <div className="flex flex-wrap items-center gap-3 px-5 py-4">
          <Menu
            className="flex h-9 items-center gap-2 rounded border border-slate-300 bg-white px-3 hover:bg-slate-50"
            button={
              <>
                Xuất dữ liệu
                <ChevronDown className="size-3.5" />
              </>
            }
          >
            {(close) => (
              <MenuItem
                disabled={rowsShown === 0}
                onClick={() => {
                  exportCsv();
                  close();
                }}
              >
                <Download className="size-4" />
                Xuất file Excel (.csv)
              </MenuItem>
            )}
          </Menu>
          {tab === "assignment" && (me?.mode === "team" || teams.length > 0) && (
            <div className="flex overflow-hidden rounded border border-slate-300 bg-white">
              {(
                [
                  ["staff", "Theo nhân viên"],
                  ["teams", "Theo nhóm"],
                ] as const
              ).map(([k, l]) => (
                <button key={k} onClick={() => setWho(k)} aria-pressed={who === k} className={cn("h-9 px-3", who === k ? "bg-[#1677ff] text-white" : "hover:bg-slate-50")}>
                  {l}
                </button>
              ))}
            </div>
          )}
          <div className="ml-auto flex items-center gap-3">
            {tab === "interactions" && (
              <span className="flex items-center gap-1 text-zinc-700">
                Khách mới: <b className="font-medium">Theo ngày tạo</b>
                <span title="Khách mới là khách được tạo (nhắn lần đầu) trong khoảng thời gian đã chọn; còn lại là khách cũ.">
                  <CircleHelp className="size-4 text-slate-500" />
                </span>
              </span>
            )}
            <button
              onClick={() => setChoosing(true)}
              title="Tùy chỉnh hiển thị"
              className="flex size-10 items-center justify-center rounded border border-slate-300 bg-white text-[#ec8a35] hover:bg-slate-50"
            >
              <ColumnsIcon />
            </button>
          </div>
        </div>
      </div>
      {choosing && (
        <ColumnsDialog
          columns={tab === "interactions" ? INTERACTION_COLUMNS : ASSIGNMENT_COLUMNS}
          first={first}
          hidden={hidden[tab]}
          onClose={() => setChoosing(false)}
          onSave={(next) => {
            setHidden({ ...hidden, [tab]: next });
            setChoosing(false);
          }}
        />
      )}

      {applied.channels.length === 0 ? (
        <p className="m-5 rounded-md bg-amber-50 px-4 py-3 text-amber-800">Chọn ít nhất một page.</p>
      ) : refused ? (
        <p className="m-5 rounded-md bg-amber-50 px-4 py-3 text-amber-800">{refused}</p>
      ) : query.error ? (
        <p className="m-5 rounded-md bg-red-50 px-4 py-3 text-red-700">Chưa tải được báo cáo. Hãy thử lại.</p>
      ) : (
        <div className={cn("transition-opacity", query.isFetching && "opacity-60")}>
          {tab === "interactions" ? (
            <>
              <Charts
                key={tab}
                pending={report.isPending}
                bars={[
                  ["Tương tác", people.map((r) => ({ key: r.key, name: r.name, value: r.interactions }))],
                  ["Khách hàng", people.map((r) => ({ key: r.key, name: r.name, value: r.customers }))],
                ]}
                pie={{ title: "Tỉ lệ phản hồi của nhân viên", items: people.map((r) => ({ key: r.key, name: r.name, value: r.replies })) }}
              />
              <Table
                first={first}
                columns={shownColumns(INTERACTION_COLUMNS, hidden.interactions)}
                total={total}
                rows={people}
                empty={report.isPending ? "Đang tải…" : "Không có nhân viên nào nhắn tin trong khoảng thời gian này."}
              />
            </>
          ) : (
            <>
              <Charts
                key={tab}
                pending={stats.isPending}
                bars={[
                  ["Được chia", given.map((r) => ({ key: r.key, name: r.name, value: r.assigned }))],
                  ["Đã xử lí", given.map((r) => ({ key: r.key, name: r.name, value: r.handled }))],
                ]}
                pie={{
                  title: who === "teams" ? "Tỉ lệ xử lí hội thoại của nhóm" : "Tỉ lệ xử lí hội thoại của nhân viên",
                  items: given.map((r) => ({ key: r.key, name: r.name, value: r.handled })),
                }}
              />
              <Table<AssignmentRow & Line>
                first={first}
                columns={shownColumns(ASSIGNMENT_COLUMNS, hidden.assignment)}
                total={given.length > 0 ? givenTotal : null}
                rows={given}
                empty={stats.isPending ? "Đang tải…" : who === "teams" ? "Chưa có nhóm nào." : "Chưa có nhân viên nào được chia hội thoại."}
              />
            </>
          )}
        </div>
      )}
    </div>
  );
}

function shownColumns<R>(columns: Column<R>[], hidden: string[]) {
  return columns.filter((c) => !hidden.includes(c.key));
}

type Bar = { key: string; name: string; value: number };

/** "Biểu đồ chăm sóc theo nhân viên" (bars, one measure at a time) and the pie of shares. */
function Charts({ pending, bars, pie }: { pending: boolean; bars: [string, Bar[]][]; pie: { title: string; items: Bar[] } }) {
  const [mode, setMode] = useState(0);
  const [measure, items] = bars[mode] ?? bars[0];
  // Colour by place, most first; "Khác" stays grey.
  const slices: Slice[] = slicesOf(
    [...pie.items]
      .filter((i) => i.value > 0)
      .sort((a, b) => b.value - a.value)
      .map((i, n) => ({ ...i, color: PALETTE[n % PALETTE.length] })),
    "nhân viên",
    PALETTE.length - 1,
  );
  return (
    <section className="grid gap-4 border-b border-slate-200 bg-[#eef0f3] px-5 pb-5 lg:grid-cols-2">
      <div className="rounded-md bg-white p-4 shadow-sm">
        <div className="mb-3 flex items-center gap-3">
          <h2 className="text-base font-semibold text-zinc-800">Biểu đồ chăm sóc theo nhân viên</h2>
          <div className="ml-auto flex overflow-hidden rounded border border-slate-300" role="group" aria-label="Số liệu của biểu đồ">
            {bars.map(([label], i) => (
              <button key={label} onClick={() => setMode(i)} aria-pressed={mode === i} className={cn("h-8 px-3 text-[13px]", mode === i ? "bg-[#1677ff] text-white" : "hover:bg-slate-50")}>
                {label}
              </button>
            ))}
          </div>
        </div>
        {pending ? <p className="py-16 text-center text-slate-500">Đang tải…</p> : <Bars items={items} measure={measure} />}
      </div>
      <div className="rounded-md bg-white p-4 shadow-sm">
        {pending ? (
          <p className="py-16 text-center text-slate-500">Đang tải…</p>
        ) : (
          <LabelPie slices={slices} title={pie.title} empty="Chưa có số liệu trong khoảng thời gian này." />
        )}
      </div>
    </section>
  );
}

/** Horizontal bars, most first, the number at the end of each; hovering a line tells it in full. */
function Bars({ items, measure }: { items: Bar[]; measure: string }) {
  const sorted = [...items].sort((a, b) => b.value - a.value || a.name.localeCompare(b.name, "vi"));
  const max = Math.max(1, ...sorted.map((i) => i.value));
  if (sorted.every((i) => i.value === 0)) return <p className="flex h-60 items-center justify-center text-slate-500">Chưa có số liệu trong khoảng thời gian này.</p>;
  return (
    <ul className="max-h-72 space-y-1.5 overflow-y-auto pr-1" aria-label={`${measure} theo nhân viên`}>
      {sorted.map((i) => (
        <li key={i.key} title={`${i.name}: ${count(i.value) || 0} ${measure.toLowerCase()}`} className="group flex items-center gap-3 rounded px-1 hover:bg-slate-50">
          <span className="w-36 shrink-0 truncate text-[13px] text-zinc-700">{i.name}</span>
          <span className="flex h-5 min-w-0 flex-1 items-center gap-2">
            <span className="h-full rounded-r" style={{ width: `${(i.value / max) * 100}%`, minWidth: i.value > 0 ? 2 : 0, background: BAR }} />
            <span className="shrink-0 text-xs text-zinc-700 tabular-nums">{count(i.value) || "0"}</span>
          </span>
        </li>
      ))}
    </ul>
  );
}

/** The table: two header rows (the groups, then the columns), "Tổng" first. */
function Table<R extends Line>({ first, columns, total, rows, empty }: { first: string; columns: Column<R>[]; total: R | null; rows: R[]; empty: string }) {
  const groups = groupsOf(columns);
  const line = (r: R, isTotal: boolean) => (
    <tr key={r.key} className={cn("h-[52px]", isTotal ? "bg-[#f5f6f8] font-semibold" : "hover:bg-slate-50")}>
      <td className={cn("sticky left-0 z-10 border border-slate-200 px-3 text-left", isTotal ? "bg-[#f5f6f8]" : "bg-white font-normal")}>
        {isTotal ? (
          r.name
        ) : (
          <div className="flex items-center gap-2">
            <span
              className={cn(
                "flex size-9 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white",
                r.avatar === null ? "bg-violet-400" : avatarColor(r.avatar),
              )}
            >
              {initials(r.name)}
            </span>
            <span className="truncate">{r.name}</span>
          </div>
        )}
      </td>
      {columns.map((c) => (
        <td key={c.key} className="border border-slate-200 px-3 whitespace-nowrap text-[#1a9bb3]">
          {c.cell(r)}
        </td>
      ))}
    </tr>
  );
  return (
    <div className="overflow-x-auto">
      <table className="w-full border-collapse">
        <thead className="text-[13px] font-semibold text-zinc-800">
          <tr>
            <th rowSpan={2} className="sticky left-0 z-10 w-[22%] min-w-60 border border-slate-200 bg-[#fafbfc] px-4 py-2">
              {first}
            </th>
            {groups.map(([g, n], i) => (
              <th key={`${g}-${i}`} colSpan={n} className={cn("border border-slate-200 px-3 py-2.5", GROUP_LOOK[g].head)}>
                {GROUP_LABEL[g]}
              </th>
            ))}
          </tr>
          <tr>
            {columns.map((c) => (
              <th key={c.key} title={c.hint} className={cn("min-w-28 border border-slate-200 px-3 py-2 leading-snug", GROUP_LOOK[c.group].cell)}>
                {c.label}
              </th>
            ))}
          </tr>
        </thead>
        <tbody className="text-center tabular-nums">
          {total && line(total, true)}
          {rows.map((r) => line(r, false))}
          {rows.length === 0 && (
            <tr>
              <td colSpan={columns.length + 1} className="border border-slate-200 px-4 py-8 text-left text-slate-500">
                {empty}
              </td>
            </tr>
          )}
        </tbody>
      </table>
    </div>
  );
}

type Named = Pick<Column<never>, "key" | "label" | "long" | "group">;

/** "Tùy chỉnh hiển thị", like Vpage: the first column always stays; nothing changes before "Lưu". */
function ColumnsDialog({
  columns,
  first,
  hidden,
  onClose,
  onSave,
}: {
  columns: Named[];
  first: string;
  hidden: string[];
  onClose: () => void;
  onSave: (hidden: string[]) => void;
}) {
  const [off, setOff] = useState<string[]>(hidden);
  const [q, setQ] = useState("");
  const name = (c: Named) => c.long ?? c.label;
  const wanted = fold(q.trim());
  const found = columns.filter((c) => fold(`${GROUP_LABEL[c.group]} ${name(c)}`).includes(wanted));
  const allOn = off.length === 0;
  const flip = (k: string) => setOff(off.includes(k) ? off.filter((x) => x !== k) : [...off, k]);
  const row = "flex items-center gap-2.5 rounded bg-[#f1f7fe] px-2 py-1.5";
  return (
    <Dialog title="Tùy chỉnh hiển thị" onClose={onClose}>
      <div className="p-5">
        <div className="mb-3 flex items-center gap-3">
          <input
            type="checkbox"
            checked={allOn}
            onChange={() => setOff(allOn ? columns.map((c) => c.key) : [])}
            title={allOn ? "Bỏ chọn tất cả" : "Chọn tất cả"}
            className="size-4 accent-[#1677ff]"
          />
          <label className="flex h-9 flex-1 items-center rounded-md border border-slate-300 px-3 focus-within:border-[#1677ff]">
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm kiếm tên cột" className="w-full outline-none" />
            <Search className="size-4 text-slate-400" />
          </label>
        </div>
        <div className="max-h-96 space-y-1 overflow-y-auto">
          {(!wanted || fold(first).includes(wanted)) && (
            <label className={cn(row, "text-zinc-700")}>
              <input type="checkbox" checked disabled className="size-4 accent-[#1677ff] opacity-50" />
              {first}
            </label>
          )}
          {found.map((c) => (
            <label key={c.key} className={cn(row, "cursor-pointer")}>
              <input type="checkbox" checked={!off.includes(c.key)} onChange={() => flip(c.key)} className="size-4 accent-[#1677ff]" />
              <span>
                <span className="text-slate-500">{GROUP_LABEL[c.group]} · </span>
                {name(c)}
              </span>
            </label>
          ))}
          {found.length === 0 && <p className="px-2 py-3 text-slate-500">Không có cột nào.</p>}
        </div>
        <div className="mt-6 flex items-center justify-between">
          <button onClick={() => setOff([])} className="h-10 rounded-md border border-slate-300 bg-slate-50 px-4 font-medium hover:bg-slate-100">
            Quay về mặc định
          </button>
          <button onClick={() => onSave(off)} className="flex h-10 items-center gap-2 rounded-md bg-[#4caf50] px-5 font-medium text-white hover:bg-[#43a047]">
            <Save className="size-4" />
            Lưu
          </button>
        </div>
      </div>
    </Dialog>
  );
}
