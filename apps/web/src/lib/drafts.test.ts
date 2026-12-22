// Drafts kept across a reload (drafts.ts): per person signed in, without files picked on this computer, dropped after
// a week, and a tab writes only the drafts it changed.
import assert from "node:assert/strict";
import { mock, test } from "node:test";
import type { Draft } from "./drafts.ts";
import type { PickedFile } from "./files.ts";

// A browser enough for drafts.ts: its storage, and the page going away.
const store = new Map<string, string>();
const leaving: (() => void)[] = [];
Object.assign(globalThis, {
  localStorage: {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
    removeItem: (k: string) => void store.delete(k),
  },
  window: { addEventListener: (type: string, l: () => void) => type === "pagehide" && leaving.push(l) },
});
const { draftOf, openDrafts, readStored, saveDraft, storable } = await import("./drafts.ts");

const DAY = 24 * 60 * 60 * 1000;
const local: PickedFile = { type: "image", name: "a.jpg", size: 1, url: "blob:x", file: {} as File };
const quick: PickedFile = { type: "file", name: "b.pdf", size: 2, url: "/media/m1", from: "m1" };
const draft = (text: string, picked: PickedFile[] = []): Draft => ({ text, picked, following: [], quoting: null, textFirst: false });
const leave = () => leaving.forEach((l) => l());
const saved = (staffId: number) => JSON.parse(store.get(`mtm.drafts.v1.${staffId}`) ?? "{}");

test("a file picked on this computer is not kept, one of a quick message is", () => {
  const kept = storable({ ...draft("x", [local, quick]), following: [{ content: "y", files: [local, quick], textFirst: false }] });
  assert.deepEqual(kept.picked, [quick]);
  assert.deepEqual(kept.following[0].files, [quick]);
});

test("what is stored is read back only when it is a draft and less than a week old", () => {
  const now = 10 * DAY;
  const raw = JSON.stringify({
    fresh: { at: now - DAY, draft: draft("còn") },
    old: { at: now - 8 * DAY, draft: draft("cũ") },
    broken: { at: now, draft: { text: 1 } },
    none: null,
  });
  assert.deepEqual(Object.keys(readStored(raw, now)), ["fresh"]);
  assert.deepEqual(readStored("not json", now), {});
  assert.deepEqual(readStored(null, now), {});
});

test("a draft is written for the person signed in and comes back after a reload; a sent one goes", () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    openDrafts(7);
    saveDraft("oa:1", draft("Chưa gửi"));
    assert.equal(saved(7)["oa:1"], undefined, "waits for the typing to stop");
    mock.timers.tick(400);
    assert.equal(saved(7)["oa:1"].draft.text, "Chưa gửi");

    // Another person on the same browser does not get it.
    openDrafts(8);
    assert.equal(draftOf("oa:1").text, "");
    openDrafts(7);
    assert.equal(draftOf("oa:1").text, "Chưa gửi");

    // Sent: the composer is empty again, and the page going away writes it at once.
    saveDraft("oa:1", draft(""));
    leave();
    assert.equal(store.has("mtm.drafts.v1.7"), false);
  } finally {
    mock.timers.reset();
  }
});

test("a tab writes only the drafts it changed: another tab's stay", () => {
  openDrafts(9);
  // Written by another tab after this one read the storage.
  store.set("mtm.drafts.v1.9", JSON.stringify({ "oa:other": { at: Date.now(), draft: draft("tab khác") } }));
  saveDraft("oa:mine", draft("tab này"));
  leave();
  assert.deepEqual(Object.keys(saved(9)).sort(), ["oa:mine", "oa:other"]);
});
