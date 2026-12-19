// The chat panel's decisions (chat.ts). `pnpm --filter mtm-web test`.
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  attachmentsByKind,
  canQuote,
  deliveryLine,
  deliveryMarks,
  findQuoted,
  finishEditing,
  insertText,
  appendLine,
  layoutMessages,
  MAX_REPLY_CHARS,
  missedCount,
  planSend,
  quoteOf,
  slashToken,
  type Compose,
} from "./chat.ts";
import type { Following } from "./drafts.ts";
import type { PickedFile } from "./files.ts";
import { clockTime } from "./format.ts";
import { at, msg, reply } from "./testing.ts";

const file = (name: string): PickedFile => ({ type: "file", name, size: 10, url: `blob:${name}` });
const image = (name: string): PickedFile => ({ type: "image", name, size: 10, url: `blob:${name}` });
const compose = (over: Partial<Compose>): Compose => ({ text: "", picked: [], following: [], quoting: null, textFirst: false, ...over });
const child = (content: string, files: PickedFile[] = [], textFirst = false): Following => ({ content, files, textFirst });

// ------------------------------------------------------------------------------------------------------------
// What "Gửi" sends

test("nothing typed, picked or following: nothing is sent", () => {
  assert.equal(planSend(compose({})), null);
  assert.equal(planSend(compose({ text: "   \n " })), null);
});

test("a text goes alone, trimmed", () => {
  assert.deepEqual(planSend(compose({ text: "  Chào anh \n" })), [{ content: "Chào anh", files: [] }]);
});

test("a text with pictures goes as one reply", () => {
  const picked = [image("a.png"), file("b.pdf")];
  assert.deepEqual(planSend(compose({ text: "Ảnh đây", picked })), [{ content: "Ảnh đây", files: picked }]);
});

test("pictures alone go without text", () => {
  const picked = [image("a.png")];
  assert.deepEqual(planSend(compose({ picked })), [{ content: "", files: picked }]);
});

test("'Ưu tiên gửi: chữ trước': the text, then the files as a message of their own", () => {
  const picked = [image("a.png")];
  assert.deepEqual(planSend(compose({ text: "Giá 5 triệu", picked, textFirst: true })), [{ content: "Giá 5 triệu" }, { files: picked }]);
  // Nothing to split without both.
  assert.deepEqual(planSend(compose({ text: "Chỉ chữ", textFirst: true })), [{ content: "Chỉ chữ", files: [] }]);
});

test("a quote rides on the text; pictures follow as their own message", () => {
  const quoted = msg("m1", { id: 5, content: "Còn hàng không?" });
  const picked = [image("a.png")];
  const plan = planSend(compose({ text: "Còn ạ", picked, quoting: quoted }));
  assert.deepEqual(plan, [{ content: "Còn ạ", quote: quoteOf(quoted) }, { files: picked }]);
});

test("a quote with files but no text is refused: Zalo quotes a text only", () => {
  const plan = planSend(compose({ picked: [image("a.png")], quoting: msg("m1", { id: 5 }) }));
  assert.ok(plan && "error" in plan);
  assert.match(plan.error, /trích dẫn kèm tin chữ/);
});

test("the child messages of a quick message follow in order, each with its own 'chữ trước'", () => {
  const plan = planSend(
    compose({
      text: "Dạ em gửi bảng giá",
      following: [child("Bảng giá", [file("gia.pdf")], true), child("", [image("anh.png")]), child("   "), child("Cảm ơn anh")],
    }),
  );
  assert.deepEqual(plan, [
    { content: "Dạ em gửi bảng giá", files: [] },
    { content: "Bảng giá" },
    { files: [file("gia.pdf")] },
    { content: "", files: [image("anh.png")] },
    // An empty child is not sent.
    { content: "Cảm ơn anh", files: [] },
  ]);
});

