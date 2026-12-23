import assert from "node:assert/strict";
import { test } from "node:test";

import { toCsv } from "./csv.ts";

test("a BOM, quoted cells, quotes doubled, CRLF", () => {
  assert.equal(toCsv([["Tên", "Số"], ['An "Bé"', "12"]]), '\uFEFF"Tên","Số"\r\n"An ""Bé""","12"');
});

test("a cell Excel would read as a formula gets an apostrophe first", () => {
  const cells = ['=HYPERLINK("http://x","Lan")', "+1", "-2", "@SUM(A1)", "\tx", "\rx"];
  assert.equal(
    toCsv([cells]),
    `\uFEFF"'=HYPERLINK(""http://x"",""Lan"")","'+1","'-2","'@SUM(A1)","'\tx","'\rx"`,
  );
  // Only at the start: inside a name they are plain text.
  assert.equal(toCsv([["Lan = Ngọc", "a-b", ""]]), '\uFEFF"Lan = Ngọc","a-b",""');
});
