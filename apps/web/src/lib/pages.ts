/**
 * Chọn các pages cần quản lý (as in Vpage). The connected pages and the ones the person works on: the inbox, the
 * reports and the settings show those. Filled once a screen opens (components/PagesGate), from GET /pages; a new
 * choice reloads the app, so nothing has to follow it while a screen is open.
 */

export type Platform = "zalo_oa" | "zalo_personal" | "facebook";

/** `status`: see lib/connections (token_invalid = Cần kết nối lại). */
export type PageDto = {
  id: string;
  platform: Platform;
  name: string;
  /** The id on its platform (the OA id), shown under the name; null for a page from the server's settings. */
  externalId: string | null;
  avatarUrl: string | null;
  status: "active" | "token_invalid" | "webhook_lost" | "disconnected";
  selected: boolean;
};

/** The left column of "Chọn các pages cần quản lý", in its order. */
export const PLATFORMS: [Platform, string][] = [
  ["zalo_oa", "Zalo OA"],
  ["zalo_personal", "Zalo cá nhân"],
  ["facebook", "Facebook"],
];

export const platformName = (p: Platform) => PLATFORMS.find(([k]) => k === p)?.[1] ?? p;

let connected: PageDto[] = [];

export function setPages(pages: PageDto[]) {
  connected = pages;
}

/** The pages the person works on. */
export const workPages = () => connected.filter((p) => p.selected).map((p) => p.id);

/** Every connected page. */
export const allPages = () => connected.map((p) => p.id);

/** What a page is called; its id while it is not known. */
export const pageName = (id: string) => connected.find((p) => p.id === id)?.name ?? id;

/** The platform of a page; `null` while it is not known. */
export const pagePlatform = (id: string): Platform | null => connected.find((p) => p.id === id)?.platform ?? null;

/** Pages of one platform, or all (`null`). */
export const ofPlatform = (pages: PageDto[], platform: Platform | null) =>
  platform === null ? pages : pages.filter((p) => p.platform === platform);

/** How many pages each platform has, for the left column: only the platforms that have some. */
export function platformCounts(pages: PageDto[]): [Platform, string, number][] {
  return PLATFORMS.map(([k, name]) => [k, name, pages.filter((p) => p.platform === k).length] as [Platform, string, number]).filter(
    ([, , n]) => n > 0,
  );
}

/** The screen to choose, to come back to `here` (path + query) afterwards. */
export function choosePagesUrl(here: string) {
  return here === "/" ? "/pages" : `/pages?next=${encodeURIComponent(here)}`;
}
