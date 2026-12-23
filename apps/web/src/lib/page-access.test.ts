import assert from "node:assert/strict";
import { test } from "node:test";
import { pagesOf, withPages, withoutPages } from "./page-access.ts";

const connected = ["oa-1", "oa-2", "oa-3"];

test("a director, or someone given every page, has every connected page; otherwise only theirs", () => {
  assert.deepEqual(pagesOf({ role: "director", pageAccess: { all: false, channels: ["oa-2"] } }, connected), connected);
  assert.deepEqual(pagesOf({ role: "agent", pageAccess: { all: true, channels: [] } }, connected), connected);
  // In the order of the connected pages; one no longer connected is left out.
  assert.deepEqual(pagesOf({ role: "agent", pageAccess: { all: false, channels: ["oa-3", "gone", "oa-1"] } }, connected), [
    "oa-1",
    "oa-3",
  ]);
});

test("Gắn page adds to the list, and leaves every page as it is", () => {
  assert.deepEqual(withPages({ all: false, channels: ["oa-3"] }, connected, ["oa-1", "oa-3"]), { all: false, channels: ["oa-1", "oa-3"] });
  assert.deepEqual(withPages({ all: true, channels: [] }, connected, ["oa-1"]), { all: true, channels: [] });
});

test("Gỡ page takes pages out, from every page too, but never the last one", () => {
  assert.deepEqual(withoutPages({ all: true, channels: [] }, connected, ["oa-2"]), { all: false, channels: ["oa-1", "oa-3"] });
  assert.deepEqual(withoutPages({ all: false, channels: ["oa-1", "oa-2"] }, connected, ["oa-1"]), { all: false, channels: ["oa-2"] });
  assert.equal(withoutPages({ all: false, channels: ["oa-1"] }, connected, ["oa-1"]), null);
});
