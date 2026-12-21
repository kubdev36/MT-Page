// What realtime changed while a list was being fetched, made again once the answer is in. Out of realtime.ts, with
// no imports of the app, so that the unit tests run it in Node against a real QueryClient (replay.test.ts).
import { hashKey, type QueryClient, type QueryKey } from "@tanstack/react-query";

/**
 * A change realtime made to a cached list. A list fetched meanwhile answers with what the server had when it read,
 * which may be older: written over the cache, it would take the change back (a new conversation gone from the list,
 * one stuck as "Đang tạo hội thoại…"). So the changes are kept a minute, and made again once such an answer is in;
 * they never move anything backwards, so making one twice is harmless.
 */
type Change = { seq: number; at: number; queryHash: string; apply: () => void };
let changes: Change[] = [];
let lastSeq = 0;
const KEEP_MS = 60_000;
/**
 * Per list, `lastSeq` when its fetch under way started. Here and not in the subscription: a fetch that starts before
 * it, or under one subscription and ends under the next (React mounts the page twice in development), would end
 * with no start known and nothing made again, leaving a new conversation stuck as "Đang tạo hội thoại…".
 */
const started = new Map<string, number>();

/** Change a cached list now, and again after a fetch of it that was under way (see replayAfterFetch). */
export function change<T>(qc: QueryClient, queryKey: QueryKey, update: (old: T) => T) {
  const apply = () => qc.setQueryData<T>(queryKey, (old) => (old === undefined ? old : update(old)));
  apply();
  const now = Date.now();
  changes.push({ seq: ++lastSeq, at: now, queryHash: hashKey(queryKey), apply });
  if (changes[0].at < now - KEEP_MS || changes.length > 2000) changes = changes.filter((c) => c.at >= now - KEEP_MS).slice(-2000);
}

/** Makes again the changes realtime made to a list while it was being fetched, once the answer is in the cache. */
export function replayAfterFetch(qc: QueryClient) {
  return qc.getQueryCache().subscribe((e) => {
    if (e.type !== "updated") return;
    const hash = e.query.queryHash;
    if (e.action.type === "fetch") started.set(hash, lastSeq);
    else if (e.action.type === "error") started.delete(hash);
    // Not "manual": that is setQueryData, our own changes.
    else if (e.action.type === "success" && !e.action.manual) {
      const from = started.get(hash);
      started.delete(hash);
      if (from === undefined || from === lastSeq) return;
      const missed = changes.filter((c) => c.seq > from && c.queryHash === hash);
      // Out of the cache's notification, which is still going on.
      if (missed.length > 0) queueMicrotask(() => missed.forEach((c) => c.apply()));
    }
  });
}
