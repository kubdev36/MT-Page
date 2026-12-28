// What the web UI and the backend must agree on (api.ts).
import assert from "node:assert/strict";
import { test } from "node:test";
import { fetchWithin, HttpError, isNewer, messagePreview, needsAttention, provisionalId, socketUrl } from "./api.ts";
import { msg, reply } from "./testing.ts";

test("a provisional conversation id is the backend's (contracts::provisional_conversation_id)", () => {
  // Same pinned values as the Rust test provisional_id_is_negative_stable_and_js_safe.
  assert.equal(provisionalId("oa-test-001", "conv-1"), -2_165_430_096_951_829);
  assert.equal(provisionalId("oa-test-002", "Khách Việt"), -814_416_500_983_544);
  const id = provisionalId("oa-test-001", "conv-2");
  assert.ok(id < 0 && Number.isSafeInteger(id));
});

test("stored beats pending, whatever the order", () => {
  const pending = msg("a", { state: "pending" });
  const stored = msg("a");
  assert.equal(isNewer(stored, pending), true);
  assert.equal(isNewer(pending, stored), false);
  assert.equal(isNewer(pending, pending), true);
});

test("between two copies of a reply, the higher delivery version wins", () => {
  assert.equal(isNewer(reply("r", { version: 3 }), reply("r", { version: 2 })), true);
  assert.equal(isNewer(reply("r", { version: 2 }), reply("r", { version: 3 })), false);
  assert.equal(isNewer(reply("r", { version: 3 }), reply("r", { version: 3 })), true);
});

test("a failed or unknown reply needs attention until an agent dismissed it", () => {
  const d = reply("r").delivery!;
  assert.equal(needsAttention({ ...d, status: "failed" }), true);
  assert.equal(needsAttention({ ...d, status: "unknown" }), true);
  assert.equal(needsAttention({ ...d, status: "failed", dismissed: true }), false);
  assert.equal(needsAttention(d), false);
  assert.equal(needsAttention(undefined), false);
});

test("the list's preview of a message without text names what it holds", () => {
  const only = (a: Parameters<typeof messagePreview>[0]["attachments"]) => messagePreview({ content: "", attachments: a });
  assert.equal(messagePreview({ content: "Chào", attachments: [{ id: "1", type: "image" }] }), "Chào");
  assert.equal(only([{ id: "1", type: "image" }]), "[Hình ảnh]");
  assert.equal(only([{ id: "1", type: "file", name: "bao-gia.pdf" }]), "[File] bao-gia.pdf");
  assert.equal(only([{ id: "1", type: "audio" }]), "[Tin thoại]");
  assert.equal(only([{ id: "1", type: "unsupported" }]), "[Tin chưa hỗ trợ]");
  assert.equal(only([{ id: "1", type: "link", link: { url: "https://x.vn", hasThumbnail: false } }]), "[Liên kết] https://x.vn");
  assert.equal(only([]), "");
});

test("no answer, 409 and a busy server are worth retrying; a refusal is not", () => {
  assert.deepEqual(
    [0, 409, 502, 503, 504].map((s) => new HttpError(s, "").retryable),
    [true, true, true, true, true],
  );
  assert.deepEqual(
    [400, 401, 403, 404, 500].map((s) => new HttpError(s, "").retryable),
    [false, false, false, false, false],
  );
  assert.equal(new HttpError(409, "trùng", "shortcut").conflict, "shortcut");
});

test("the socket goes to port 3001 of the page's host, or where NEXT_PUBLIC_WS_URL says", () => {
  const dev = { protocol: "http:", hostname: "localhost", host: "localhost:3000" };
  const prod = { protocol: "https:", hostname: "chat.example.vn", host: "chat.example.vn" };
  assert.equal(socketUrl(undefined, dev), "ws://localhost:3001/ws");
  assert.equal(socketUrl(undefined, prod), "wss://chat.example.vn:3001/ws");
  // Behind nginx: the same host and port as the page, wss under https.
  assert.equal(socketUrl("/ws", prod), "wss://chat.example.vn/ws");
  assert.equal(socketUrl("/ws", { ...prod, host: "chat.example.vn:8443" }), "wss://chat.example.vn:8443/ws");
  assert.equal(socketUrl("wss://api.example.vn/ws", prod), "wss://api.example.vn/ws");
});

/** A fetch that never answers, but stops when its signal says so, as the browser's does. */
const hanging: typeof fetch = (_url, init) =>
  new Promise((_, reject) => init?.signal?.addEventListener("abort", () => reject(init.signal!.reason)));

test("a request that hangs ends as no answer (0, retried as is), not as a reply sending for ever", async () => {
  const started = Date.now();
  await assert.rejects(fetchWithin("/api/x", { method: "POST" }, 50, hanging), (e) => {
    assert.ok(e instanceof HttpError);
    assert.equal(e.status, 0);
    assert.equal(e.retryable, true);
    return true;
  });
  assert.ok(Date.now() - started < 2_000);
});

test("an answer whose body never ends counts as no answer too", async () => {
  const slowBody: typeof fetch = async (_url, init) =>
    ({ status: 200, statusText: "OK", text: () => hanging("", init) as unknown as Promise<string> }) as Response;
  await assert.rejects(fetchWithin("/api/x", undefined, 50, slowBody), (e) => e instanceof HttpError && e.status === 0);
});

test("stopped by the caller (a search cancelled): its AbortError, not a network error", async () => {
  const own = new AbortController();
  const pending = fetchWithin("/api/x", { signal: own.signal }, 10_000, hanging);
  own.abort();
  await assert.rejects(pending, (e) => !(e instanceof HttpError) && (e as Error).name === "AbortError");
});

test("no connection at all: 0, with a sentence for the agent", async () => {
  const down: typeof fetch = async () => {
    throw new TypeError("Failed to fetch");
  };
  await assert.rejects(fetchWithin("/api/x", undefined, 1_000, down), (e) => {
    assert.ok(e instanceof HttpError && e.status === 0);
    assert.match(e.message, /Kiểm tra mạng/);
    return true;
  });
});

test("the answer comes back read: JSON, nothing for 204, and a proxy's page as an empty body", async () => {
  const answering = (status: number, text: string): typeof fetch => async () =>
    ({ status, statusText: "x", text: async () => text }) as Response;
  assert.deepEqual((await fetchWithin("/api/x", undefined, 1_000, answering(200, '{"a":1}'))).body, { a: 1 });
  assert.equal((await fetchWithin("/api/x", undefined, 1_000, answering(204, ""))).body, null);
  assert.deepEqual((await fetchWithin("/api/x", undefined, 1_000, answering(502, "<html>Bad gateway</html>"))).body, {});
});
