"use client";

import { CalendarOff, Pencil, Plus, Trash2, X } from "lucide-react";
import { useEffect, useState } from "react";
import type { AssignmentConfig, AssignmentShift, Person } from "@/lib/api";
import { comingDaysOff, daysText, hoursText, longDate, newShift, running, shiftProblem, shortDate, vietnamDate, WEEKDAYS } from "@/lib/shifts";
import { cn } from "@/lib/utils";
import { PersonCell, TimeOfDay } from "./AssignmentSettings";
import { FormDialog, INPUT } from "./LabelDialogs";

const NOTE = "rounded-md border border-cyan-200 bg-cyan-50 px-3.5 py-2.5 text-[13px] leading-6 text-cyan-900";
const BUTTON = "flex h-9 items-center gap-1.5 rounded border border-[#0d7bff] px-3 text-[13px] text-[#0d7bff] hover:bg-blue-50";

type Change = (f: (c: AssignmentConfig) => AssignmentConfig) => void;

/** The time now, again every minute: which shifts run changes with it. */
function useNow() {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 60_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}

/** Ca làm việc and Ngày nghỉ of a configuration of Chia theo ca, under its list of staff. */
export function ShiftList({ config, people, onChange }: { config: AssignmentConfig; people: Person[]; onChange: Change }) {
  const now = useNow();
  const [editing, setEditing] = useState<{ index: number | null; shift: AssignmentShift } | null>(null);
  const [offFor, setOffFor] = useState<Person | null>(null);
  const shifts = config.shifts ?? [];
  const byId = new Map(people.map((p) => [p.id, p]));
  const listed = config.members.filter((m) => m.member).map((m) => byId.get(m.staffId)).filter((p): p is Person => !!p);
  const setShifts = (f: (s: AssignmentShift[]) => AssignmentShift[]) => onChange((c) => ({ ...c, shifts: f(c.shifts ?? []) }));
  const daysOff = (id: number) => config.members.find((m) => m.staffId === id)?.daysOff ?? [];

  return (
    <div className="mt-6 space-y-6">
      <section>
        <div className="mb-3 flex items-center">
          <h3 className="text-[15px] font-semibold">Ca làm việc</h3>
          <button onClick={() => setEditing({ index: null, shift: newShift(shifts) })} className={cn(BUTTON, "ml-auto")}>
            <Plus className="size-4" />
            Thêm ca
          </button>
        </div>
        <p className={cn(NOTE, "mb-3")}>
          Tạo ca làm việc cho các ngày từ Thứ 2 đến Chủ nhật. Một ca gồm: tên ca, giờ bắt đầu - kết thúc và nhân viên trong ca. Hội thoại chỉ được
          chia cho nhân viên đang trong ca. Một nhân viên có thể làm nhiều ca trong một ngày và nhiều ngày trong tuần.
          <br />- Ca qua nửa đêm (VD 22:00 - 06:00) thuộc về ngày bắt đầu ca.
          <br />- Nhân viên trong ca phải được tích trong danh sách ở trên.
        </p>
        <table className="w-full border border-slate-200">
          <thead>
            <tr className="border-b border-slate-200 text-left">
              <th className="px-3 py-3 font-semibold">Tên ca</th>
              <th className="w-40 font-semibold">Ngày</th>
              <th className="w-52 font-semibold">Giờ</th>
              <th className="font-semibold">Nhân viên trong ca</th>
              <th className="w-20" />
            </tr>
          </thead>
          <tbody>
            {shifts.map((s, i) => {
              const names = s.staff.map((id) => byId.get(id)?.displayName ?? `#${id}`);
              const on = running(now, s);
              return (
                <tr key={i} className="border-b border-slate-100" data-shift={s.name}>
                  <td className="px-3 py-2.5 font-medium">
                    {s.name}
                    {on && <span className="ml-2 rounded bg-emerald-100 px-1.5 text-[11px] font-medium text-emerald-700">đang trong ca</span>}
                  </td>
                  <td>{daysText(s.weekdays)}</td>
                  <td>{hoursText(s)}</td>
                  <td className="py-2.5 text-slate-700">
                    {names.length ? (
                      <span title={names.join(", ")}>
                        {names.slice(0, 4).join(", ")}
                        {names.length > 4 && ` +${names.length - 4}`}
                      </span>
                    ) : (
                      <span className="text-amber-700">Chưa có nhân viên</span>
                    )}
                  </td>
                  <td className="pr-2 text-right whitespace-nowrap">
                    <button
                      onClick={() => setEditing({ index: i, shift: s })}
                      aria-label={`Sửa ca ${s.name}`}
                      className="rounded p-2 text-slate-500 hover:bg-slate-100 hover:text-[#0d7bff]"
                    >
                      <Pencil className="size-4" />
                    </button>
                    <button
                      onClick={() => setShifts((all) => all.filter((_, j) => j !== i))}
                      aria-label={`Xóa ca ${s.name}`}
                      className="rounded p-2 text-slate-500 hover:bg-red-50 hover:text-red-600"
                    >
                      <Trash2 className="size-4" />
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
        {shifts.length === 0 && <p className="py-6 text-center text-slate-500">Chưa có ca nào: hội thoại chưa được chia cho ai.</p>}
      </section>

      <section>
        <h3 className="mb-3 text-[15px] font-semibold">Ngày nghỉ</h3>
        <p className="mb-3 text-slate-600">Vào ngày nghỉ, nhân viên không được chia hội thoại dù có tên trong ca (kể cả phần ca qua nửa đêm).</p>
        {listed.length === 0 ? (
          <p className="text-slate-500">Chưa có nhân viên nào trong danh sách.</p>
        ) : (
          <table className="w-full border border-slate-200">
            <tbody>
              {listed.map((p) => {
                const coming = comingDaysOff(daysOff(p.id), now);
                return (
                  <tr key={p.id} className="border-b border-slate-100" data-staff={p.username}>
                    <td className="px-3 py-2.5">
                      <PersonCell p={p} />
                    </td>
                    <td className="text-slate-700">
                      {coming.length ? coming.slice(0, 5).map(shortDate).join(", ") + (coming.length > 5 ? ` +${coming.length - 5}` : "") : "—"}
                    </td>
                    <td className="w-40 pr-2 text-right">
                      <button onClick={() => setOffFor(p)} className="inline-flex items-center gap-1.5 rounded px-2 py-1.5 text-[#0d7bff] hover:bg-blue-50">
                        <CalendarOff className="size-4" />
                        Sửa ngày nghỉ
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </section>

      {editing && (
        <ShiftDialog
          value={editing.shift}
          listed={listed}
          isNew={editing.index === null}
          onClose={() => setEditing(null)}
          onSave={(shift) => {
            setShifts((all) => (editing.index === null ? [...all, shift] : all.map((s, j) => (j === editing.index ? shift : s))));
            setEditing(null);
          }}
        />
      )}
      {offFor && (
        <DaysOffDialog
          person={offFor}
          value={daysOff(offFor.id)}
          onClose={() => setOffFor(null)}
          onSave={(days) => {
            onChange((c) => ({ ...c, members: c.members.map((m) => (m.staffId === offFor.id ? { ...m, daysOff: days } : m)) }));
            setOffFor(null);
          }}
        />
      )}
    </div>
  );
}

function ShiftDialog({
  value,
  listed,
  isNew,
  onClose,
  onSave,
}: {
  value: AssignmentShift;
  listed: Person[];
  isNew: boolean;
  onClose: () => void;
  onSave: (s: AssignmentShift) => void;
}) {
  const [s, setS] = useState(value);
  const [failed, setFailed] = useState<string | null>(null);
  const put = (change: Partial<AssignmentShift>) => setS((x) => ({ ...x, ...change }));
  const toggleDay = (d: number) => put({ weekdays: s.weekdays.includes(d) ? s.weekdays.filter((x) => x !== d) : [...s.weekdays, d].sort() });
  const toggleStaff = (id: number) => put({ staff: s.staff.includes(id) ? s.staff.filter((x) => x !== id) : [...s.staff, id] });
  const all = listed.length > 0 && listed.every((p) => s.staff.includes(p.id));

  return (
    <FormDialog
      title={isNew ? "Thêm ca làm việc" : "Sửa ca làm việc"}
      busy={false}
      failed={failed}
      onClose={onClose}
      onSubmit={() => {
        const problem = shiftProblem(s);
        if (problem) setFailed(problem);
        else onSave({ ...s, name: s.name.trim() });
      }}
    >
      <label className="block">
        <span className="mb-1.5 block font-medium">Tên ca</span>
        <input value={s.name} maxLength={100} onChange={(e) => put({ name: e.target.value })} className={INPUT} />
      </label>
      <div>
        <span className="mb-1.5 block font-medium">Ngày làm việc</span>
        <div className="flex flex-wrap gap-2">
          {WEEKDAYS.map((label, i) => (
            <label
              key={label}
              className={cn(
                "flex h-9 cursor-pointer items-center gap-1.5 rounded border px-3",
                s.weekdays.includes(i + 1) ? "border-[#0d7bff] bg-blue-50 text-[#0d7bff]" : "border-slate-300",
              )}
            >
              <input type="checkbox" checked={s.weekdays.includes(i + 1)} onChange={() => toggleDay(i + 1)} />
              {label}
            </label>
          ))}
        </div>
      </div>
      <div>
        <span className="mb-1.5 block font-medium">Giờ bắt đầu - kết thúc</span>
        <div className="flex items-center gap-2">
          <TimeOfDay minutes={s.from} onChange={(from) => put({ from })} />
          <span className="mx-1">Đến</span>
          <TimeOfDay minutes={s.to} onChange={(to) => put({ to })} />
          {s.to < s.from && <span className="text-slate-500">hôm sau</span>}
        </div>
      </div>
      <div>
        <div className="mb-1.5 flex items-center">
          <span className="font-medium">
            Nhân viên trong ca ({s.staff.length}/{listed.length})
          </span>
          {listed.length > 0 && (
            <label className="ml-auto flex cursor-pointer items-center gap-1.5 text-[13px]">
              <input type="checkbox" checked={all} onChange={() => put({ staff: all ? [] : listed.map((p) => p.id) })} />
              Chọn tất cả
            </label>
          )}
        </div>
        {listed.length === 0 ? (
          <p className="text-amber-700">Chưa có nhân viên nào được tích trong danh sách của cấu hình.</p>
        ) : (
          <div className="max-h-72 overflow-y-auto rounded border border-slate-200">
            {listed.map((p) => (
              <label key={p.id} className="flex cursor-pointer items-center gap-3 border-b border-slate-100 px-3 py-2 last:border-b-0 hover:bg-slate-50">
                <input type="checkbox" checked={s.staff.includes(p.id)} onChange={() => toggleStaff(p.id)} aria-label={p.displayName} />
                <PersonCell p={p} />
              </label>
            ))}
          </div>
        )}
      </div>
      <p className="text-slate-500">Bấm &quot;Lưu&quot; ở cuối trang để lưu lại thay đổi.</p>
    </FormDialog>
  );
}

function DaysOffDialog({
  person,
  value,
  onClose,
  onSave,
}: {
  person: Person;
  value: string[];
  onClose: () => void;
  onSave: (days: string[]) => void;
}) {
  const [days, setDays] = useState(value);
  const [day, setDay] = useState(() => vietnamDate(new Date()));
  return (
    <FormDialog title={`Ngày nghỉ - ${person.displayName}`} busy={false} failed={null} onClose={onClose} onSubmit={() => onSave(days)}>
      <div className="flex items-center gap-2">
        <input type="date" value={day} onChange={(e) => setDay(e.target.value)} className={cn(INPUT, "w-48")} aria-label="Ngày nghỉ" />
        <button
          type="button"
          disabled={!day || days.includes(day)}
          onClick={() => setDays((all) => [...all, day].sort())}
          className="flex h-10 items-center gap-1 rounded border border-slate-300 px-3 hover:bg-slate-50 disabled:opacity-50"
        >
          <Plus className="size-4" />
          Thêm ngày nghỉ
        </button>
      </div>
      {days.length === 0 ? (
        <p className="text-slate-500">Chưa có ngày nghỉ nào.</p>
      ) : (
        <div className="flex flex-wrap gap-2">
          {days.map((d) => (
            <span key={d} className="flex items-center gap-1 rounded-full bg-slate-100 py-1 pr-1 pl-3 text-sm">
              {longDate(d)}
              <button
                type="button"
                onClick={() => setDays((all) => all.filter((x) => x !== d))}
                aria-label={`Bỏ ngày nghỉ ${shortDate(d)}`}
                className="rounded-full p-1 hover:bg-slate-200"
              >
                <X className="size-3.5" />
              </button>
            </span>
          ))}
        </div>
      )}
      <p className="text-slate-500">Bấm &quot;Lưu&quot; ở cuối trang để lưu lại thay đổi.</p>
    </FormDialog>
  );
}
