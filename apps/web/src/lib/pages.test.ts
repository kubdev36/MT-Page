import assert from "node:assert/strict";
import { test } from "node:test";

import {
  allPages,
  choosePagesUrl,
  ofPlatform,
  type PageDto,
  pageName,
  platformCounts,
  setPages,
  workPages,
} from "./pages.ts";

const page = (id: string, over: Partial<PageDto> = {}): PageDto => ({
  id,
  platform: "zalo_oa",
  name: id.toUpperCase(),
  externalId: null,
  avatarUrl: null,
  status: "active",
  selected: false,
  ...over,
});

test("the chosen pages are worked on; names come from the list", () => {
  setPages([page("a", { selected: true }), page("b"), page("c", { selected: true })]);
  assert.deepEqual(workPages(), ["a", "c"]);
  assert.deepEqual(allPages(), ["a", "b", "c"]);
  assert.equal(pageName("b"), "B");
  assert.equal(pageName("unknown"), "unknown");
});

test("the left column counts each platform that has pages", () => {
  const pages = [page("a"), page("b", { platform: "zalo_personal" }), page("c")];
  assert.deepEqual(platformCounts(pages), [
    ["zalo_oa", "Zalo OA", 2],
    ["zalo_personal", "Zalo cá nhân", 1],
  ]);
  assert.deepEqual(
    ofPlatform(pages, "zalo_personal").map((p) => p.id),
    ["b"],
  );
  assert.equal(ofPlatform(pages, null).length, 3);
});

test("choosing comes back to where the person was", () => {
  assert.equal(choosePagesUrl("/"), "/pages");
  assert.equal(choosePagesUrl("/reports/staff?tab=1"), "/pages?next=%2Freports%2Fstaff%3Ftab%3D1");
});