test("only child messages left: they are sent", () => {
  assert.deepEqual(planSend(compose({ following: [child("Một")] })), [{ content: "Một", files: [] }]);
});

// ------------------------------------------------------------------------------------------------------------
// Quotes

test("a customer's message can be quoted once stored; ours once the platform gave it an id", () => {
  assert.equal(canQuote(msg("m1", { id: 3 })), true);
  assert.equal(canQuote(msg("m1", { id: null, state: "pending" })), false);
  assert.equal(canQuote(reply("r1", { providerMessageId: "pm-1" }, { id: 4 })), true);
  assert.equal(canQuote(reply("r1", { providerMessageId: null, status: "sending" }, { id: 4 })), false);
});

test("a quote names the message as Zalo knows it", () => {
  assert.equal(quoteOf(msg("m1", { id: 3 })).id, "m1");
  assert.equal(quoteOf(reply("r1", { providerMessageId: "pm-9" }, { id: 4 })).id, "pm-9");
  assert.equal(quoteOf(msg("m1", { id: 3 })).message?.id, 3);
});

test("a quote without its message is found among the ones on screen", () => {
  const loaded = [msg("m1", { id: 3, content: "Hỏi giá" }), reply("r1", { providerMessageId: "pm-9" }, { id: 4 })];
  assert.equal(findQuoted({ id: "pm-9" }, loaded)?.id, 4);
  assert.equal(findQuoted({ id: "m1" }, loaded)?.content, "Hỏi giá");
  assert.equal(findQuoted({ id: "gone" }, loaded), undefined);
  const carried = quoteOf(loaded[0]).message!;
  assert.equal(findQuoted({ id: "other", message: carried }, []), carried);
});

// ------------------------------------------------------------------------------------------------------------
// The message list

test("a sender's messages close in time make one group; a day, a sender or 5 minutes start another", () => {
  const list = [
    msg("a", { sentAt: at(0) }),
    msg("b", { sentAt: at(4) }),
    msg("c", { sentAt: at(10) }), // 6 minutes later
    reply("d", {}, { sentAt: at(11) }), // another sender
    reply("e", {}, { sentAt: at(12), staffId: 8 }), // another agent
    msg("f", { sentAt: at(13, 1) }), // the next day
  ];
  const layout = layoutMessages(list).map(({ message, newDay, first, last }) => [message.externalMessageId, newDay, first, last]);
  assert.deepEqual(layout, [
    ["a", true, true, false],
    ["b", false, false, true],
    ["c", false, true, true],
    ["out-d", false, true, true],
    ["out-e", false, true, true],
    ["f", true, true, true],
  ]);
});

test("the delivery line goes under the newest reply and under the last one seen", () => {
  const list = [reply("r1", { seenAt: at(1) }), msg("m"), reply("r2", { seenAt: at(2) }), reply("r3")];
  assert.deepEqual(deliveryMarks(list), { newestReplyKey: list[3].messageKey, lastSeenKey: list[2].messageKey });
  assert.deepEqual(deliveryMarks([msg("m")]), { newestReplyKey: undefined, lastSeenKey: undefined });
});

test("the 'Có N tin mới' button counts from the first message missed", () => {
  const list = [msg("a"), msg("b"), msg("c"), msg("d")];
  assert.equal(missedCount(list, null), 0);
  assert.equal(missedCount(list, list[2].messageKey), 2);
  assert.equal(missedCount(list, list[3].messageKey), 1);
  assert.equal(missedCount(list, "not-loaded"), 0);
});

test("the delivery line says the furthest the reply went", () => {
  const d = reply("r").delivery!;
  assert.deepEqual(deliveryLine({ ...d, status: "sending" }), { stage: "sending", text: "Đang gửi…" });
  assert.deepEqual(deliveryLine(d), { stage: "sent", text: `Đã gửi ${clockTime(d.deliveredAt)}` });
  assert.deepEqual(deliveryLine({ ...d, receivedAt: at(3) }), { stage: "received", text: `Đã nhận ${clockTime(at(3))}` });
  // Seen without received (the platform told only that) still says seen.
  assert.deepEqual(deliveryLine({ ...d, seenAt: at(4) }), { stage: "seen", text: `Đã xem ${clockTime(at(4))}` });
});

