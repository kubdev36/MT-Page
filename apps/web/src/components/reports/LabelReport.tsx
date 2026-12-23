"use client";

import { useQuery } from "@tanstack/react-query";
import { Check, ChevronDown, CircleHelp, Download, Save, Search } from "lucide-react";
import { useState } from "react";
import { LabelChip } from "@/components/LabelChip";
import { Dialog } from "@/components/settings/Dialog";
import { Menu, MenuItem } from "@/components/settings/Menu";
import { api, HttpError, type LabelReportKind, type LabelReportRow } from "@/lib/api";
import { vietnamDay } from "@/lib/assignment";
import { addDays, chosenRows, dayHeads, reportCsv, shownDays, summary } from "@/lib/label-report";
import { useLabels } from "@/lib/labels";
import { pageName, workPages } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { DateRangePicker } from "./DateRangePicker";
import { LabelPie, slicesOf } from "./LabelPie";

const TABS: [LabelReportKind, string][] = [
  ["usage", "Nhãn hội thoại"],
  ["history", "Lịch sử gắn gỡ nhãn"],
];
type Scope = "page" | "business";
const SCOPES: [Scope, string][] = [
  ["page", "Theo từng page"],
  ["business", "Theo doanh nghiệp"],
];
const DELETED = { background: "#e2e8f0", color: "#475569" };
const number = new Intl.NumberFormat("vi-VN");
const show = (n: number) => (n === 0 ? "" : number.format(n));

/**
 * Báo cáo > Nhãn hội thoại, like Vpage's. "Nhãn hội thoại": the labels the conversations have, on the day of
 * their last message. "Lịch sử gắn gỡ nhãn": each time a label was added or removed. "Theo từng page" counts one
 * page, "Theo doanh nghiệp" every page, of one group of labels or all.
 */
