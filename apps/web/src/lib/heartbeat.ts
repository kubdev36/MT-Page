// The socket's timing (lib/realtime), apart so that the unit tests can load it.

/** How often the page asks the server whether the socket still carries anything ("ping", answered "pong"). */
export const HEARTBEAT_MS = 20_000;

/**
 * Wait before the `attempt`-th reconnection: doubling up to 10 s, then a random part of it. When the API restarts,
 * every screen loses its socket at the same moment; without the random part they would all come back together, and
 * again after each failure.
 */
export function reconnectDelay(attempt: number, random: () => number = Math.random) {
  const ceiling = Math.min(10_000, 500 * 2 ** Math.min(attempt, 5));
  return ceiling / 2 + random() * (ceiling / 2);
}

/**
 * Is the socket dead although the browser did not say so (Wi-Fi changed, a sleeping laptop, a proxy dropping it)?
 * Asked at each heartbeat: dead when the server answered pings before (`pongSeen`: an older server does not, and its
 * sockets must not be taken for dead) and nothing at all came since the last ping, a whole heartbeat ago.
 */
export function silent(lastPingAt: number | null, lastHeardAt: number, pongSeen: boolean) {
  return pongSeen && lastPingAt != null && lastHeardAt < lastPingAt;
}
