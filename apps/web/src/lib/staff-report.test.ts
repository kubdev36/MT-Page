// Báo cáo nhân viên: durations, shares, the Chia hội thoại lines, the header groups and the CSV.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { AssignmentStat, StaffReportRow } from "./api.ts";
import {
  ASSIGNMENT_COLUMNS,
  assignmentRows,
  assignmentTotal,
  duration,
  groupsOf,
  INTERACTION_COLUMNS,
  ratio,
  reportCsv,
} from "./staff-report.ts";

const person = (over: Partial<StaffReportRow> = {}): StaffReportRow => ({
  staffId: 1,
  name: "An",
  interactions: 12,
  customers: 4,
  newCustomers: 1,
  oldCustomers: 3,
  phones: 2,
  avgResponseSecs: 622,
  replies: 9,
  ...over,
});

test("a wait reads as Vpage writes it", () => {
  assert.equal(duration(null), "");
  assert.equal(duration(0), "0 giây");
  assert.equal(duration(45), "45 giây");
  assert.equal(duration(622), "10 phút 22 giây");
  assert.equal(duration(600), "10 phút");
  assert.equal(duration(3900), "1 giờ 5 phút");
  assert.equal(duration(7200), "2 giờ");
  assert.equal(duration(90000), "1 ngày 1 giờ");
});

test("a share is empty with nothing to divide by", () => {
  assert.equal(ratio(1, 0), "");
  assert.equal(ratio(1, 4), "25%");
  assert.equal(ratio(1, 3), "33,33%");
});

test("the interaction columns show each number", () => {
  const cells = INTERACTION_COLUMNS.map((c) => c.cell(person()));
  assert.deepEqual(cells, ["12", "10 phút 22 giây", "1", "25%", "3", "75%", "4", "2"]);
  // Nothing: empty cells, not zeros.
  const none = person({ interactions: 0, customers: 0, newCustomers: 0, oldCustomers: 0, phones: 0, avgResponseSecs: null });
  assert.deepEqual(
    INTERACTION_COLUMNS.map((c) => c.cell(none)),
    ["", "", "", "", "", "", "", ""],
  );
});

test("Chia hội thoại: moved is every reason, the total the sum", () => {
  const stat = (id: number, assigned: number, handled: number, moved: [number, number, number]): AssignmentStat => ({
    id,
    name: `NV ${id}`,
    username: id === 1 ? "nv1" : null,
    assigned,
    newCustomers: 0,
    fromOthers: 0,
    handled,
    movedOffline: moved[0],
    movedLate: moved[1],
    movedManual: moved[2],
    holding: 0,
    processing: 0,
    unhandled: 0,
  });
  const rows = assignmentRows([stat(1, 10, 8, [1, 2, 3]), stat(2, 5, 1, [0, 0, 1])], "staff");
  assert.deepEqual(rows[0], { key: "staff-1", name: "NV 1 - nv1", assigned: 10, handled: 8, moved: 6 });
  const total = assignmentTotal(rows);
  assert.deepEqual(total, { key: "total", name: "Tổng", assigned: 15, handled: 9, moved: 7 });
  assert.equal(ASSIGNMENT_COLUMNS.at(-1)?.cell(total), "60%");
});

test("the header groups follow the shown columns", () => {
  assert.deepEqual(groupsOf(INTERACTION_COLUMNS), [
    ["interact", 2],
    ["customers", 6],
  ]);
  assert.deepEqual(groupsOf(INTERACTION_COLUMNS.filter((c) => c.group === "customers")), [["customers", 6]]);
  assert.deepEqual(groupsOf([]), []);
});

test("the CSV has a BOM, the groups in the heads and quotes doubled", () => {
  const csv = reportCsv("Nhân viên", INTERACTION_COLUMNS.slice(0, 2), [person({ name: 'An "Bé"' })]);
  assert.ok(csv.startsWith("﻿"));
  const [head, line] = csv.slice(1).split("\r\n");
  assert.equal(head, '"Nhân viên","Tương tác - Nhắn tin","Tương tác - Thời gian phản hồi trung bình"');
  assert.equal(line, '"An ""Bé""","12","10 phút 22 giây"');
});
