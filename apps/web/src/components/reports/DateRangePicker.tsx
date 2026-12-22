"use client";

import { CalendarDays, ChevronLeft, ChevronRight } from "lucide-react";
import { useState } from "react";
import { Menu } from "@/components/settings/Menu";
import { vietnamDay } from "@/lib/assignment";
import { cn } from "@/lib/utils";

// Days are "YYYY-MM-DD" (Vietnam time), handled as UTC dates so no time zone moves them.

const toDate = (d: string) => new Date(`${d}T00:00:00Z`);
const toDay = (d: Date) => d.toISOString().slice(0, 10);
const addDays = (d: string, n: number) => toDay(new Date(toDate(d).getTime() + n * 86400_000));
/** Same day `n` months later (earlier with n < 0), kept inside the month. */
function addMonths(d: string, n: number) {
  const x = toDate(d);
  const first = new Date(Date.UTC(x.getUTCFullYear(), x.getUTCMonth() + n, 1));
  const last = new Date(Date.UTC(first.getUTCFullYear(), first.getUTCMonth() + 1, 0)).getUTCDate();
  first.setUTCDate(Math.min(x.getUTCDate(), last));
  return toDay(first);
}
const monthStart = (d: string) => `${d.slice(0, 8)}01`;
const monthEnd = (d: string) => addDays(monthStart(addMonths(monthStart(d), 1)), -1);
/** Monday of the week of `d`. */
const weekStart = (d: string) => addDays(d, -((toDate(d).getUTCDay() + 6) % 7));

/** "19/12/2026". */
export const dmy = (d: string) => (d ? d.split("-").reverse().join("/") : "");
/** "19/12/2026" → "2026-12-19", or null. */
function parseDmy(s: string) {
  const m = s.trim().match(/^(\d{1,2})\/(\d{1,2})\/(\d{4})$/);
  if (!m) return null;
  const d = `${m[3]}-${m[2].padStart(2, "0")}-${m[1].padStart(2, "0")}`;
  return toDay(toDate(d)) === d ? d : null;
}

/** Vpage's quick choices. */
function presets(): { label: string; from: string; to: string }[] {
  const today = vietnamDay();
  const lastWeek = addDays(weekStart(today), -7);
  const lastMonth = addMonths(monthStart(today), -1);
  return [
    { label: "Hôm nay", from: today, to: today },
    { label: "Hôm qua", from: addDays(today, -1), to: addDays(today, -1) },
    { label: "Tuần này", from: weekStart(today), to: today },
    { label: "Tuần trước", from: lastWeek, to: addDays(lastWeek, 6) },
    { label: "Tháng này", from: monthStart(today), to: today },
    { label: "Tháng trước", from: lastMonth, to: monthEnd(lastMonth) },
    { label: "3 tháng", from: addDays(addMonths(today, -3), 1), to: today },
    { label: "6 tháng", from: addDays(addMonths(today, -6), 1), to: today },
    { label: "12 tháng", from: addDays(addMonths(today, -12), 1), to: today },
  ];
}

/**
 * "Khoảng thời gian", like Vpage: one box "01/12/2026 - 19/12/2026"; under it quick choices, a calendar for each
 * end, "Xóa" and "Áp dụng". Nothing changes before "Áp dụng".
 */
export function DateRangePicker({
  from,
  to,
  onChange,
  legend = "Khoảng thời gian",
}: {
  from: string;
  to: string;
  onChange: (from: string, to: string) => void;
  /** On the border of the box. */
  legend?: string;
}) {
  return (
    <div className="relative">
      <span className="pointer-events-none absolute -top-2 left-2 z-10 bg-[#eef0f3] px-1 text-xs leading-none text-slate-500">{legend}</span>
      <Menu
        className="flex h-10 min-w-52 items-center gap-3 rounded-md border border-slate-300 bg-white px-3 tabular-nums focus:border-[#1677ff] aria-expanded:border-[#1677ff]"
        panelClassName="right-0 !py-0"
        button={
          <>
            {from && to ? `${dmy(from)} - ${dmy(to)}` : "Chọn khoảng thời gian"}
            <CalendarDays className="ml-auto size-4 text-slate-500" />
          </>
        }
      >
        {(close) => (
          <Panel
            from={from}
            to={to}
            onApply={(f, t) => {
              onChange(f, t);
              close();
            }}
          />
        )}
      </Menu>
    </div>
  );
}