test("attachments by kind; a message that is only its link shows the card alone", () => {
  const url = "https://minhtuanmobile.com/iphone";
  const m = msg("m", {
    content: ` ${url} `,
    attachments: [
      { id: "1", type: "image" },
      { id: "2", type: "link", link: { url, hasThumbnail: false } },
      { id: "3", type: "audio" },
      { id: "4", type: "unsupported" },
    ],
  });
  const parts = attachmentsByKind(m);
  assert.deepEqual(
    [parts.images.length, parts.links.length, parts.voices.length, parts.unsupported.length, parts.files.length],
    [1, 1, 1, 1, 0],
  );
  assert.equal(parts.onlyTheLink, true);
  assert.equal(attachmentsByKind({ ...m, content: `Xem ${url}` }).onlyTheLink, false);
  assert.deepEqual(attachmentsByKind({ ...m, attachments: undefined }).images, []);
});

// ------------------------------------------------------------------------------------------------------------
// The input

test("'/' starts a quick message search at the start or after a space, up to the caret", () => {
  assert.deepEqual(slashToken("/gia", 4), { start: 0, query: "gia" });
  assert.deepEqual(slashToken("Dạ /", 4), { start: 3, query: "" });
  assert.deepEqual(slashToken("Dạ /gi anh", 6), { start: 3, query: "gi" });
  assert.equal(slashToken("http://x", 8), null); // not after a space
  assert.equal(slashToken("1/2", 3), null);
  assert.equal(slashToken("/gia ", 5), null); // a space ends it
  assert.equal(slashToken(`/${"x".repeat(21)}`, 22), null); // too long for a shortcut
});

test("a quick message replaces the '/shortcut' and the caret goes after it", () => {
  assert.deepEqual(insertText("Dạ /gia", 3, 7, "Giá 5 triệu"), { text: "Dạ Giá 5 triệu", caret: 14 });
  assert.deepEqual(insertText("ab", 1, 1, "X"), { text: "aXb", caret: 2 });
  assert.equal(insertText("x".repeat(MAX_REPLY_CHARS), 0, 0, "y"), null);
  assert.ok(insertText("x".repeat(MAX_REPLY_CHARS - 1), 0, 0, "y"));
});

test("a store's address goes on a line of its own", () => {
  assert.equal(appendLine("", "12 Lê Lợi"), "12 Lê Lợi");
  assert.equal(appendLine("Dạ cửa hàng ở  \n", "12 Lê Lợi"), "Dạ cửa hàng ở\n12 Lê Lợi");
  assert.equal(appendLine("x".repeat(MAX_REPLY_CHARS), "12 Lê Lợi"), null);
});

test("a child message emptied while changing it is dropped, and the next one opened moves up", () => {
  const list = [child("Một"), child(""), child("Ba")];
  assert.deepEqual(finishEditing(list, 1, 2), { following: [child("Một"), child("Ba")], editing: 1 });
  assert.deepEqual(finishEditing(list, 1, 0), { following: [child("Một"), child("Ba")], editing: 0 });
  assert.deepEqual(finishEditing(list, 1, null), { following: [child("Một"), child("Ba")], editing: null });
  // Kept: it has text, or a file.
  assert.deepEqual(finishEditing(list, 0, 2), { following: list, editing: 2 });
  const withFile = [child("", [file("a.pdf")])];
  assert.deepEqual(finishEditing(withFile, 0, null), { following: withFile, editing: null });
  // Nothing being changed.
  assert.deepEqual(finishEditing(list, null, 1), { following: list, editing: 1 });
});
