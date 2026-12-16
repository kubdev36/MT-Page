// From https://minhtuanmobile.com/he-thong-cua-hang/, 2026-12-16; coordinates from the map links, as
// some on that page are kilometres off. Change stores.json when a store opens, moves or closes.
import stores from "./stores.json";

export type Store = (typeof stores)[number];
export { stores };

/** Drawn by scripts/get-store-maps.mjs; run it when stores.json changes. */
export const storeMap = (s: Store) => `/stores/${s.map.split("/").pop()}.svg`;

/** Zalo has no way for an OA to send a location, so a store goes out as a text with a map link. */
export const storeText = (s: Store) =>
  `Minh Tuấn Mobile - ${s.address}\nGiờ mở cửa: ${s.hours}, tất cả các ngày\nChỉ đường: ${s.map}`;

/** Takes the stores out of a message, to show them as cards. One the agent has reworded stays in the text. */
export function splitStores(content: string): { text: string; found: Store[] } {
  // Nearly every message ends here.
  if (!content.includes("https://maps.app.goo.gl/")) return { text: content, found: [] };
  const found = stores.filter((s) => content.includes(storeText(s)));
  const text = found.reduce((rest, s) => rest.replaceAll(storeText(s), ""), content);
  return { text: found.length > 0 ? text.replace(/\n{2,}/g, "\n").trim() : content, found };
}