function Panel({ from, to, onApply }: { from: string; to: string; onApply: (from: string, to: string) => void }) {
  const [draft, setDraft] = useState({ from, to });
  const today = vietnamDay();
  const [views, setViews] = useState({ from: monthStart(from || today), to: monthStart(to || today) });
  const choices = presets();

  const pick = (f: string, t: string) => {
    setDraft({ from: f, to: t });
    setViews({ from: monthStart(f || today), to: monthStart(t || today) });
  };
  // The other end follows when they would cross.
  const pickFrom = (d: string) => {
    setDraft({ from: d, to: draft.to && draft.to < d ? d : draft.to });
    setViews((v) => ({ ...v, from: monthStart(d) }));
  };
  const pickTo = (d: string) => {
    setDraft({ from: draft.from && draft.from > d ? d : draft.from, to: d });
    setViews((v) => ({ ...v, to: monthStart(d) }));
  };

  return (
    <div className="w-[800px] max-w-[calc(100vw-16px)] text-sm">
      <div className="flex">
        <ul className="w-48 shrink-0 border-r border-slate-200 py-2">
          {choices.map((p) => (
            <li key={p.label}>
              <button
                type="button"
                onClick={() => pick(p.from, p.to)}
                className={cn(
                  "w-full px-5 py-2.5 text-left hover:bg-slate-50",
                  p.from === draft.from && p.to === draft.to && "bg-blue-50 font-medium text-[#1677ff]",
                )}
              >
                {p.label}
              </button>
            </li>
          ))}
        </ul>
        <div className="grid flex-1 grid-cols-2 gap-8 p-4">
          <Side label="Từ ngày" value={draft.from} view={views.from} onView={(v) => setViews({ ...views, from: v })} onPick={pickFrom} />
          <Side label="Đến ngày" value={draft.to} view={views.to} onView={(v) => setViews({ ...views, to: v })} onPick={pickTo} />
        </div>
      </div>
      <div className="flex items-center justify-between border-t border-slate-200 px-3 py-3">
        <button
          type="button"
          onClick={() => setDraft({ from: "", to: "" })}
          className="h-8 rounded border border-slate-300 bg-slate-50 px-3 text-xs hover:bg-slate-100"
        >
          Xóa
        </button>
        <button
          type="button"
          disabled={!draft.from || !draft.to}
          onClick={() => onApply(draft.from, draft.to)}
          className="h-8 rounded bg-[#1677ff] px-3 text-xs font-medium text-white hover:bg-[#0f63d6] disabled:opacity-50"
        >
          Áp dụng
        </button>
      </div>
    </div>
  );
}

/** One end: the day typed as "dd/mm/yyyy", and a month to click in. */
function Side({
  label,
  value,
  view,
  onView,
  onPick,
}: {
  label: string;
  value: string;
  /** First day of the month shown. */
  view: string;
  onView: (view: string) => void;
  onPick: (day: string) => void;
}) {
  const [typed, setTyped] = useState<string | null>(null);
  const year = Number(view.slice(0, 4));
  const month = Number(view.slice(5, 7));
  const thisYear = Number(vietnamDay().slice(0, 4));
  const years = Array.from({ length: 8 }, (_, i) => thisYear - 6 + i);
  if (!years.includes(year)) years.unshift(year);
  const first = weekStart(view);
  const days = Array.from({ length: 42 }, (_, i) => addDays(first, i));
  const select = "h-8 rounded border border-slate-300 bg-white px-2 outline-none focus:border-[#1677ff]";

  return (
    <div>
      <label className="relative mb-4 block">
        <span className="absolute -top-2 left-2.5 bg-white px-1 text-xs leading-none text-slate-500">{label}</span>
        <input
          value={typed ?? dmy(value)}
          placeholder="dd/mm/yyyy"
          onChange={(e) => {
            setTyped(e.target.value);
            const d = parseDmy(e.target.value);
            if (d) onPick(d);
          }}
          onBlur={() => setTyped(null)}
          className="h-10 w-full rounded-md border border-slate-300 px-3 tabular-nums outline-none focus:border-[#1677ff]"
        />
      </label>
      <div className="mb-3 flex items-center gap-2">
        <button type="button" onClick={() => onView(addMonths(view, -1))} title="Tháng trước" className="text-[#1677ff] hover:text-[#0f63d6]">
          <ChevronLeft className="size-5" />
        </button>
        <select value={month} onChange={(e) => onView(`${view.slice(0, 5)}${e.target.value.padStart(2, "0")}-01`)} className={cn(select, "flex-1")}>
          {Array.from({ length: 12 }, (_, i) => (
            <option key={i} value={i + 1}>
              Tháng {i + 1}
            </option>
          ))}
        </select>
        <select value={year} onChange={(e) => onView(`${e.target.value}${view.slice(4)}`)} className={cn(select, "flex-1")}>
          {years.map((y) => (
            <option key={y} value={y}>
              {y}
            </option>
          ))}
        </select>
        <button type="button" onClick={() => onView(addMonths(view, 1))} title="Tháng sau" className="text-[#1677ff] hover:text-[#0f63d6]">
          <ChevronRight className="size-5" />
        </button>
      </div>
      <div className="grid grid-cols-7 gap-y-1 text-center">
        {["T2", "T3", "T4", "T5", "T6", "T7", "CN"].map((d) => (
          <div key={d} className="py-1 text-xs text-zinc-600 italic">
            {d}
          </div>
        ))}
        {days.map((d) => {
          const inMonth = d.slice(0, 7) === view.slice(0, 7);
          const on = d === value;
          return (
            <button
              key={d}
              type="button"
              onClick={() => onPick(d)}
              className={cn(
                "mx-auto flex size-8 items-center justify-center rounded-md tabular-nums",
                on ? "bg-[#1677ff] font-semibold text-white" : inMonth ? "text-zinc-800 hover:bg-slate-100" : "text-slate-400 hover:bg-slate-50",
              )}
            >
              {Number(d.slice(8))}
            </button>
          );
        })}
      </div>
    </div>
  );
}
