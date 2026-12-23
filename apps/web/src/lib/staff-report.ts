import type { AssignmentStat, StaffReportRow } from "./api";
import { toCsv } from "./csv.ts";

/** Báo cáo nhân viên, like Vpage's. Bình luận and Đơn hàng are left out: MTMPage has no comments and no orders. */

export type Tab = "interactions" | "assignment";
export const TABS: [Tab, string][] = [
  ["interactions", "Tương tác theo nhân viên"],
  ["assignment", "Chia hội thoại"],
];

export type Group = "interact" | "customers" | "assignment";
export const GROUP_LABEL: Record<Group, string> = { interact: "Tương tác", customers: "Khách hàng", assignment: "Chia hội thoại" };

/** `long`: the name in "Tùy chỉnh hiển thị", where two "Tỷ lệ" would not tell which. */
export type Column<R> = { key: string; label: string; long?: string; group: Group; hint: string; cell: (r: R) => string; value: (r: R) => number | null };

const number = new Intl.NumberFormat("vi-VN");
const percent = new Intl.NumberFormat("vi-VN", { style: "percent", maximumFractionDigits: 2 });

/** 0 is left empty, as in Vpage. */
export const count = (n: number) => (n === 0 ? "" : number.format(n));

/** "45,45%"; empty with nothing to divide by. */
export const ratio = (part: number, whole: number) => (whole > 0 ? percent.format(part / whole) : "");

/** "10 phút 22 giây", "1 giờ 5 phút", "45 giây"; empty for none. */
export function duration(secs: number | null): string {
  if (secs === null) return "";
  const s = Math.max(0, Math.round(secs));
  if (s < 60) return `${s} giây`;
  const days = Math.floor(s / 86400);
  const hours = Math.floor((s % 86400) / 3600);
  const minutes = Math.floor((s % 3600) / 60);
  const seconds = s % 60;
  if (days > 0) return hours > 0 ? `${days} ngày ${hours} giờ` : `${days} ngày`;
  if (hours > 0) return minutes > 0 ? `${hours} giờ ${minutes} phút` : `${hours} giờ`;
  return seconds > 0 ? `${minutes} phút ${seconds} giây` : `${minutes} phút`;
}

/** Tương tác theo nhân viên. The numbers in brackets are Vpage's: [3] = [1] + [2]. */
export const INTERACTION_COLUMNS: Column<StaffReportRow>[] = [
  {
    key: "interactions",
    label: "Nhắn tin",
    group: "interact",
    hint: "Số lượt nhân viên nhắn tin cho khách: mỗi hội thoại trong một ngày tính một lần",
    cell: (r) => count(r.interactions),
    value: (r) => r.interactions,
  },
  {
    key: "avgResponse",
    label: "Thời gian phản hồi trung bình",
    group: "interact",
    hint: "Từ tin nhắn đầu tiên khách chờ trả lời đến khi nhân viên trả lời, trung bình các lần trả lời",
    cell: (r) => duration(r.avgResponseSecs),
    value: (r) => r.avgResponseSecs,
  },
  {
    key: "newCustomers",
    label: "Khách mới [1]",
    group: "customers",
    hint: "Khách được tạo trong khoảng thời gian đã chọn (theo ngày tạo) mà nhân viên đã nhắn tin",
    cell: (r) => count(r.newCustomers),
    value: (r) => r.newCustomers,
  },
  {
    key: "newShare",
    label: "Tỷ lệ",
    long: "Tỷ lệ khách mới",
    group: "customers",
    hint: "Khách mới / Tổng khách",
    cell: (r) => ratio(r.newCustomers, r.customers),
    value: (r) => (r.customers > 0 ? r.newCustomers / r.customers : null),
  },
  {
    key: "oldCustomers",
    label: "Khách cũ [2]",
    group: "customers",
    hint: "Khách được tạo trước khoảng thời gian đã chọn mà nhân viên đã nhắn tin",
    cell: (r) => count(r.oldCustomers),
    value: (r) => r.oldCustomers,
  },
  {
    key: "oldShare",
    label: "Tỷ lệ",
    long: "Tỷ lệ khách cũ",
    group: "customers",
    hint: "Khách cũ / Tổng khách",
    cell: (r) => ratio(r.oldCustomers, r.customers),
    value: (r) => (r.customers > 0 ? r.oldCustomers / r.customers : null),
  },
  {
    key: "customers",
    label: "Tổng [3] = [1] + [2]",
    group: "customers",
    hint: "Số khách nhân viên đã nhắn tin",
    cell: (r) => count(r.customers),
    value: (r) => r.customers,
  },
  {
    key: "phones",
    label: "SĐT mang về",
    group: "customers",
    hint: "Số điện thoại khách gửi lần đầu trong khoảng thời gian, của những khách nhân viên đã nhắn tin",
    cell: (r) => count(r.phones),
    value: (r) => r.phones,
  },
];

