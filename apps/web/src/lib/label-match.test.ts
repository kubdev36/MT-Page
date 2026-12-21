// "Lọc hội thoại theo nhãn": one of the labels, all of them, or none but them; deleted labels do not count.
import assert from "node:assert/strict";
import { test } from "node:test";
import { matchesLabels } from "./label-match.ts";

const existing = new Set([1, 2, 3]);
const has = (...labelIds: number[]) => ({ labelIds });

test("one of the labels chosen", () => {
  assert.ok(matchesLabels(has(1, 3), [1, 2], existing, "any"));
  assert.ok(!matchesLabels(has(3), [1, 2], existing, "any"));
});

test("all of the labels chosen, others allowed", () => {
  assert.ok(matchesLabels(has(1, 2, 3), [1, 2], existing, "all"));
  assert.ok(!matchesLabels(has(1), [1, 2], existing, "all"));
});

test("only the labels chosen: at least one, and no other but deleted ones", () => {
  assert.ok(matchesLabels(has(1), [1, 2], existing, "only"));
  assert.ok(matchesLabels(has(1, 2, 99), [1, 2], existing, "only"));
  assert.ok(!matchesLabels(has(1, 3), [1, 2], existing, "only"));
  assert.ok(!matchesLabels(has(99), [1, 2], existing, "only"));
});

test("without a label, deleted ones do not count; no filter keeps all", () => {
  assert.ok(matchesLabels(has(99), "none", existing));
  assert.ok(!matchesLabels(has(2), "none", existing));
  assert.ok(matchesLabels(has(2), null, existing, "only"));
});
