// The row a scrolled conversation list keeps in place when its rows change (list-anchor.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { type HeldRow, rowToKeep } from "./list-anchor.ts";

/** Rows c10..c14 in view, the view's top 30 px below the top of c10. */
const inView: HeldRow[] = [10, 11, 12, 13, 14].map((i) => ({ key: `c${i}`, index: i, offset: i === 10 ? 30 : -100 * (i - 10) + 30 }));
const order = (keys: string[]) => (key: string) => {
  const i = keys.indexOf(key);
  return i < 0 ? undefined : i;
};
const list = (n: number) => Array.from({ length: n }, (_, i) => `c${i}`);

test("a conversation from below comes to the top: the rows in view stay, each one down", () => {
  const keys = list(30);
  const after = ["c25", ...keys.filter((k) => k !== "c25")];
  assert.deepEqual(rowToKeep(inView, order(after)), { index: 11, offset: 30 });
});

test("the top row in view gets a message: the others stay, the list does not go to the top", () => {
  const keys = list(30);
  const after = ["c10", ...keys.filter((k) => k !== "c10")];
  // c11 has not moved: kept where it was.
  assert.deepEqual(rowToKeep(inView, order(after)), { index: 11, offset: -70 });
});

test("a row in view gets a message: the rows above it in view stay", () => {
  const keys = list(30);
  const after = ["c12", ...keys.filter((k) => k !== "c12")];
  assert.deepEqual(rowToKeep(inView, order(after)), { index: 11, offset: 30 });
});

test("a row above the view leaves the list: the rows in view stay, each one up", () => {
  const after = list(30).filter((k) => k !== "c3");
  assert.deepEqual(rowToKeep(inView, order(after)), { index: 9, offset: 30 });
});

test("the top row in view leaves the list (filtered out): the next one stays", () => {
  const after = list(30).filter((k) => k !== "c10");
  assert.deepEqual(rowToKeep(inView, order(after)), { index: 10, offset: -70 });
});

test("nothing that was in view is left: nothing to keep", () => {
  assert.equal(rowToKeep(inView, order(["x", "y"])), undefined);
  assert.equal(rowToKeep([], order(list(5))), undefined);
});
