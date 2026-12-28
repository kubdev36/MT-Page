import assert from "node:assert/strict";
import { test } from "node:test";
import { reconnectDelay, silent } from "./heartbeat.ts";

test("reconnecting waits longer each time, up to 10 s, never the same for every screen", () => {
  assert.equal(reconnectDelay(1, () => 0), 500);
  assert.equal(reconnectDelay(1, () => 1), 1_000);
  assert.equal(reconnectDelay(3, () => 0.5), 3_000);
  assert.equal(reconnectDelay(9, () => 1), 10_000);
  assert.equal(reconnectDelay(9, () => 0), 5_000);
  const screens = Array.from({ length: 20 }, () => reconnectDelay(4));
  assert.ok(new Set(screens).size > 1, "spread out");
  assert.ok(screens.every((d) => d >= 4_000 && d <= 8_000));
});

test("a socket is dead when a server that answers pings said nothing since the last one", () => {
  // Answered (pong or any event after the ping): alive.
  assert.equal(silent(1_000, 1_500, true), false);
  // Nothing since the ping, a heartbeat ago: dead.
  assert.equal(silent(1_000, 900, true), true);
  // No ping sent yet: nothing to judge.
  assert.equal(silent(null, 0, true), false);
  // A server that never answered pings (older than the page): never taken for dead.
  assert.equal(silent(1_000, 900, false), false);
});
