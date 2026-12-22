// Lịch hẹn (nhắc khách): what the form, the list and the notices need, without React.
import type { AppointmentDto, AppointmentInput, AppointmentTab, Repeat } from "./api.ts";

export const TABS: [AppointmentTab, string][] = [
  ["all", "Tất cả"],
  ["upcoming", "Sắp diễn ra"],
  ["done", "Hoàn thành"],
  ["overdue", "Quá hạn"],
  ["cancelled", "Đã hủy"],
];

export const REPEATS: [Exclude<Repeat, "none">, string][] = [
  ["daily", "Hàng ngày"],
  ["weekly", "Hàng tuần"],
  ["monthly", "Hàng tháng"],
];

/** "15 phút nữa", "30 phút nữa", "1 tiếng nữa". */
export const QUICK: [number, string][] = [
  [15, "15 phút nữa"],
  [30, "30 phút nữa"],
  [60, "1 tiếng nữa"],
];

/** Same limit as the API. */
export const MAX_CONTENT = 1000;

const two = (n: number) => String(n).padStart(2, "0");

/** The value of an `<input type="datetime-local">`, in the browser's time: "2026-12-22T09:05". */
export function localInput(iso: string | Date): string {
  const d = new Date(iso);
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}T${two(d.getHours())}:${two(d.getMinutes())}`;
}

/** Back from the input to an instant. `null` when it is not a time. */
export function fromLocalInput(value: string): string | null {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}$/.test(value)) return null;
  const d = new Date(value);
  return Number.isNaN(d.getTime()) ? null : d.toISOString();
}

/** `minutes` from `now`, to the minute. */
export function inMinutes(now: Date, minutes: number): string {
  const d = new Date(now.getTime() + minutes * 60_000);
  d.setSeconds(0, 0);
  return localInput(d);
}

/** "22/12/2026 09:05" */
export function dateTime(iso: string): string {
  const d = new Date(iso);
  return `${two(d.getDate())}/${two(d.getMonth() + 1)}/${d.getFullYear()} ${two(d.getHours())}:${two(d.getMinutes())}`;
}

/** "10:00 30/10/2025", as Vpage's list shows it. */
export function timeDate(iso: string): string {
  const d = new Date(iso);
  return `${two(d.getHours())}:${two(d.getMinutes())} ${two(d.getDate())}/${two(d.getMonth() + 1)}/${d.getFullYear()}`;
}

/** "YYYY-MM-DD" → "31/12/2026". */
export function day(ymd: string): string {
  return `${ymd.slice(8, 10)}/${ymd.slice(5, 7)}/${ymd.slice(0, 4)}`;
}

export type Shown = "pending" | "overdue" | "done" | "cancelled";

/** "Quá hạn" is not stored: a pending one past its time. */
export function shownStatus(a: Pick<AppointmentDto, "status" | "remindAt">, now: number): Shown {
  if (a.status !== "pending") return a.status;
  return new Date(a.remindAt).getTime() < now ? "overdue" : "pending";
}

export const STATUS_TEXT: Record<Shown, string> = {
  pending: "Chưa diễn ra",
  overdue: "Quá hạn",
  done: "Hoàn thành",
  cancelled: "Đã hủy",
};

/** "Lặp lại hàng tuần đến 31/12/2026"; empty when it does not repeat. */
export function repeatText(a: Pick<AppointmentDto, "repeat" | "repeatUntil">): string {
  const name = REPEATS.find(([r]) => r === a.repeat)?.[1];
  if (!name) return "";
  return `Lặp lại ${name.toLowerCase()}${a.repeatUntil ? ` đến ${day(a.repeatUntil)}` : ""}`;
}

export type Form = {
  content: string;
  /** As the datetime-local input holds it. */
  time: string;
  recipientIds: number[];
  repeating: boolean;
  repeat: Exclude<Repeat, "none">;
  /** "YYYY-MM-DD" or "". */
  until: string;
};

/** A new one: in 15 minutes, for the person writing it. */
export function newForm(now: Date, me: number | undefined): Form {
  return { content: "", time: inMinutes(now, 15), recipientIds: me == null ? [] : [me], repeating: false, repeat: "daily", until: "" };
}

export function formOf(a: AppointmentDto): Form {
  return {
    content: a.content,
    time: localInput(a.remindAt),
    recipientIds: a.recipientIds,
    repeating: a.repeat !== "none",
    repeat: a.repeat === "none" ? "daily" : a.repeat,
    until: a.repeatUntil ?? "",
  };
}

/**
 * The body to send, or what is wrong, as the API would say it. `keptTime`: the time it has now when editing; it may
 * stay even if past ("Không được sửa thời gian hẹn về quá khứ" is about changing it).
 */
export function toInput(form: Form, now: Date, keptTime?: string): AppointmentInput | string {
  const content = form.content.trim();
  if (!content) return "Nhập nội dung lịch hẹn.";
  if ([...content].length > MAX_CONTENT) return `Nội dung lịch hẹn tối đa ${MAX_CONTENT} ký tự.`;
  const remindAt = fromLocalInput(form.time);
  if (!remindAt) return "Chọn thời gian hẹn.";
  const changed = keptTime == null || new Date(keptTime).getTime() !== new Date(remindAt).getTime();
  if (changed && new Date(remindAt).getTime() < now.getTime() - 60_000) {
    return keptTime == null ? "Không được đặt thời gian hẹn trong quá khứ." : "Không được sửa thời gian hẹn về quá khứ.";
  }
  if (form.recipientIds.length === 0) return "Chọn ít nhất một người nhận thông báo.";
  // The end is a day of the input's own calendar, the same as the time's.
  if (form.repeating && form.until && form.until < form.time.slice(0, 10)) return "Thời gian kết thúc lặp lại phải từ ngày hẹn trở đi.";
  return {
    content,
    remindAt,
    recipientIds: form.recipientIds,
    repeat: form.repeating ? form.repeat : "none",
    repeatUntil: form.repeating && form.until ? form.until : null,
  };
}

/** "T2" … "CN": the week starts on Monday, as in Vpage's calendar. */
export const WEEKDAYS = ["T2", "T3", "T4", "T5", "T6", "T7", "CN"];

export type CalendarDay = { ymd: string; day: number; inMonth: boolean };

const ymdOf = (d: Date) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;

/** The weeks shown for a month (`month` 0–11): whole weeks, Monday first, with the days of the months around it. */
export function monthGrid(year: number, month: number): CalendarDay[][] {
  const first = new Date(year, month, 1);
  const back = (first.getDay() + 6) % 7; // days before it since Monday
  const start = new Date(year, month, 1 - back);
  const last = new Date(year, month + 1, 0).getDate();
  const weeks = Math.ceil((back + last) / 7);
  return Array.from({ length: weeks }, (_, w) =>
    Array.from({ length: 7 }, (_, i) => {
      const d = new Date(start.getFullYear(), start.getMonth(), start.getDate() + w * 7 + i);
      return { ymd: ymdOf(d), day: d.getDate(), inMonth: d.getMonth() === month };
    }),
  );
}

/** "2026-12-26T10:56" → "26/12/2026 10:56"; "2026-12-26" → "26/12/2026"; "" stays "". */
export function shownInput(value: string): string {
  if (!value) return "";
  const date = day(value.slice(0, 10));
  return value.length > 10 ? `${date} ${value.slice(11, 16)}` : date;
}
