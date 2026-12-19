import assert from "node:assert/strict";
import { test } from "node:test";
import type { AssignmentConfig, AssignmentShift } from "./api.ts";
import { comingDaysOff, daysText, hoursText, longDate, newShift, onShift, running, shiftProblem, tidyShifts } from "./shifts.ts";

const t = (h: string) => {
  const [a, b] = h.split(":").map(Number);
  return a * 60 + b;
};
const shift = (weekdays: number[], from: string, to: string, staff = [1]): AssignmentShift => ({
  id: null,
  name: "Ca",
  weekdays,
  from: t(from),
  to: t(to),
  staff,
});
const config = (over: Partial<AssignmentConfig>): AssignmentConfig => ({
  id: 1,
  mode: "staff",
  name: "A",
  channels: [],
  transferEnabled: false,
  transferStaff: [],
  members: [],
  teams: [],
  ...over,
});
/** A Vietnam time. 2026-12-14 is a Monday. */
const vn = (day: number, hm: string) => new Date(`2026-12-${String(day).padStart(2, "0")}T${hm}:00+07:00`);

test("a day shift covers its hours on its days only", () => {
  const s = shift([1, 3], "08:00", "12:00");
  assert.equal(running(vn(14, "07:59"), s), false);
  assert.equal(running(vn(14, "08:00"), s), true);
  assert.equal(running(vn(14, "12:00"), s), false);
  assert.equal(running(vn(15, "09:00"), s), false);
  assert.equal(running(vn(16, "09:00"), s), true);
});

test("a night shift runs past midnight; a day off on its first day takes all of it", () => {
  const s = shift([1], "22:00", "06:00");
  assert.equal(running(vn(15, "05:59"), s), true);
  assert.equal(running(vn(15, "02:00"), s, ["2026-12-14"]), false);
  assert.equal(running(vn(15, "02:00"), s, ["2026-12-15"]), true);
  const sunday = shift([7], "20:00", "02:00");
  assert.equal(running(vn(21, "01:00"), sunday), true);
  assert.equal(running(vn(21, "01:00"), sunday, ["2026-12-20"]), false);
});

test("only the staff of a running shift are on shift", () => {
  const both = [shift([1, 2, 3, 4, 5], "08:00", "12:00", [1, 2]), shift([1, 2, 3, 4, 5], "13:30", "17:30", [2, 3])];
  assert.equal(onShift(vn(16, "09:00"), both, 1), true);
  assert.equal(onShift(vn(16, "09:00"), both, 3), false);
  assert.equal(onShift(vn(16, "12:30"), both, 2), false);
  assert.equal(onShift(vn(16, "17:00"), both, 3, ["2026-12-16"]), false);
  assert.equal(onShift(vn(19, "09:00"), both, 1), false, "Saturday");
});

test("the same problems as the API", () => {
  assert.equal(shiftProblem(shift([1], "08:00", "12:00")), null);
  assert.equal(shiftProblem(shift([], "08:00", "12:00")), 'Ca "Ca" chưa chọn ngày làm việc nào.');
  assert.ok(shiftProblem(shift([1], "08:00", "08:00")));
  assert.ok(shiftProblem({ ...shift([1], "08:00", "09:00"), name: "  " }));
});

test("texts, a new shift, tidying and days off", () => {
  assert.equal(daysText([1, 2, 3, 4, 5]), "T2 - T6");
  assert.equal(daysText([7, 1, 2, 3, 4, 5, 6]), "Cả tuần");
  assert.equal(daysText([1, 3, 7]), "T2, T4, CN");
  assert.equal(hoursText(shift([1], "22:00", "06:00")), "22:00 - 06:00 hôm sau");
  assert.deepEqual(newShift([]), { id: null, name: "Ca 1", weekdays: [1, 2, 3, 4, 5], from: t("08:00"), to: t("12:00"), staff: [] });
  assert.equal(newShift([shift([1], "08:00", "12:00")]).from, t("13:00"));
  const c = config({
    mode: "shift",
    members: [
      { staffId: 1, member: true, leader: false, ratio: 1, paused: false },
      { staffId: 2, member: false, leader: true, ratio: 1, paused: false },
    ],
    shifts: [shift([1], "08:00", "12:00", [1, 2])],
  });
  assert.deepEqual(tidyShifts(c).shifts![0].staff, [1], "2 is a leader, not in the list");
  assert.deepEqual(comingDaysOff(["2026-12-20", "2026-12-10", "2026-12-16"], vn(16, "10:00")), ["2026-12-16", "2026-12-20"]);
  assert.equal(longDate("2026-12-24"), "Thứ 5, 24/12/2026");
});
