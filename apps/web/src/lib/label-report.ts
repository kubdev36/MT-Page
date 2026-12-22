import type { LabelReport, LabelReportKind, LabelReportRow } from "./api.ts";

/** "YYYY-MM-DD" `n` days on. */
export function addDays(day: string, n: number): string {
  const d = new Date(`${day}T00:00:00Z`);
  d.setUTCDate(d.getUTCDate() + n);
  return d.toISOString().slice(0, 10);
}

/** The column of each day of the report: "01/12". */
export function dayHeads(from: string, days: number): string[] {
  return Array.from({ length: days }, (_, i) => {
    const d = addDays(from, i);
    return `${d.slice(8, 10)}/${d.slice(5, 7)}`;
  });
}

/** The two boxes above the chart. "Tổng số nhãn sử dụng": labels counted at least once. */
export function summary(report: LabelReport | undefined, kind: LabelReportKind) {
  const rows = report?.rows ?? [];
  return {
    used: rows.filter((r) => r.total > 0).length,
    // "Nhãn hội thoại": each label a conversation has is one; the history counts the adds.
    added: rows.reduce((n, r) => n + (kind === "usage" ? r.total : r.added), 0),
    removed: rows.reduce((n, r) => n + r.removed, 0),
  };
}

/** "Chọn tags": the rows of these labels; none chosen = all. */
export const chosenRows = (rows: LabelReportRow[], chosen: number[]) => (chosen.length === 0 ? rows : rows.filter((r) => chosen.includes(r.labelId)));

/** The table as Excel opens it: a BOM, quoted cells, CRLF. `shown`: the days shown, by index from `from`. */
export function reportCsv(rows: LabelReportRow[], from: string, shown: number[], kind: LabelReportKind): string {
  const head = [
    "Nhãn",
    "Tổng",
    ...(kind === "history" ? ["Số lần gắn", "Số lần gỡ"] : []),
    // The whole date: a range may cross a new year.
    ...shown.map((i) => addDays(from, i).split("-").reverse().join("/")),
  ];
  const lines = rows.map((r) => [
    r.groupId === null ? `${r.name} (đã xóa)` : r.name,
    String(r.total),
    ...(kind === "history" ? [String(r.added), String(r.removed)] : []),
    ...shown.map((i) => String(r.byDay[i] ?? 0)),
  ]);
  return `\uFEFF${[head, ...lines].map((l) => l.map((x) => `"${x.replaceAll('"', '""')}"`).join(",")).join("\r\n")}`;
}

/** The days of the report not hidden (`hidden`: "YYYY-MM-DD"), by index from `from`. */
export const shownDays = (from: string, days: number, hidden: string[]) =>
  Array.from({ length: days }, (_, i) => i).filter((i) => !hidden.includes(addDays(from, i)));
