import assert from "node:assert/strict";
import { test } from "node:test";

import type { LoginEvent } from "./api.ts";
import { historyCsv, kindOf, personOf, refused, when } from "./login-history.ts";

const event = (over: Partial<LoginEvent> = {}): LoginEvent => ({
  id: 1,
  result: "ok",
  username: "lan",
  displayName: "Trần Lệ Mai Anh",
  ip: "42.118.188.225",
  userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
  at: "2026-12-23T00:43:00Z",
  ...over,
});

test("each kind of event has its name; refusals are told apart", () => {
  assert.equal(kindOf(event()), "Đăng nhập");
  assert.equal(kindOf(event({ result: "logout" })), "Đăng xuất");
  assert.equal(kindOf(event({ result: "wrong" })), "Sai mật khẩu");
  assert.equal(kindOf(event({ result: "wrong", displayName: null })), "Sai tên đăng nhập");
  assert.equal(kindOf(event({ result: "locked" })), "Tài khoản bị khóa");
  assert.equal(kindOf(event({ result: "hours" })), "Ngoài giờ đăng nhập");
  assert.deepEqual(
    (["ok", "logout", "wrong", "locked", "hours"] as const).map((result) => refused(event({ result }))),
    [false, false, true, true, true],
  );
});

test("the person is the name and the username, or only what was typed", () => {
  assert.equal(personOf(event()), "Trần Lệ Mai Anh - lan");
  assert.equal(personOf(event({ displayName: null, username: "ai-do" })), "ai-do");
});

test("times are Vietnam time, across midnight and the new year", () => {
  assert.equal(when("2026-12-23T00:43:00Z"), "07:43, 23/12/2026");
  assert.equal(when("2026-12-31T17:08:00Z"), "00:08, 01/01/2027");
});

test("the CSV has the table's columns and the whole browser", () => {
  const lines = historyCsv([event(), event({ result: "wrong", displayName: null, username: "=cmd", ip: null, userAgent: null })])
    .slice(1)
    .split("\r\n");
  assert.deepEqual(lines, [
    '"Loại log","Người thao tác","Ngày tạo","IP","userAgent"',
    '"Đăng nhập","Trần Lệ Mai Anh - lan","07:43, 23/12/2026","42.118.188.225","Mozilla/5.0 (Windows NT 10.0; Win64; x64)"',
    `"Sai tên đăng nhập","'=cmd","07:43, 23/12/2026","",""`,
  ]);
});
