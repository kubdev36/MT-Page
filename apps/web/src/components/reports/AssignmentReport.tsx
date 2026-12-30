"use client";

import { useQuery } from "@tanstack/react-query";
import { ChevronDown, CircleHelp, Download, Save, Search } from "lucide-react";
import { useState, useSyncExternalStore } from "react";
import { Dialog } from "@/components/settings/Dialog";
import { Menu, MenuItem } from "@/components/settings/Menu";
import { api, type AssignmentStat, HttpError } from "@/lib/api";
import { useAssignmentMe, vietnamDay } from "@/lib/assignment";
import { toCsv } from "@/lib/csv";
import { avatarColor, initials } from "@/lib/format";
import { pageName, workPages } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { DateRangePicker } from "./DateRangePicker";

type Key = keyof AssignmentStat | "movedLimit";
type Group = "given" | "moved" | "now";
type Column = { key: Key; label: string; group: Group; hint?: string };

/** Like Vpage's Báo cáo > Nhân viên > Lịch sử nhận / chuyển hội thoại. */
const COLUMNS: Column[] = [
  { key: "newCustomers", label: "Khách hàng mới", group: "given", hint: "Khách nhắn lần đầu trong khoảng thời gian đã chọn" },
  { key: "fromOthers", label: "Nhận từ nhân viên khác", group: "given", hint: "Hội thoại được chuyển từ một nhân viên khác sang" },
  {
    key: "assigned",
    label: "Tổng",
    group: "given",
    hint: "Số hội thoại được chia trong khoảng thời gian, kể cả hội thoại sau đó đã bị chuyển đi. Một hội thoại được chia lại cho cùng người chỉ tính một lần.",
  },
  { key: "movedOffline", label: "Do nhân viên offline / ngoài ca làm việc", group: "moved", hint: "Hệ thống chuyển đi vì nhân viên không online, ngừng nhận, ngoài giờ hoặc bị khóa" },
  { key: "movedLate", label: "Do quá thời gian không xử lý", group: "moved", hint: "Hệ thống chuyển đi vì quá thời gian chưa trả lời (cài đặt chia hội thoại)" },
  {
    key: "movedLimit",
    label: "Do đạt giới hạn số hội thoại chưa xử lý",
    group: "moved",
    hint: "MTMPage không chuyển hội thoại vì giới hạn: giới hạn chỉ dừng chia thêm cho nhân viên đó, nên cột này luôn trống",
  },
  { key: "movedManual", label: "Quản lý chuyển thủ công", group: "moved", hint: "Người quản lý chia lại, hoặc nhân viên tự chuyển cho người khác" },
  { key: "holding", label: "Đang phụ trách", group: "now", hint: "Số hội thoại đang là của nhân viên lúc này" },
  { key: "processing", label: "Đang xử lý", group: "now", hint: "Đang phụ trách, đã đọc, khách đang chờ trả lời" },
  { key: "unhandled", label: "Chưa xử lý", group: "now", hint: "Đang phụ trách và chưa đọc" },
];

const GROUPS: Record<Group, { label: string; head: string; bg: string; cell: string }> = {
  given: { label: "Đã chia", head: "bg-[#eef6fd] text-[#1a9bb3]", bg: "bg-[#eef6fd]", cell: "text-[#1a9bb3]" },
  moved: { label: "Đã chuyển", head: "bg-[#fff7e9] text-[#ec8a35]", bg: "bg-[#fff7e9]", cell: "text-[#ec8a35]" },
  now: { label: "Trạng thái", head: "bg-[#f2f0fd] text-[#8b7bd8]", bg: "bg-[#f2f0fd]", cell: "text-[#1a9bb3]" },
};

/** Number colours as in Vpage: green for what came in, teal for totals, orange for what went or waits. */
const NUMBER: Partial<Record<Key, string>> = {
  newCustomers: "text-[#4caf50]",
  fromOthers: "text-[#4caf50]",
  processing: "text-[#4caf50]",
  unhandled: "text-[#ec8a35]",
};

const HIDDEN_KEY = "mtm.report.assignment.hidden";

