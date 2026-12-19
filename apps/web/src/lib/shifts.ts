/**
 * Ca làm việc of Chia theo ca: the rules the API keeps (database::shifts), so the page can say what is wrong
 * before saving and who is in a shift now.
 */
import type { AssignmentConfig, AssignmentShift } from "./api.ts";

export const WEEKDAYS = ["Thứ 2", "Thứ 3", "Thứ 4", "Thứ 5", "Thứ 6", "Thứ 7", "Chủ nhật"];
const SHORT = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];
const DAY = 1440;
const WEEK = 7 * DAY;
const VIETNAM_MS = 7 * 3600_000;

/** "08:05". */
export function clock(m: number) {
  return `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
}

/** "22:00 - 06:00 hôm sau". */
export function hoursText(s: Pick<AssignmentShift, "from" | "to">) {
  return `${clock(s.from)} - ${clock(s.to)}${s.to < s.from ? " hôm sau" : ""}`;
}

/** "T2 - T6", "Cả tuần", "T2, T4, CN". */
export function daysText(weekdays: number[]) {
  const days = [...new Set(weekdays)].filter((d) => d >= 1 && d <= 7).sort((a, b) => a - b);
  if (days.length === 7) return "Cả tuần";
  if (days.length >= 3 && days.every((d, i) => i === 0 || d === days[i - 1] + 1)) return `${SHORT[days[0] - 1]} - ${SHORT[days.at(-1)! - 1]}`;
  return days.map((d) => SHORT[d - 1]).join(", ");
}

function span(weekday: number, from: number, to: number): [number, number] {
  const start = (weekday - 1) * DAY + from;
  return [start, start + (to > from ? to - from : to + DAY - from)];
}

/** "2026-12-24", the Vietnam day of this moment. */
export function vietnamDate(now: Date) {
  return new Date(now.getTime() + VIETNAM_MS).toISOString().slice(0, 10);
}

function addDays(day: string, n: number) {
  const d = new Date(`${day}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}

/** The shift is running now and did not start on a day off. A shift belongs to the day it starts. */
export function running(now: Date, shift: Pick<AssignmentShift, "weekdays" | "from" | "to">, daysOff: string[] = []) {
  const today = vietnamDate(now);
  const local = new Date(now.getTime() + VIETNAM_MS);
  const m = ((local.getUTCDay() + 6) % 7) * DAY + local.getUTCHours() * 60 + local.getUTCMinutes();
  return shift.weekdays.some((weekday) => {
    const [start, end] = span(weekday, shift.from, shift.to);
    const at = m >= start && m < end ? m : m + WEEK >= start && m + WEEK < end ? m + WEEK : null;
    if (at === null) return false;
    return !daysOff.includes(addDays(today, -(Math.floor(at / DAY) - Math.floor(start / DAY))));
  });
}

/** Someone is in one of these shifts now, as the split decides it. */
export function onShift(now: Date, shifts: AssignmentShift[], staffId: number, daysOff: string[] = []) {
  return shifts.some((s) => s.staff.includes(staffId) && running(now, s, daysOff));
}

/** What is wrong with a shift, as the API would say it; null when it can be saved. */
export function shiftProblem(s: AssignmentShift): string | null {
  const name = s.name.trim();
  if (!name || name.length > 100) return "Tên ca phải có từ 1 đến 100 ký tự.";
  if (s.weekdays.length === 0) return `Ca "${name}" chưa chọn ngày làm việc nào.`;
  if (s.from === s.to) return `Ca ${name} (${clock(s.from)} - ${clock(s.to)}) có giờ bắt đầu trùng giờ kết thúc.`;
  return null;
}

/** A new shift: "Ca N", Thứ 2 - Thứ 6, 08:00 - 12:00 or four hours after the last shift ends. */
export function newShift(shifts: AssignmentShift[]): AssignmentShift {
  const last = shifts.at(-1);
  const from = last && last.to > last.from ? Math.min(last.to + 60, 23 * 60) : 8 * 60;
  return { id: null, name: `Ca ${shifts.length + 1}`, weekdays: [1, 2, 3, 4, 5], from, to: Math.min(from + 4 * 60, 23 * 60 + 55), staff: [] };
}

/** A shift holds only staff of the list: those taken off it leave its shifts, and days off are kept for the listed only. */
export function tidyShifts(c: AssignmentConfig): AssignmentConfig {
  if (c.mode !== "shift") return c;
  const listed = new Set(c.members.filter((m) => m.member).map((m) => m.staffId));
  return { ...c, shifts: (c.shifts ?? []).map((s) => ({ ...s, staff: s.staff.filter((id) => listed.has(id)) })) };
}

/** Days off from today on, soonest first. */
export function comingDaysOff(daysOff: string[] | undefined, now: Date) {
  const today = vietnamDate(now);
  return (daysOff ?? []).filter((d) => d >= today).sort();
}

/** "24/12". */
export function shortDate(day: string) {
  return `${day.slice(8, 10)}/${day.slice(5, 7)}`;
}

/** "Thứ 5, 24/12/2026". */
export function longDate(day: string) {
  return `${WEEKDAYS[(new Date(`${day}T00:00:00Z`).getUTCDay() + 6) % 7]}, ${shortDate(day)}/${day.slice(0, 4)}`;
}
