// Keeping a scrolled list in place when its rows change (the conversation list).

/** A row that was in view: its key, where it was, and how far the view's top was below its top. */
export type HeldRow = { key: string; index: number; offset: number };

/**
 * Of the rows that were in view, the one to keep where it was once the list changed, and how far below its top the
 * view's top goes. A conversation with a new message moves up to the top, out of the agent's way: the row kept is
 * the one moved down the most, or up the least, as every row the change did not touch moves alike (down one when a
 * conversation from below came to the top, up one when one above left). Among those, the topmost. Undefined when
 * none of them is in the list any more.
 */
export function rowToKeep(held: HeldRow[], indexOf: (key: string) => number | undefined): { index: number; offset: number } | undefined {
  let best: { index: number; offset: number; moved: number } | undefined;
  for (const h of held) {
    const index = indexOf(h.key);
    if (index === undefined) continue;
    const moved = index - h.index;
    if (!best || moved > best.moved) best = { index, offset: h.offset, moved };
  }
  return best && { index: best.index, offset: best.offset };
}

/** Less of a row than this in view is not looked at: a sliver at the top edge is not kept in place. */
export const SEEN_PX = 10;

/**
 * The rows in view, from the rows' places (start and end from the top of the scrolled content, in order) and the
 * view's top and height. Below the very top only: at the top a new conversation shows (nothing is held).
 */
export function rowsInView(
  rows: { key: string | number | bigint; index: number; start: number; end: number }[],
  top: number,
  height: number,
): HeldRow[] {
  const held: HeldRow[] = [];
  if (top <= 0) return held;
  const bottom = top + height;
  for (const r of rows) {
    if (r.start >= bottom - SEEN_PX) break;
    if (r.end > top + SEEN_PX) held.push({ key: String(r.key), index: r.index, offset: top - r.start });
  }
  return held;
}
