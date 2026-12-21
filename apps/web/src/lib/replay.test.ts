// What realtime changed while a list was being fetched is made again once the answer is in (replay.ts), against a real
// QueryClient: an answer the server read before the change must not take it back.
import assert from "node:assert/strict";
import { test } from "node:test";
import { QueryClient } from "@tanstack/react-query";
import { change, replayAfterFetch } from "./replay.ts";

type List = string[];

/** A fetch of `key` the test answers when it wants, with what the server had read. */
function slowFetch(qc: QueryClient, key: string[]) {
  let answer!: (data: List) => void;
  const done = qc.fetchQuery({ queryKey: key, queryFn: () => new Promise<List>((resolve) => (answer = resolve)) });
  return { answer: async (data: List) => (answer(data), await done, await settle()) };
}

/** The replay runs in a microtask after the cache's notification. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

const add = (item: string) => (old: List) => (old.includes(item) ? old : [...old, item]);

test("a change made while the list is fetched is made again on the answer", async () => {
  const qc = new QueryClient();
  const stop = replayAfterFetch(qc);
  const key = ["list", "during"];
  qc.setQueryData<List>(key, ["a"]);
  const fetch = slowFetch(qc, key);
  change<List>(qc, key, add("new"));
  assert.deepEqual(qc.getQueryData(key), ["a", "new"]);
  // Read by the server before the change: without the replay, "new" would be gone.
  await fetch.answer(["a"]);
  assert.deepEqual(qc.getQueryData(key), ["a", "new"]);
  stop();
});

test("a change that came before the first answer, with nothing cached yet, is made on it", async () => {
  const qc = new QueryClient();
  const stop = replayAfterFetch(qc);
  const key = ["list", "first"];
  const fetch = slowFetch(qc, key);
  change<List>(qc, key, add("new")); // nothing to change yet
  assert.equal(qc.getQueryData(key), undefined);
  await fetch.answer(["a"]);
  assert.deepEqual(qc.getQueryData(key), ["a", "new"]);
  stop();
});

test("a fetch that starts under one subscription and ends under the next still gets the change", async () => {
  // React mounts the page twice in development: the fetch starts, the subscription is made again, then the event
  // comes. With the start kept in the subscription, nothing was made again (a conversation stuck as provisional).
  const qc = new QueryClient();
  const first = replayAfterFetch(qc);
  const key = ["list", "remount"];
  const fetch = slowFetch(qc, key);
  first();
  const second = replayAfterFetch(qc);
  change<List>(qc, key, add("new"));
  await fetch.answer(["a"]);
  assert.deepEqual(qc.getQueryData(key), ["a", "new"]);
  second();
});

test("a change made before the fetch started is not made again: the answer has it already", async () => {
  const qc = new QueryClient();
  const stop = replayAfterFetch(qc);
  const key = ["list", "before"];
  qc.setQueryData<List>(key, ["a"]);
  let made = 0;
  change<List>(qc, key, (old) => (made++, add("old")(old)));
  const fetch = slowFetch(qc, key);
  await fetch.answer(["a", "old", "b"]);
  assert.deepEqual(qc.getQueryData(key), ["a", "old", "b"]);
  assert.equal(made, 1);
  stop();
});

test("a change of another list is not made on this one's answer", async () => {
  const qc = new QueryClient();
  const stop = replayAfterFetch(qc);
  const key = ["list", "this"];
  const other = ["list", "other"];
  qc.setQueryData<List>(key, ["a"]);
  qc.setQueryData<List>(other, ["x"]);
  const fetch = slowFetch(qc, key);
  change<List>(qc, other, add("y"));
  await fetch.answer(["a"]);
  assert.deepEqual(qc.getQueryData(key), ["a"]);
  assert.deepEqual(qc.getQueryData(other), ["x", "y"]);
  stop();
});
