// How realtime events change the cached lists (timeline.ts): the inbox shows a message at once, replaces it by the
// stored copy, never moves backwards when events cross, and follows a conversation that changes hands.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { AssignmentMe } from "./api.ts";
import { customerLabel, provisionalId } from "./api.ts";
import {
  canSee,
  flattenConversations,
  mayHoldContact,
  upsertMessage,
  withAssignment,
  withCustomer,
  withPendingMessage,
  withRead,
  withReadElsewhere,
  withStoredMessage,
} from "./timeline.ts";
import { at, conv, items, msg, pages, reply } from "./testing.ts";

const keys = (data: ReturnType<typeof pages<{ messageKey: string }>>) => items(data).map((p) => p.map((m) => m.messageKey));
const ids = (data: ReturnType<typeof pages<{ id: number }>>) => items(data).map((p) => p.map((c) => c.id));

// ------------------------------------------------------------------------------------------------------------
// The timeline of a conversation (newest first on page 1)

test("a new message goes first on page 1", () => {
  const data = pages([msg("b"), msg("a")], [msg("old")]);
  const next = upsertMessage(data, msg("c"));
  assert.deepEqual(keys(next)[0].map((k) => k.split(":")[1]), ["c", "b", "a"]);
  assert.equal(next.pages[1], data.pages[1]);
});

test("the stored copy replaces the pending one in place", () => {
  const pending = msg("a", { state: "pending", id: null });
  const data = pages([pending, msg("z")]);
  const stored = msg("a", { id: 42 });
  const next = upsertMessage(data, stored);
  assert.equal(items(next)[0][0], stored);
  assert.equal(items(next)[0].length, 2);
});

test("a pending copy arriving after the stored one changes nothing", () => {
  const data = pages([msg("a", { id: 42 })]);
  assert.equal(upsertMessage(data, msg("a", { state: "pending", id: null })), data);
});

test("a reply never goes back to an older delivery state; the same version is taken", () => {
  const seen = reply("r", { version: 5, seenAt: at(3) });
  const data = pages([seen]);
  assert.equal(upsertMessage(data, reply("r", { version: 4 })), data);
  const again = reply("r", { version: 5, seenAt: at(3), receivedAt: at(2) });
  assert.equal(items(upsertMessage(data, again))[0][0], again);
  const newer = reply("r", { version: 6, status: "failed" });
  assert.equal(items(upsertMessage(data, newer))[0][0], newer);
});

test("a message is found on any page, not only the first", () => {
  const data = pages([msg("b")], [msg("a", { state: "pending", id: null })]);
  const next = upsertMessage(data, msg("a", { id: 9 }));
  assert.deepEqual(keys(next), keys(data));
  assert.equal(items(next)[1][0].id, 9);
});

// ------------------------------------------------------------------------------------------------------------
// The conversation list

test("a pending message puts its conversation first, one more unread, with its preview", () => {
  const data = pages([conv(1), conv(2, { unreadCount: 2, lastMessageAt: at(0) })]);
  const m = msg("new", { externalConversationId: "conv-2", sentAt: at(5), content: "Còn hàng không" });
  const { data: next, conversationId } = withPendingMessage(data, m);
  assert.equal(conversationId, 2);
  const [first] = items(next)[0];
  assert.deepEqual(
    [first.id, first.unreadCount, first.lastMessagePreview, first.lastMessageAt, first.lastMessageOutbound],
    [2, 3, "Còn hàng không", at(5), false],
  );
  assert.deepEqual(ids(next), [[2, 1]]);
});

test("a pending message older than the last one counts as unread but keeps the preview", () => {
  const data = pages([conv(1, { lastMessageAt: at(10), lastMessagePreview: "mới nhất" })]);
  const { data: next } = withPendingMessage(data, msg("late", { externalConversationId: "conv-1", sentAt: at(1) }));
  const [c] = items(next)[0];
  assert.deepEqual([c.unreadCount, c.lastMessagePreview, c.lastMessageAt], [1, "mới nhất", at(10)]);
});

test("a first message from a new customer makes a provisional conversation, replaced once stored", () => {
  const data = pages([conv(1)]);
  const m = msg("hi", { externalConversationId: "conv-new", senderId: "cust-new", content: "Xin chào" });
  const { data: next, conversationId } = withPendingMessage(data, m);
  assert.equal(conversationId, provisionalId(m.channelId, "conv-new"));
  assert.ok(conversationId < 0);
  const [first] = items(next)[0];
  assert.deepEqual([first.id, first.externalCustomerId, first.unreadCount, first.lastMessagePreview], [conversationId, "cust-new", 1, "Xin chào"]);
  // The stored conversation (same channel + external id) takes its place: one entry, the real id.
  const stored = conv(77, { externalConversationId: "conv-new", updatedAt: at(1) });
  assert.deepEqual(ids(withStoredMessage(next, stored)), [[77, 1]]);
});

test("a stored message never brings back an older copy of its conversation", () => {
  const newer = conv(1, { updatedAt: at(9), unreadCount: 4 });
  const data = pages([conv(2), newer]);
  const next = withStoredMessage(data, conv(1, { updatedAt: at(3), unreadCount: 1 }));
  assert.equal(items(next)[0][0], newer);
});

test("the same conversation on two pages is listed once, first copy wins", () => {
  const first = conv(1, { unreadCount: 5 });
  const list = flattenConversations(pages([first, conv(2)], [conv(1), conv(3)]));
  assert.deepEqual(
    list.map((c) => c.id),
    [1, 2, 3],
  );
  assert.equal(list[0], first);
  assert.deepEqual(flattenConversations(undefined), []);
});