export function LabelReport() {
  const [kind, setKind] = useState<LabelReportKind>("usage");
  const [scope, setScope] = useState<Scope>("business");
  // Vpage opens on the current month.
  const [draft, setDraft] = useState({ from: `${vietnamDay().slice(0, 8)}01`, to: vietnamDay(), channel: workPages()[0], group: null as number | null });
  const [applied, setApplied] = useState(draft);
  const [chosen, setChosen] = useState<number[]>([]);
  // "Tùy chỉnh hiển thị": the days hidden, by date, so another range keeps them hidden where it has them.
  const [hiddenDays, setHiddenDays] = useState<string[]>([]);
  const [choosing, setChoosing] = useState(false);
  const labels = useLabels();

  const channels = scope === "page" ? [applied.channel] : undefined;
  const group = scope === "business" ? (applied.group ?? undefined) : undefined;
  const report = useQuery({
    queryKey: qk.labelReport(kind, applied.from, applied.to, channels?.join(",") ?? "", group === undefined ? "" : String(group)),
    queryFn: () => api.labelReport(kind, applied.from, applied.to, channels, group),
    retry: (n, e) => !(e instanceof HttpError && e.status >= 400 && e.status < 500) && n < 2,
  });
  const refused = report.error instanceof HttpError && report.error.status >= 400 && report.error.status < 500 ? report.error.message : null;
  const days = report.data?.days ?? 0;
  const allRows = report.data?.rows ?? [];
  const rows = chosenRows(allRows, chosen);
  const totals = summary(report.data, kind);
  const shown = shownDays(applied.from, days, hiddenDays);
  const heads = dayHeads(applied.from, days);
  const badRange = draft.from === "" || draft.to === "" || draft.from > draft.to;

  // A label in the colours of its settings; a deleted one (history) in grey.
  const look = (r: LabelReportRow) => {
    const l = labels.ids.get(r.labelId);
    return l ? { name: r.name, background: l.background, color: l.color } : { name: r.groupId === null ? `${r.name} (đã xóa)` : r.name, ...DELETED };
  };
  const slices = slicesOf(allRows.map((r) => ({ key: String(r.labelId), name: look(r).name, value: r.total, color: look(r).background })));

  const exportCsv = () => {
    const url = URL.createObjectURL(new Blob([reportCsv(rows, applied.from, shown, kind)], { type: "text/csv;charset=utf-8" }));
    const a = document.createElement("a");
    a.href = url;
    a.download = `${kind === "usage" ? "nhan-hoi-thoai" : "lich-su-gan-go-nhan"}_${applied.from}_${applied.to}.csv`;
    a.click();
    URL.revokeObjectURL(url);
  };
  const changeKind = (k: LabelReportKind) => {
    setKind(k);
    setChosen([]);
  };
  const changeScope = (s: Scope) => {
    setScope(s);
    setChosen([]);
  };

  return (
    <div className="flex min-h-full flex-col bg-white text-sm">
      <nav className="flex border-b border-slate-200 px-2">
        {TABS.map(([k, l]) => (
          <button
            key={k}
            onClick={() => changeKind(k)}
            aria-pressed={kind === k}
            className={cn("-mb-px border-b-2 px-4 py-3", kind === k ? "border-[#1677ff] text-[#1677ff]" : "border-transparent text-zinc-700 hover:text-[#1677ff]")}
          >
            {l}
          </button>
        ))}
      </nav>
      <nav className="flex border-b border-slate-200">
        {SCOPES.map(([s, l]) => (
          <button
            key={s}
            onClick={() => changeScope(s)}
            aria-pressed={scope === s}
            className={cn("-mb-px border-b-2 px-4 py-3", scope === s ? "border-[#e8476b] bg-slate-100 font-medium text-zinc-900" : "border-transparent text-zinc-600 hover:bg-slate-50")}
          >
            {l}
          </button>
        ))}
      </nav>

      <div className="bg-[#eef0f3]">
        <div className="flex flex-wrap items-center justify-end gap-3 px-5 pt-5">
          {scope === "page" ? (
            <Picker
              legend="Chọn page"
              value={draft.channel}
              options={workPages().map((c) => [c, pageName(c)])}
              onChange={(channel) => setDraft({ ...draft, channel })}
            />
          ) : (
            <Picker
              legend="Chọn nhóm"
              value={draft.group === null ? "" : String(draft.group)}
              options={[["", "Tất cả nhóm nhãn"], ...labels.groups.map((g): [string, string] => [String(g.id), g.name])]}
              onChange={(g) => setDraft({ ...draft, group: g === "" ? null : Number(g) })}
            />
          )}
          <DateRangePicker
            legend={kind === "usage" ? "Thời gian tương tác cuối" : "Thời gian gắn gỡ nhãn"}
            from={draft.from}
            to={draft.to}
            onChange={(from, to) => setDraft({ ...draft, from, to })}
          />
          <button
            onClick={() => {
              setApplied(draft);
              setChosen([]);
            }}
            disabled={badRange}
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
          <button
            onClick={() => setChoosing(true)}
            title="Tùy chỉnh hiển thị"
            className="ml-auto flex size-10 items-center justify-center rounded border border-slate-300 bg-white text-[#ec8a35] hover:bg-slate-50"
          >
            <ColumnsIcon />
          </button>
        </div>
      </div>
      {choosing && (
        <ColumnsDialog
          days={heads.map((label, i) => ({ date: addDays(applied.from, i), label }))}
          hidden={hiddenDays}
          onClose={() => setChoosing(false)}
          onSave={(next) => {
            setHiddenDays(next);
            setChoosing(false);
          }}
        />
      )}

      {refused ? (
        <p className="m-5 rounded-md bg-amber-50 px-4 py-3 text-amber-800">{refused}</p>
      ) : report.error ? (
        <p className="m-5 rounded-md bg-red-50 px-4 py-3 text-red-700">Chưa tải được báo cáo. Hãy thử lại.</p>
      ) : (
        <div className={cn("transition-opacity", report.isFetching && "opacity-60")}>
          <section className="flex flex-wrap gap-6 border-b border-slate-200 px-8 py-6">
            <div className="w-[34%] min-w-72 divide-y divide-slate-300">
              <Total icon="tag" lines={[["Tổng số nhãn sử dụng", totals.used, "Số nhãn được tính ít nhất một lần trong khoảng thời gian"]]} />
              <Total
                icon="check"
                lines={
                  kind === "usage"
                    ? [["Số lần gắn nhãn", totals.added, "Tổng số nhãn đang gắn trên các hội thoại có tin nhắn cuối trong khoảng thời gian"]]
                    : [
                        ["Số lần gắn nhãn", totals.added, "Số lần nhân viên gắn nhãn trong khoảng thời gian"],
                        ["Số lần gỡ nhãn", totals.removed, "Số lần nhân viên gỡ nhãn trong khoảng thời gian"],
                      ]
                }
              />
            </div>
            {report.isPending ? <p className="flex-1 py-16 text-center text-slate-500">Đang tải…</p> : <LabelPie slices={slices} title="Biểu đồ sử dụng nhãn hội thoại" />}
          </section>

          <div className="px-5 py-4">
            <TagPicker rows={allRows} chosen={chosen} onChange={setChosen} look={look} />
          </div>
          <div className="overflow-x-auto">
            <table className="w-full border-collapse">
              <thead className="bg-[#f5f6f8] text-[13px] font-semibold text-zinc-800">
                <tr>
                  <th className="sticky left-0 z-10 min-w-56 border border-slate-200 bg-[#f5f6f8] px-4 py-2.5">Chi tiết nhãn</th>
                  <th className="min-w-20 border border-slate-200 px-3 py-2.5">Tổng</th>
                  {shown.map((i) => (
                    <th key={i} className="min-w-16 border border-slate-200 px-2 py-2.5 tabular-nums">
                      {heads[i]}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody className="text-center tabular-nums">
                {rows.map((r) => (
                  <tr key={r.labelId} className="hover:bg-slate-50">
                    <td className="sticky left-0 z-10 border border-slate-200 bg-white px-3 py-2">
                      <LabelChip label={look(r)} className="max-w-52 px-2 py-0.5 text-xs" />
                    </td>
                    <td className="border border-slate-200 px-3 py-2">
                      <b>{number.format(r.total)}</b>
                      {kind === "history" && (
                        <>
                          <span className="block text-xs text-[#4caf50]" title="Số lần gắn">
                            {number.format(r.added)}
                          </span>
                          <span className="block text-xs text-[#e8476b]" title="Số lần gỡ">
                            {number.format(r.removed)}
                          </span>
                        </>
                      )}
                    </td>
                    {shown.map((i) => (
                      <td key={i} className="border border-slate-200 px-2 py-2">
                        {show(r.byDay[i] ?? 0)}
                      </td>
                    ))}
                  </tr>
                ))}
                {rows.length === 0 && (
                  <tr>
                    <td colSpan={2 + shown.length} className="border border-slate-200 px-4 py-8 text-left text-slate-500">
                      {report.isPending ? "Đang tải…" : "Không có nhãn nào trong khoảng thời gian này."}
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  );
}

/** A box of totals, with Vpage's icon on the left. */
function Total({ icon, lines }: { icon: "tag" | "check"; lines: [string, number, string][] }) {
  return (
    <div className="flex items-center gap-8 py-6">
      {icon === "tag" ? (
        <svg viewBox="0 0 64 64" className="size-16 shrink-0 text-[#4caf50]" aria-hidden>
          <path fill="currentColor" d="M6 6h26l26 26-26 26L6 32z" />
          <circle cx="18" cy="18" r="4" fill="#fff" />
        </svg>
      ) : (
        <span className="flex size-16 shrink-0 items-center justify-center rounded-full bg-[#1677ff] text-white">
          <Check className="size-9" strokeWidth={3} />
        </span>
      )}
      <div className="space-y-2">
        {lines.map(([label, n, hint]) => (
          <p key={label} className="flex items-center gap-1.5 text-[15px]">
            <span title={hint}>
              <CircleHelp className="size-4 text-zinc-700" />
            </span>
            {label}: <b className="tabular-nums">{number.format(n)}</b>
          </p>
        ))}
      </div>
    </div>
  );
}

/** A select in Vpage's outlined box. */
function Picker({ legend, value, options, onChange }: { legend: string; value: string; options: [string, string][]; onChange: (v: string) => void }) {
  return (
    <label className="relative">
      <span className="pointer-events-none absolute -top-2 left-2 z-10 bg-[#eef0f3] px-1 text-xs leading-none text-slate-500">{legend}</span>
      <select value={value} onChange={(e) => onChange(e.target.value)} className="h-10 min-w-44 rounded-md border border-slate-300 bg-white px-3 outline-none focus:border-[#1677ff]">
        {options.map(([v, l]) => (
          <option key={v} value={v}>
            {l}
          </option>
        ))}
      </select>
    </label>
  );
}

/** "Chọn tags": the table shows only the labels ticked here; none ticked = all. */
function TagPicker({
  rows,
  chosen,
  onChange,
  look,
}: {
  rows: LabelReportRow[];
  chosen: number[];
  onChange: (ids: number[]) => void;
  look: (r: LabelReportRow) => { name: string; background: string; color: string };
}) {
  const [q, setQ] = useState("");
  const found = rows.filter((r) => fold(r.name).includes(fold(q.trim())));
  const flip = (id: number) => onChange(chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id]);
  return (
    <Menu
      className="flex h-10 min-w-36 items-center gap-2 rounded-md border border-slate-300 bg-white px-3 text-zinc-600 hover:bg-slate-50"
      panelClassName="w-72"
      button={
        <>
          {chosen.length === 0 ? "Chọn tags" : `${chosen.length} nhãn đã chọn`}
          <ChevronDown className="ml-auto size-4" />
        </>
      }
    >
      {() => (
        <>
          <label className="mx-2 mb-1 flex h-9 items-center rounded-md border border-slate-300 px-2 focus-within:border-[#1677ff]">
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm nhãn" className="w-full outline-none" />
            <Search className="size-4 text-slate-400" />
          </label>
          {chosen.length > 0 && (
            <button onClick={() => onChange([])} className="w-full px-3 py-1.5 text-left text-[#1677ff] hover:bg-slate-50">
              Bỏ chọn tất cả
            </button>
          )}
          <div className="max-h-72 overflow-y-auto">
            {found.map((r) => (
              <label key={r.labelId} className="flex cursor-pointer items-center gap-2 px-3 py-1.5 hover:bg-slate-50">
                <input type="checkbox" checked={chosen.includes(r.labelId)} onChange={() => flip(r.labelId)} className="size-4 accent-[#1677ff]" />
                <LabelChip label={look(r)} />
              </label>
            ))}
            {found.length === 0 && <p className="px-3 py-2 text-slate-500">Không có nhãn nào.</p>}
          </div>
        </>
      )}
    </Menu>
  );
}

/**
 * "Tùy chỉnh hiển thị", like Vpage: Chi tiết nhãn and Tổng always stay, each day can be hidden; nothing changes
 * before "Lưu". `hidden`: dates "YYYY-MM-DD".
 */
function ColumnsDialog({
  days,
  hidden,
  onClose,
  onSave,
}: {
  days: { date: string; label: string }[];
  hidden: string[];
  onClose: () => void;
  onSave: (hidden: string[]) => void;
}) {
  const [off, setOff] = useState<string[]>(hidden);
  const [q, setQ] = useState("");
  const wanted = fold(q.trim());
  const matches = (label: string) => fold(label).includes(wanted);
  const found = days.filter((d) => matches(d.label));
  const allOn = days.every((d) => !off.includes(d.date));
  const flip = (date: string) => setOff(off.includes(date) ? off.filter((x) => x !== date) : [...off, date]);
  const row = "flex items-center gap-2.5 rounded bg-[#f1f7fe] px-2 py-1.5";
  return (
    <Dialog title="Tùy chỉnh hiển thị" onClose={onClose}>
      <div className="p-5">
        <div className="mb-3 flex items-center gap-3">
          <input
            type="checkbox"
            checked={allOn}
            onChange={() => setOff(allOn ? days.map((d) => d.date) : [])}
            title={allOn ? "Bỏ chọn tất cả" : "Chọn tất cả"}
            aria-label="Chọn tất cả"
            className="size-4 accent-[#1677ff]"
          />
          <label className="flex h-9 flex-1 items-center rounded-md border border-slate-300 px-3 focus-within:border-[#1677ff]">
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm kiếm tên cột" className="w-full outline-none" />
            <Search className="size-4 text-slate-400" />
          </label>
        </div>
        <div className="max-h-[55vh] space-y-1 overflow-y-auto pr-1">
          {["Chi tiết nhãn", "Tổng"].filter(matches).map((label) => (
            <label key={label} className={cn(row, "text-zinc-700")}>
              <input type="checkbox" checked disabled className="size-4 accent-[#1677ff] opacity-50" />
              {label}
            </label>
          ))}
          {found.map((d) => (
            <label key={d.date} className={cn(row, "cursor-pointer tabular-nums")}>
              <input type="checkbox" checked={!off.includes(d.date)} onChange={() => flip(d.date)} className="size-4 accent-[#1677ff]" />
              {d.label}
            </label>
          ))}
          {found.length === 0 && !["Chi tiết nhãn", "Tổng"].some(matches) && <p className="px-2 py-3 text-slate-500">Không có cột nào.</p>}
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

/** Vpage's column button: two orange bars. */
function ColumnsIcon() {
  return (
    <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden>
      <rect x="2.5" y="2" width="4" height="12" rx="1" />
      <rect x="9.5" y="2" width="4" height="12" rx="1" />
    </svg>
  );
}