// The columns hidden ("Tùy chỉnh cột"), kept in this browser. Read as an outside store: none on the server, so the
// page renders the same there and then reads what was saved; another tab changing it is seen too.
const hiddenListeners = new Set<() => void>();
const onHidden = (changed: () => void) => {
  hiddenListeners.add(changed);
  window.addEventListener("storage", changed);
  return () => {
    hiddenListeners.delete(changed);
    window.removeEventListener("storage", changed);
  };
};
const NO_HIDDEN: Key[] = [];
let hiddenRead: { raw: string | null; keys: Key[] } = { raw: null, keys: NO_HIDDEN };
/** The same array while what is saved is the same: useSyncExternalStore compares them. */
function hiddenNow(): Key[] {
  const raw = localStorage.getItem(HIDDEN_KEY);
  if (raw !== hiddenRead.raw) {
    let keys = NO_HIDDEN;
    try {
      const parsed: unknown = JSON.parse(raw ?? "[]");
      if (Array.isArray(parsed)) keys = parsed.filter((k): k is Key => typeof k === "string");
    } catch {
      // Nothing usable saved.
    }
    hiddenRead = { raw, keys };
  }
  return hiddenRead.keys;
}
const useHidden = () => useSyncExternalStore(onHidden, hiddenNow, () => NO_HIDDEN);
function saveHidden(next: Key[]) {
  localStorage.setItem(HIDDEN_KEY, JSON.stringify(next));
  hiddenListeners.forEach((l) => l());
}
const format = new Intl.NumberFormat("vi-VN");
/** 0 for a column the API does not send (an older backend). */
const value = (r: AssignmentStat, k: Key) => (k === "movedLimit" ? 0 : Number(r[k] ?? 0) || 0);
const show = (n: number) => (n === 0 ? "" : format.format(n));