/** One line of the Chia hội thoại tab: a person, a team or "Tổng". */
export type AssignmentRow = { key: string; name: string; assigned: number; handled: number; moved: number };

export const ASSIGNMENT_COLUMNS: Column<AssignmentRow>[] = [
  {
    key: "assigned",
    label: "Số hội thoại được chia [1]",
    group: "assignment",
    hint: "Số hội thoại được chia trong khoảng thời gian, kể cả hội thoại sau đó đã bị chuyển đi",
    cell: (r) => count(r.assigned),
    value: (r) => r.assigned,
  },
  {
    key: "handled",
    label: "Số hội thoại đã xử lí [2]",
    group: "assignment",
    hint: "Hội thoại được chia mà nhân viên đã trả lời sau khi nhận",
    cell: (r) => count(r.handled),
    value: (r) => r.handled,
  },
  {
    key: "moved",
    label: "Số hội thoại bị chuyển [3]",
    group: "assignment",
    hint: "Số lần hội thoại bị chuyển khỏi nhân viên: do offline, quá thời gian không xử lý hoặc quản lý chuyển",
    cell: (r) => count(r.moved),
    value: (r) => r.moved,
  },
  {
    key: "rate",
    label: "Tỉ lệ xử lí hội thoại [4] = [2] / [1]",
    group: "assignment",
    hint: "Số hội thoại đã xử lí / Số hội thoại được chia",
    cell: (r) => ratio(r.handled, r.assigned),
    value: (r) => (r.assigned > 0 ? r.handled / r.assigned : null),
  },
];

/** "Lý Thị Đẹp - NV2221", as Vpage shows staff. */
export const statName = (s: AssignmentStat) => (s.username ? `${s.name} - ${s.username}` : s.name);

export function assignmentRows(stats: AssignmentStat[], kind: "staff" | "teams"): AssignmentRow[] {
  return stats.map((s) => ({
    key: `${kind}-${s.id}`,
    name: statName(s),
    assigned: s.assigned,
    handled: s.handled,
    moved: s.movedOffline + s.movedLate + s.movedManual,
  }));
}

/** The Tổng line of the Chia hội thoại tab: the sum of the lines. */
export function assignmentTotal(rows: AssignmentRow[]): AssignmentRow {
  return rows.reduce((t, r) => ({ ...t, assigned: t.assigned + r.assigned, handled: t.handled + r.handled, moved: t.moved + r.moved }), {
    key: "total",
    name: "Tổng",
    assigned: 0,
    handled: 0,
    moved: 0,
  });
}

/** A file Excel opens with its accents (a BOM first): the name column, then each shown column. */
export function reportCsv<R extends { name: string }>(first: string, columns: Column<R>[], rows: R[]): string {
  const head = [first, ...columns.map((c) => `${GROUP_LABEL[c.group]} - ${c.label}`)];
  const lines = rows.map((r) => [r.name, ...columns.map((c) => c.cell(r))]);
  return toCsv([head, ...lines]);
}

/** The groups of the shown columns, in order, with how many each spans. */
export function groupsOf<R>(columns: Column<R>[]): [Group, number][] {
  const out: [Group, number][] = [];
  for (const c of columns) {
    const last = out.at(-1);
    if (last && last[0] === c.group) last[1] += 1;
    else out.push([c.group, 1]);
  }
  return out;
}
