import { CalendarDays, ChevronDown, ChevronLeft, ChevronRight } from "lucide-react";
import { useState } from "react";
import { Menu } from "@/components/settings/Menu";
import { localInput, monthGrid, shownInput, WEEKDAYS } from "@/lib/appointments";
import { cn } from "@/lib/utils";

const MONTHS = Array.from({ length: 12 }, (_, i) => `Thg ${i + 1}`);
const HOURS = Array.from({ length: 24 }, (_, i) => i);
const MINUTES = Array.from({ length: 60 }, (_, i) => i);
const two = (n: number) => String(n).padStart(2, "0");

/**
 * A date (and time) box with Vpage's calendar: month and year lists, weeks from Monday, "Chọn giờ" with an hour and
 * a minute list, then "Đóng" or "Chọn". Nothing changes before "Chọn". `value`: "YYYY-MM-DDTHH:mm" with `withTime`,
 * else "YYYY-MM-DD"; "" = none.
 */
export function DateTimePicker({
  value,
  onChange,
  withTime = false,
  label,
  placeholder,
}: {
  value: string;
  onChange: (value: string) => void;
  withTime?: boolean;
  /** Its name for screen readers and tests. */
  label: string;
  placeholder?: string;
}) {
  return (
    <Menu
      block
      title={label}
      className="flex h-10 w-full items-center rounded-md border border-slate-300 bg-white px-3 text-left hover:border-slate-400 aria-expanded:border-zinc-800"
      panelClassName="w-[320px] py-0"
      button={
        <>
          <span className={cn("flex-1", !value && "text-slate-400")}>{value ? shownInput(value) : placeholder}</span>
          <CalendarDays className="size-4.5 text-zinc-700" />
        </>
      }
    >
      {(close) => (
        <Calendar
          value={value}
          withTime={withTime}
          onCancel={close}
          onPick={(v) => {
            onChange(v);
            close();
          }}
        />
      )}
    </Menu>
  );
}

/** Mounted when opened: it starts from the value, or from now. */
function Calendar({
  value,
  withTime,
  onCancel,
  onPick,
}: {
  value: string;
  withTime: boolean;
  onCancel: () => void;
  onPick: (value: string) => void;
}) {
  const start = value || localInput(new Date());
  const [chosen, setChosen] = useState(start.slice(0, 10));
  const [year, setYear] = useState(Number(start.slice(0, 4)));
  const [month, setMonth] = useState(Number(start.slice(5, 7)) - 1);
  const [hour, setHour] = useState(value.length > 10 ? Number(value.slice(11, 13)) : Number(start.slice(11, 13)) || 0);
  const [minute, setMinute] = useState(value.length > 10 ? Number(value.slice(14, 16)) : Number(start.slice(14, 16)) || 0);
  const thisYear = new Date().getFullYear();
  const years = Array.from({ length: 8 }, (_, i) => thisYear - 2 + i);
  if (!years.includes(year)) years.push(year);
  const today = localInput(new Date()).slice(0, 10);
  const step = (by: number) => {
    const d = new Date(year, month + by, 1);
    setYear(d.getFullYear());
    setMonth(d.getMonth());
  };
  const select = "h-9 rounded border border-slate-300 bg-white px-2 outline-none focus:border-[#1677ff]";
  return (
    <div role="group" aria-label="Lịch" className="select-none">
      <div className="flex items-center gap-2 px-3 pt-3">
        <button type="button" title="Tháng trước" aria-label="Tháng trước" onClick={() => step(-1)} className="p-1.5 hover:text-[#1677ff]">
          <ChevronLeft className="size-5" />
        </button>
        <select aria-label="Tháng" value={month} onChange={(e) => setMonth(Number(e.target.value))} className={cn(select, "flex-1")}>
          {MONTHS.map((m, i) => (
            <option key={m} value={i}>
              {m}
            </option>
          ))}
        </select>
        <select aria-label="Năm" value={year} onChange={(e) => setYear(Number(e.target.value))} className={cn(select, "w-26")}>
          {years.map((y) => (
            <option key={y} value={y}>
              {y}
            </option>
          ))}
        </select>
        <button type="button" title="Tháng sau" aria-label="Tháng sau" onClick={() => step(1)} className="p-1.5 hover:text-[#1677ff]">
          <ChevronRight className="size-5" />
        </button>
      </div>
      <div className="grid grid-cols-7 px-3 pt-2 text-center">
        {WEEKDAYS.map((d) => (
          <span key={d} className="py-1 font-medium">
            {d}
          </span>
        ))}
        {monthGrid(year, month)
          .flat()
          .map((d) => (
            <button
              key={d.ymd}
              type="button"
              aria-label={d.ymd}
              aria-pressed={d.ymd === chosen}
              onClick={() => {
                setChosen(d.ymd);
                if (!d.inMonth) {
                  setYear(Number(d.ymd.slice(0, 4)));
                  setMonth(Number(d.ymd.slice(5, 7)) - 1);
                }
              }}
              className={cn(
                "mx-auto my-0.5 flex size-9 items-center justify-center rounded-full",
                d.ymd === chosen ? "bg-[#1590e6] font-medium text-white" : "hover:bg-slate-100",
                !d.inMonth && d.ymd !== chosen && "text-slate-400",
                d.ymd === today && d.ymd !== chosen && "font-semibold text-[#1590e6]",
              )}
            >
              {d.day}
            </button>
          ))}
      </div>
      {withTime && (
        <div className="flex items-center justify-center gap-1.5 pt-1 pb-3">
          <span>Chọn giờ:</span>
          <TimeList label="Giờ" value={hour} items={HOURS} onChange={setHour} />
          <TimeList label="Phút" value={minute} items={MINUTES} onChange={setMinute} />
        </div>
      )}
      <div className="flex justify-end gap-2 border-t border-slate-200 px-3 py-3">
        <button type="button" onClick={onCancel} className="rounded bg-slate-500 px-3.5 py-1.5 font-medium text-white hover:bg-slate-600">
          Đóng
        </button>
        <button
          type="button"
          onClick={() => onPick(withTime ? `${chosen}T${two(hour)}:${two(minute)}` : chosen)}
          className="rounded bg-[#1590e6] px-3.5 py-1.5 font-medium text-white hover:bg-[#0f7dcc]"
        >
          Chọn
        </button>
      </div>
    </div>
  );
}

function TimeList({ label, value, items, onChange }: { label: string; value: number; items: number[]; onChange: (n: number) => void }) {
  return (
    <label className="relative">
      <select
        aria-label={label}
        value={value}
        onChange={(e) => onChange(Number(e.target.value))}
        className="h-9 appearance-none rounded bg-slate-100 py-0 pr-7 pl-3 outline-none focus:ring-2 focus:ring-[#1590e6]/40"
      >
        {items.map((n) => (
          <option key={n} value={n}>
            {two(n)}
          </option>
        ))}
      </select>
      <ChevronDown className="pointer-events-none absolute top-2.5 right-1.5 size-4" />
    </label>
  );
}