export function AssignmentReport() {
  const me = useAssignmentMe();
  // Vpage opens on the current month.
  const [draft, setDraft] = useState({ from: `${vietnamDay().slice(0, 8)}01`, to: vietnamDay(), channels: workPages() });
  const [applied, setApplied] = useState(draft);
  const [who, setWho] = useState<"staff" | "teams">("staff");
  const hidden = useHidden();
  const [choosing, setChoosing] = useState(false);

  // Always the pages asked for: without them the server counts every connected page, not only the chosen ones.
  const stats = useQuery({
    queryKey: qk.assignmentStats(applied.from, applied.to, applied.channels.join(",")),
    queryFn: () => api.assignmentStats(applied.from, applied.to, applied.channels),
    enabled: applied.channels.length > 0,
    retry: (n, e) => !(e instanceof HttpError && e.status >= 400 && e.status < 500) && n < 2,
  });
  const teams = stats.data?.teams ?? [];
  const rows = (who === "teams" ? teams : stats.data?.staff) ?? [];
  const columns = COLUMNS.filter((c) => LOCKED.includes(c.key) || !hidden.includes(c.key));
  const groups = (Object.keys(GROUPS) as Group[]).map((g) => [g, columns.filter((c) => c.group === g).length] as const).filter(([, n]) => n > 0);
  const refused = stats.error instanceof HttpError && stats.error.status >= 400 && stats.error.status < 500 ? stats.error.message : null;
  const badRange = draft.from === "" || draft.to === "" || draft.from > draft.to;

  const exportCsv = () => {
    const head = [who === "teams" ? "Nhóm" : "Nhân viên", ...columns.map((c) => `${GROUPS[c.group].label} - ${c.label}`)];
    const lines = rows.map((r) => [label(r), ...columns.map((c) => String(value(r, c.key)))]);
    // toCsv: a name starting with = + - @ must not run as a formula in Excel.
    const url = URL.createObjectURL(new Blob([toCsv([head, ...lines])], { type: "text/csv;charset=utf-8" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `lich-su-nhan-chuyen-hoi-thoai_${applied.from}_${applied.to}.csv`;
    a.click();
    URL.revokeObjectURL(url);
  };

  return (
    <div className="flex min-h-full flex-col text-sm">
      <div className="flex flex-wrap items-center justify-end gap-3 px-5 pt-4">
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

      <div className="flex items-center gap-3 px-5 py-4">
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
              disabled={rows.length === 0}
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
        {(me?.mode === "team" || teams.length > 0) && (
          <div className="flex overflow-hidden rounded border border-slate-300 bg-white">
            {(
              [
                ["staff", "Theo nhân viên"],
                ["teams", "Theo nhóm"],
              ] as const
            ).map(([k, l]) => (
              <button key={k} onClick={() => setWho(k)} className={cn("h-9 px-3", who === k ? "bg-[#1677ff] text-white" : "hover:bg-slate-50")}>
                {l}
              </button>
            ))}
          </div>
        )}
        <button
          onClick={() => setChoosing(true)}
          title="Tùy chỉnh hiển thị"
          className="ml-auto flex size-10 items-center justify-center rounded border border-slate-300 bg-white text-[#ec8a35] hover:bg-slate-50"
        >
          <ColumnsIcon />
        </button>
      </div>
      {choosing && (
        <ColumnsDialog
          hidden={hidden}
          onClose={() => setChoosing(false)}
          onSave={(next) => {
            saveHidden(next);
            setChoosing(false);
          }}
        />
      )}

      {refused ? (
        <p className="mx-5 rounded-md bg-amber-50 px-4 py-3 text-amber-800">{refused}</p>
      ) : stats.error ? (
        <p className="mx-5 rounded-md bg-red-50 px-4 py-3 text-red-700">Chưa tải được báo cáo. Hãy thử lại.</p>
      ) : (
        <div className={cn("overflow-x-auto border-t border-slate-200 bg-white transition-opacity", stats.isFetching && "opacity-60")}>
          <table className="w-full border-collapse">
            <thead className="text-[13px] font-semibold text-zinc-800">
              <tr>
                <th rowSpan={2} className="w-[22%] min-w-60 border border-slate-200 bg-[#fafbfc] px-4 py-2">
                  {who === "teams" ? "Nhóm" : "Nhân viên"}
                </th>
                {groups.map(([g, n]) => (
                  <th key={g} colSpan={n} className={cn("border border-slate-200 px-3 py-2.5", GROUPS[g].head)}>
                    {GROUPS[g].label}
                  </th>
                ))}
              </tr>
              <tr>
                {columns.map((c) => (
                  <th key={c.key} title={c.hint} className={cn("border border-slate-200 px-3 py-2 leading-snug", GROUPS[c.group].bg)}>
                    {c.label}
                    {c.key === "assigned" && <CircleHelp className="mx-auto mt-0.5 size-3.5 text-slate-500" />}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody className="text-center font-semibold tabular-nums">
              {rows.map((r) => (
                <tr key={r.id} className="h-[52px] hover:bg-slate-50">
                  <td className="border border-slate-200 px-3 text-left font-normal">
                    <div className="flex items-center gap-2">
                      <span
                        className={cn(
                          "flex size-9 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white",
                          who === "teams" ? "bg-violet-400" : avatarColor(r.username ?? String(r.id)),
                        )}
                      >
                        {initials(r.name)}
                      </span>
                      <span className="truncate">{label(r)}</span>
                    </div>
                  </td>
                  {columns.map((c) => (
                    <td key={c.key} className={cn("border border-slate-200 px-3", NUMBER[c.key] ?? GROUPS[c.group].cell)}>
                      {show(value(r, c.key))}
                    </td>
                  ))}
                </tr>
              ))}
              {rows.length === 0 && (
                <tr>
                  <td colSpan={columns.length + 1} className="border border-slate-200 px-4 py-8 font-normal text-slate-500">
                    {stats.isPending ? "Đang tải…" : who === "teams" ? "Chưa có nhóm nào." : "Chưa có nhân viên nào được chia hội thoại."}
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
}

/** "Lý Thị Đẹp - NV2221", as Vpage shows staff. */
function label(r: AssignmentStat) {
  return r.username ? `${r.name} - ${r.username}` : r.name;
}

/** The label on the border of an outlined box, like Vpage's filters. */
function Legend({ children }: { children: React.ReactNode }) {
  return <span className="pointer-events-none absolute -top-2 left-2 z-10 bg-[#eef0f3] px-1 text-xs leading-none text-slate-500">{children}</span>;
}

/** "Tùy chỉnh hiển thị", like Vpage: Nhân viên and Khách hàng mới always stay; nothing changes before "Lưu". */
const LOCKED: Key[] = ["newCustomers"];

function ColumnsDialog({ hidden, onClose, onSave }: { hidden: Key[]; onClose: () => void; onSave: (hidden: Key[]) => void }) {
  const [off, setOff] = useState<Key[]>(hidden);
  const [q, setQ] = useState("");
  const free = COLUMNS.filter((c) => !LOCKED.includes(c.key));
  const shown = COLUMNS.filter((c) => fold(c.label).includes(fold(q.trim())));
  const allOn = off.length === 0;
  const flip = (k: Key) => setOff(off.includes(k) ? off.filter((x) => x !== k) : [...off, k]);
  const row = "flex items-center gap-2.5 rounded bg-[#f1f7fe] px-2 py-1.5";
  return (
    <Dialog title="Tùy chỉnh hiển thị" onClose={onClose}>
      <div className="p-5">
        <div className="mb-3 flex items-center gap-3">
          <input
            type="checkbox"
            checked={allOn}
            onChange={() => setOff(allOn ? free.map((c) => c.key) : [])}
            title={allOn ? "Bỏ chọn tất cả" : "Chọn tất cả"}
            className="size-4 accent-[#1677ff]"
          />
          <label className="flex h-9 flex-1 items-center rounded-md border border-slate-300 px-3 focus-within:border-[#1677ff]">
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm kiếm tên cột" className="w-full outline-none" />
            <Search className="size-4 text-slate-400" />
          </label>
        </div>
        <div className="space-y-1">
          {!q.trim() || fold("Nhân viên").includes(fold(q.trim())) ? (
            <label className={cn(row, "text-zinc-700")}>
              <input type="checkbox" checked disabled className="size-4 accent-[#1677ff] opacity-50" />
              Nhân viên
            </label>
          ) : null}
          {shown.map((c) => {
            const locked = LOCKED.includes(c.key);
            return (
              <label key={c.key} className={cn(row, locked ? "text-zinc-700" : "cursor-pointer")}>
                <input
                  type="checkbox"
                  checked={locked || !off.includes(c.key)}
                  disabled={locked}
                  onChange={() => flip(c.key)}
                  className={cn("size-4 accent-[#1677ff]", locked && "opacity-50")}
                />
                {c.label}
              </label>
            );
          })}
          {shown.length === 0 && <p className="px-2 py-3 text-slate-500">Không có cột nào.</p>}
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

export function PagePicker({ picked, onPick }: { picked: string[]; onPick: (channels: string[]) => void }) {
  const flip = (c: string) => onPick(picked.includes(c) ? picked.filter((x) => x !== c) : [...picked, c]);
  return (
    <div className="relative">
      <Legend>Chọn page</Legend>
      <Menu
        className="flex h-10 min-w-40 items-center gap-2 rounded-md border border-slate-300 bg-white px-3"
        panelClassName="min-w-56"
        button={
          <>
            {picked.length === 0 ? "Chưa chọn page" : picked.length === 1 ? picked[0] : `${picked.length} pages đã chọn`}
            <ChevronDown className="ml-auto size-4" />
          </>
        }
      >
        {() => (
          <>
            <label className="flex cursor-pointer items-center gap-2 border-b border-slate-100 px-3 py-2 font-medium hover:bg-slate-50">
              <input type="checkbox" checked={picked.length === workPages().length} onChange={() => onPick(picked.length === workPages().length ? [] : workPages())} />
              Tất cả
            </label>
            {workPages().map((c) => (
              <label key={c} className="flex cursor-pointer items-center gap-2 px-3 py-2 hover:bg-slate-50">
                <input type="checkbox" checked={picked.includes(c)} onChange={() => flip(c)} />
                {pageName(c)}
              </label>
            ))}
          </>
        )}
      </Menu>
    </div>
  );
}

/** Vpage's column button: two orange bars. */
export function ColumnsIcon() {
  return (
    <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden>
      <rect x="2.5" y="2" width="4" height="12" rx="1" />
      <rect x="9.5" y="2" width="4" height="12" rx="1" />
    </svg>
  );
}
