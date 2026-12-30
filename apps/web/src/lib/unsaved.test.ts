// A reply whose POST failed here but that the server stored: once a timeline holds the stored copy, the local bubble
// and its "undelivered" mark go, however the copy came (socket event, POST answer, refetch after a reconnect).
import assert from "node:assert/strict";
import { test } from "node:test";
import { QueryClient } from "@tanstack/react-query";
import type { ConversationDto, MessageDto } from "./api.ts";
import { setUnsaved, unsavedReplies, watchStoredReplies, whenStored, whilePosting } from "./unsaved.ts";

globalThis.addEventListener ??= () => {};
globalThis.removeEventListener ??= () => {};

const conversation = { id: 7, channelId: "oa" } as ConversationDto;
const reply = (key: string, status: "sending" | "failed") =>
  ({ messageKey: key, id: null, conversationId: 7, externalMessageId: key.split(":")[1], delivery: { status } }) as MessageDto;

const timeline = (qc: QueryClient, items: Partial<MessageDto>[]) =>
  qc.setQueryData(["messages", 7], { pages: [{ items, nextCursor: null }], pageParams: [null] });

test("a reply marked failed goes once its stored copy is in a timeline, its files with it", () => {
  const qc = new QueryClient();
  const stop = watchStoredReplies(qc);
  const released: string[] = [];
  whenStored(({ message }) => released.push(message.messageKey));
  setUnsaved("oa:out-a", { conversation, message: reply("oa:out-a", "failed") });
  setUnsaved("oa:out-b", { conversation, message: reply("oa:out-b", "failed") });

  // The local copy itself (no id) is not the stored one.
  timeline(qc, [{ messageKey: "oa:out-a", id: null }]);
  assert.equal(unsavedReplies().size, 2);

  timeline(qc, [{ messageKey: "oa:out-a", id: 41 }]);
  assert.deepEqual([...unsavedReplies().keys()], ["oa:out-b"]);
  assert.deepEqual(released, ["oa:out-a"]);
  setUnsaved("oa:out-b", null);
  stop();
});

test("a stored copy seen while the POST runs tells it not to mark the reply failed", async () => {
  const qc = new QueryClient();
  const stop = watchStoredReplies(qc);
  setUnsaved("oa:out-c", { conversation, message: reply("oa:out-c", "sending") });
  const seen = await whilePosting("oa:out-c", async (stored) => {
    assert.equal(stored(), false);
    timeline(qc, [{ messageKey: "oa:out-c", id: 42 }]);
    return stored();
  });
  assert.equal(seen, true);
  assert.equal(unsavedReplies().size, 0);
  // Forgotten once the POST is over.
  assert.equal(await whilePosting("oa:out-c", async (stored) => stored()), false);
  stop();
});
