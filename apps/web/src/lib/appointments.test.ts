// Lịch hẹn: the form's checks and what the list shows.
import assert from "node:assert/strict";
import { test } from "node:test";
import { type Form, formOf, fromLocalInput, inMinutes, localInput, newForm, repeatText, shownStatus, toInput } from "./appointments.ts";

const now = new Date(2026, 11, 22, 9, 7, 42);
const form = (over: Partial<Form> = {}): Form => ({ ...newForm(now, 7), content: "Gọi lại", ...over });

test("the input's time goes there and back, in the browser's time", () => {
  assert.equal(localInput(new Date(2026, 0, 5, 8, 3)), "2026-01-05T08:03");
  assert.equal(new Date(fromLocalInput("2026-01-05T08:03")!).getTime(), new Date(2026, 0, 5, 8, 3).getTime());
  assert.equal(fromLocalInput(""), null);
  assert.equal(fromLocalInput("not a time"), null);
});

test("'15 phút nữa' and the others are to the minute", () => {
  assert.equal(inMinutes(now, 15), "2026-12-22T09:22");
  assert.equal(inMinutes(now, 60), "2026-12-22T10:07");
});

test("a new one is in 15 minutes, for the person writing it", () => {
  const f = newForm(now, 7);
  assert.equal(f.time, "2026-12-22T09:22");
  assert.deepEqual(f.recipientIds, [7]);
  assert.equal(f.repeating, false);
});

test("the body: trimmed, and the repeat only when on", () => {
  const body = toInput(form({ content: "  Gọi lại  " }), now);
  assert.equal(typeof body, "object");
  assert.deepEqual(body, {
    content: "Gọi lại",
    remindAt: new Date(2026, 11, 22, 9, 22).toISOString(),
    recipientIds: [7],
    repeat: "none",
    repeatUntil: null,
  });
  const weekly = toInput(form({ repeating: true, repeat: "weekly", until: "2027-01-31" }), now);
  assert.deepEqual([(weekly as { repeat: string }).repeat, (weekly as { repeatUntil: string }).repeatUntil], ["weekly", "2027-01-31"]);
});

test("what is wrong is said as the API says it", () => {
  assert.equal(toInput(form({ content: "  " }), now), "Nhập nội dung lịch hẹn.");
  assert.equal(toInput(form({ recipientIds: [] }), now), "Chọn ít nhất một người nhận thông báo.");
  assert.equal(toInput(form({ time: "2026-12-22T08:00" }), now), "Không được đặt thời gian hẹn trong quá khứ.");
  assert.equal(
    toInput(form({ repeating: true, until: "2026-12-21" }), now),
    "Thời gian kết thúc lặp lại phải từ ngày hẹn trở đi.",
  );
});

test("editing one overdue may keep its time, not move it into the past", () => {
  const kept = new Date(2026, 11, 22, 8, 0).toISOString();
  assert.equal(typeof toInput(form({ time: "2026-12-22T08:00" }), now, kept), "object");
  assert.equal(toInput(form({ time: "2026-12-22T07:00" }), now, kept), "Không được sửa thời gian hẹn về quá khứ.");
});

test("overdue is a pending one past its time", () => {
  const at = new Date(2026, 11, 22, 9, 0).toISOString();
  assert.equal(shownStatus({ status: "pending", remindAt: at }, now.getTime()), "overdue");
  assert.equal(shownStatus({ status: "pending", remindAt: at }, new Date(2026, 11, 22, 8).getTime()), "pending");
  assert.equal(shownStatus({ status: "done", remindAt: at }, now.getTime()), "done");
});

test("the repeat is told in words", () => {
  assert.equal(repeatText({ repeat: "none", repeatUntil: null }), "");
  assert.equal(repeatText({ repeat: "weekly", repeatUntil: "2026-12-31" }), "Lặp lại hàng tuần đến 31/12/2026");
  assert.equal(repeatText({ repeat: "daily", repeatUntil: null }), "Lặp lại hàng ngày");
});

test("a stored one comes back into the form", () => {
  const f = formOf({
    id: 1,
    conversationId: 2,
    content: "x",
    remindAt: new Date(2026, 11, 23, 14, 30).toISOString(),
    recipientIds: [3, 4],
    repeat: "monthly",
    repeatUntil: null,
    status: "pending",
    createdBy: 3,
    createdByName: "Lan",
    createdAt: now.toISOString(),
    finishedByName: null,
    finishedAt: null,
  });
  assert.deepEqual([f.time, f.repeating, f.repeat, f.until], ["2026-12-23T14:30", true, "monthly", ""]);
});

test("the calendar: whole weeks from Monday, with the days around the month", async () => {
  const { monthGrid } = await import("./appointments.ts");
  // 1/12/2025 is a Monday.
  const dec = monthGrid(2025, 11);
  assert.equal(dec.length, 5);
  assert.deepEqual(dec[0].map((d) => d.day), [1, 2, 3, 4, 5, 6, 7]);
  assert.deepEqual(dec[4].map((d) => [d.day, d.inMonth]), [[29, true], [30, true], [31, true], [1, false], [2, false], [3, false], [4, false]]);
  // February 2026 starts on a Sunday: six days of January before it.
  const feb = monthGrid(2026, 1);
  assert.deepEqual(feb[0].map((d) => d.ymd).slice(0, 2), ["2026-01-26", "2026-01-27"]);
  assert.equal(feb[0][6].ymd, "2026-02-01");
});

test("what the picker shows", async () => {
  const { shownInput } = await import("./appointments.ts");
  assert.equal(shownInput("2026-12-26T10:56"), "26/12/2026 10:56");
  assert.equal(shownInput("2026-12-31"), "31/12/2026");
  assert.equal(shownInput(""), "");
});
