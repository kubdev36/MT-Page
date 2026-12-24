// What each platform takes in a reply (send-rules.ts). `pnpm --filter mtm-web test`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { kindOf, outOfRules, refusedNotice, rulesOf, SERVER_RULES } from "./send-rules.ts";

const MB = 1024 * 1024;
const file = (name: string, type: string, size: number) => ({ name, type, size });

test("each platform takes its own pictures, within what the API takes", () => {
  const zalo = rulesOf("zalo_oa");
  const messenger = rulesOf("facebook");
  const png2mb = file("a.png", "image/png", 2 * MB);
  assert.equal(kindOf(png2mb, SERVER_RULES), "image");
  assert.equal(kindOf(png2mb, zalo), null, "Zalo: 1 MB");
  assert.equal(kindOf(png2mb, messenger), "image");
  assert.equal(kindOf(file("a.jpg", "image/jpeg", 900 * 1024), zalo), "image");
  assert.equal(kindOf(file("a.gif", "image/gif", MB), zalo), null, "no GIF on Zalo");
  assert.equal(kindOf(file("a.gif", "image/gif", MB), messenger), "image");
  assert.equal(kindOf(file("a.webp", "image/webp", MB), messenger), null);
  assert.equal(kindOf(file("a.png", "image/png", 9 * MB), messenger), null, "Messenger: 8 MB");
  assert.equal(kindOf(file("a.png", "image/png", 0), zalo), null, "empty");
});

test("files keep the API's types and size on every platform", () => {
  for (const r of [SERVER_RULES, rulesOf("zalo_oa"), rulesOf("facebook")]) {
    assert.equal(kindOf(file("bao-gia.PDF", "application/pdf", MB), r), "file");
    assert.equal(kindOf(file("bao-gia.pdf", "application/pdf", 6 * MB), r), null);
    assert.equal(kindOf(file("x.zip", "application/zip", MB), r), null);
  }
});

test("stickers are Zalo's: not on Messenger", () => {
  assert.equal(rulesOf("zalo_oa").stickers, true);
  assert.equal(rulesOf("facebook").stickers, false);
  assert.equal(rulesOf(null), SERVER_RULES, "a page not known yet");
});

test("the agent reads which platform refuses what", () => {
  assert.equal(refusedNotice(rulesOf("zalo_oa")), "Zalo chỉ nhận ảnh JPG, PNG (tối đa 1 MB) và file PDF, DOC, DOCX, CSV (tối đa 5 MB).");
  assert.match(refusedNotice(SERVER_RULES), /^Chỉ nhận ảnh JPG, PNG, GIF, WEBP \(tối đa 10 MB\)/);
  const quick = [
    { type: "file" as const, name: "a.pdf", size: MB },
    { type: "image" as const, name: "lon.png", size: 3 * MB },
  ];
  assert.equal(outOfRules(quick, rulesOf("facebook")), null);
  assert.equal(outOfRules(quick, rulesOf("zalo_oa")), 'Zalo không nhận "lon.png": chỉ nhận ảnh JPG, PNG (tối đa 1 MB).');
  assert.match(outOfRules([{ type: "image", name: "a.webp", size: 10, mime: "image/webp" }], rulesOf("facebook"))!, /Messenger/);
  assert.equal(outOfRules([{ type: "image", name: "ảnh", size: null }], rulesOf("zalo_oa")), null, "size not known: left to the worker");
});
