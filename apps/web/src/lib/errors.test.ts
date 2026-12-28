import assert from "node:assert/strict";
import { test } from "node:test";
import { HttpError } from "./api.ts";
import { BUSY, explain, GONE, NOT_ALLOWED, SIGNED_OUT } from "./errors.ts";

test("the server's own sentence comes first, whatever the status", () => {
  const said = "Báo cáo chạy quá lâu. Hãy chọn khoảng thời gian ngắn hơn hoặc ít page hơn.";
  assert.equal(explain(new HttpError(503, said, undefined, said)), said);
  assert.equal(explain(new HttpError(409, "Tin này đã gửi.", undefined, "Tin này đã gửi.")), "Tin này đã gửi.");
});

test("without one, a sentence by status, never the raw status line", () => {
  assert.equal(explain(new HttpError(500, "500 internal")), BUSY);
  assert.equal(explain(new HttpError(502, "502 Bad Gateway")), BUSY);
  assert.equal(explain(new HttpError(401, "401 unauthorized")), SIGNED_OUT);
  assert.equal(explain(new HttpError(403, "403 forbidden")), NOT_ALLOWED);
  assert.equal(explain(new HttpError(404, "404 conversation not found in your scope")), GONE);
  assert.equal(explain(new HttpError(422, "422 bad")), "Chưa làm được. Hãy thử lại.");
  assert.equal(explain(new HttpError(422, "422 bad"), "Chưa lưu được."), "Chưa lưu được.");
});

test("no answer keeps what the request said to do; anything else is the fallback", () => {
  assert.equal(explain(new HttpError(0, "Máy chủ không trả lời. Kiểm tra mạng rồi thử lại.")), "Máy chủ không trả lời. Kiểm tra mạng rồi thử lại.");
  assert.equal(explain(new TypeError("x is undefined"), "Chưa tải được."), "Chưa tải được.");
});
