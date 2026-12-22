// Báo cáo > Nhãn hội thoại: the day columns, the two totals, "Chọn tags" and the CSV.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { LabelReportRow } from "./api.ts";
import { addDays, chosenRows, dayHeads, reportCsv, shownDays, summary } from "./label-report.ts";

const row = (labelId: number, name: string, total: number, added = 0, removed = 0, byDay = [total]): LabelReportRow => ({
  labelId,
  name,
  groupId: 1,
  total,
  added,
  removed,
  byDay,
});

test("the day columns go on across a month and a year", () => {
  assert.equal(addDays("2026-12-31", 1), "2027-01-01");
  assert.deepEqual(dayHeads("2026-12-30", 4), ["30/12", "31/12", "01/01", "02/01"]);
});

test("the totals: labels used, and adds then removes", () => {
  const rows = [row(1, "A", 5, 4, 1), row(2, "B", 0), row(3, "C", 2, 2, 0)];
  assert.deepEqual(summary({ days: 1, rows }, "history"), { used: 2, added: 6, removed: 1 });
  // "Nhãn hội thoại": every label a conversation has counts as put on.
  assert.deepEqual(summary({ days: 1, rows }, "usage"), { used: 2, added: 7, removed: 1 });
  assert.deepEqual(summary(undefined, "usage"), { used: 0, added: 0, removed: 0 });
});

test("'Chọn tags' keeps the rows chosen, or all of them", () => {
  const rows = [row(1, "A", 1), row(2, "B", 1)];
  assert.deepEqual(chosenRows(rows, []), rows);
  assert.deepEqual(chosenRows(rows, [2]).map((r) => r.name), ["B"]);
});

test("the CSV has the days with their year, a deleted label said so, and quotes doubled", () => {
  const rows = [row(1, 'Khách "VIP"', 3, 2, 1, [1, 2]), { ...row(2, "Cũ", 1, 1, 0, [0, 1]), groupId: null }];
  const csv = reportCsv(rows, "2026-12-31", [0, 1], "history");
  assert.ok(csv.startsWith("\uFEFF"));
  assert.deepEqual(csv.slice(1).split("\r\n"), [
    '"Nhãn","Tổng","Số lần gắn","Số lần gỡ","31/12/2026","01/01/2027"',
    '"Khách ""VIP""","3","2","1","1","2"',
    '"Cũ (đã xóa)","1","1","0","0","1"',
  ]);
  assert.equal(reportCsv(rows, "2026-12-31", [], "usage").slice(1).split("\r\n")[0], '"Nhãn","Tổng"');
  // Only the days shown.
  assert.equal(reportCsv(rows, "2026-12-31", [1], "usage").slice(1).split("\r\n")[1], '"Khách ""VIP""","3","2"');
});

test("the days hidden in 'Tùy chỉnh hiển thị' are left out, by date", () => {
  assert.deepEqual(shownDays("2026-12-30", 4, []), [0, 1, 2, 3]);
  assert.deepEqual(shownDays("2026-12-30", 4, ["2026-12-31", "2027-01-02", "2026-11-01"]), [0, 2]);
});
