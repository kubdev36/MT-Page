// `pnpm --filter mtm-web test` (node --test; Node 24 runs TypeScript as is).
import assert from "node:assert/strict";
import { test } from "node:test";
import { loginUrl, nextPath } from "./next-path.ts";

const origin = "http://localhost:3000";
const go = (next: string) => nextPath(`?next=${encodeURIComponent(next)}`, origin);
const goRaw = (search: string) => nextPath(search, origin);

test("a path of this site is kept, with its query and anchor", () => {
  assert.equal(go("/labels"), "/labels");
  assert.equal(go("/labels?x=1#a"), "/labels?x=1#a");
  assert.equal(go("/conversations/5?tab=notes"), "/conversations/5?tab=notes");
});

test("nothing, or not a path: the inbox", () => {
  assert.equal(goRaw(""), "/");
  assert.equal(goRaw("?next="), "/");
  assert.equal(go("labels"), "/");
  assert.equal(go("javascript:alert(1)"), "/");
});

test("another site never", () => {
  for (const next of [
    "https://evil.example",
    "//evil.example",
    "/\\evil.example",
    "\\\\evil.example",
    "/\t/evil.example",
    "/\n/evil.example",
    "/\r/evil.example",
    " //evil.example",
    "///evil.example",
    "/\\/evil.example",
  ]) {
    assert.equal(go(next), "/", JSON.stringify(next));
  }
  // As they arrive in a link, percent-encoded.
  for (const search of ["?next=/%09/evil.example", "?next=/%0a/evil.example", "?next=/%5Cevil.example", "?next=%2F%2Fevil.example"]) {
    assert.equal(goRaw(search), "/", search);
  }
});

test("where toLogin sends the person is where they come back to", () => {
  assert.equal(loginUrl("/"), "/login");
  for (const here of ["/labels", "/conversations/5?tab=notes&q=a b", "/x?next=//evil.example"]) {
    const url = new URL(loginUrl(here), origin);
    assert.equal(url.pathname, "/login");
    assert.equal(nextPath(url.search, origin), new URL(here, origin).pathname + new URL(here, origin).search);
  }
});