test("a mark-as-read answer takes its unread count, unless the list is newer", () => {
  const data = pages([conv(1, { unreadCount: 3, updatedAt: at(5) }), conv(2, { unreadCount: 1 })]);
  const read = withRead(data, conv(1, { unreadCount: 0, updatedAt: at(5) }));
  assert.deepEqual(
    items(read)[0].map((c) => c.unreadCount),
    [0, 1],
  );
  // A message came after the answer was made: keep the list's count.
  const stale = withRead(data, conv(1, { unreadCount: 0, updatedAt: at(4) }));
  assert.equal(items(stale)[0][0].unreadCount, 3);
});

test("read on another screen: no longer unread, unless a newer message came after that read", () => {
  const data = pages([conv(1, { unreadCount: 2, lastMessageAt: at(5) }), conv(2, { unreadCount: 1, lastMessageAt: at(5) })]);
  // Same instant, written as PostgreSQL writes it.
  const same = at(5).replace("Z", "+00:00");
  const read = withReadElsewhere(data, { conversationId: 1, lastMessageAt: same });
  assert.deepEqual(items(read)[0].map((c) => c.unreadCount), [0, 1]);
  assert.equal(items(read)[0][1], data.pages[0].items[1], "the others untouched");
  // Read up to 09:04, but 09:05 is here: that one is still unread.
  assert.equal(items(withReadElsewhere(data, { conversationId: 1, lastMessageAt: at(4) }))[0][0].unreadCount, 2);
  // Already read: the same list back.
  assert.equal(withReadElsewhere(read, { conversationId: 1, lastMessageAt: same }).pages[0].items[0], read.pages[0].items[0]);
});

test("a change of the customer takes their name and phone, in place, and nothing else", () => {
  const data = pages([conv(1, { unreadCount: 3, customerName: "Cũ", customerPhone: "0909123456" }), conv(2)]);
  const next = withCustomer(data, conv(1, { unreadCount: 0, customerName: "Chị Lan" }));
  const [first, second] = items(next)[0];
  assert.deepEqual([first.id, first.unreadCount, first.customerName, first.customerPhone], [1, 3, "Chị Lan", null]);
  assert.equal(second, data.pages[0].items[1]);
  assert.equal(customerLabel(first), "Chị Lan");
  assert.equal(customerLabel(second), second.externalCustomerId);
});

test("a text that may hold a phone or email reloads the customer details, others do not", () => {
  for (const s of ["sdt 0909.123.456", "+84 909 123 456", "0909-123-456", "mail lan@gmail.com"]) assert.ok(mayHoldContact(s), s);
  for (const s of ["giá 1.250.000đ?", "còn hàng không", "", null, "mã đơn 12345"]) assert.ok(!mayHoldContact(s), String(s));
});

// ------------------------------------------------------------------------------------------------------------
// Chia hội thoại: who sees what

const me = (over: Partial<AssignmentMe["visibility"]> = {}, staffId = 7): AssignmentMe => ({
  staffId,
  enabled: true,
  mode: "staff",
  selfStatus: true,
  receiving: true,
  canAssign: false,
  visibility: { all: false, channels: [], teams: [], ...over },
  teams: [],
});

test("an agent sees only the conversations given to them or to their team", () => {
  const agent = me({ teams: [3] });
  assert.equal(canSee(agent, conv(1, { assigneeId: 7 })), true);
  assert.equal(canSee(agent, conv(1, { assigneeId: 8 })), false);
  assert.equal(canSee(agent, conv(1, { assigneeId: null })), false);
  assert.equal(canSee(agent, conv(1, { teamId: 3 })), true);
  assert.equal(canSee(agent, conv(1, { teamId: 4 })), false);
});

test("'Xem tất cả hội thoại', a whole page, or not known yet: everything is seen", () => {
  assert.equal(canSee(me({ all: true }), conv(1, { assigneeId: 8 })), true);
  assert.equal(canSee(me({ channels: ["oa-test-001"] }), conv(1, { assigneeId: 8 })), true);
  assert.equal(canSee(me({ channels: ["oa-test-002"] }), conv(1, { assigneeId: 8 })), false);
  assert.equal(canSee(undefined, conv(1, { assigneeId: 8 })), true);
});

test("a conversation given away leaves the list of someone who no longer sees it", () => {
  const data = pages([conv(1), conv(2)], [conv(3)]);
  assert.deepEqual(ids(withAssignment(data, conv(3, { assigneeId: 8 }), false)), [[1, 2], []]);
  // Not in the list: nothing to do.
  assert.equal(withAssignment(data, conv(9), false), data);
});

test("a conversation given to me comes first in my list", () => {
  const data = pages([conv(1)]);
  const given = conv(5, { assigneeId: 7, assignmentVersion: 1 });
  assert.deepEqual(ids(withAssignment(data, given, true)), [[5, 1]]);
});

test("a listed conversation takes its new owner, but an older assignment event is ignored", () => {
  const data = pages([conv(1, { assigneeId: 7, assignmentVersion: 3 })]);
  const newer = withAssignment(data, conv(1, { assigneeId: 8, teamId: null, assignmentVersion: 4 }), true);
  assert.deepEqual([items(newer)[0][0].assigneeId, items(newer)[0][0].assignmentVersion], [8, 4]);
  const older = withAssignment(data, conv(1, { assigneeId: 9, assignmentVersion: 2 }), true);
  assert.equal(items(older)[0][0].assigneeId, 7);
});
