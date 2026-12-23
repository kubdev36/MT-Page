/**
 * Phân quyền page (Cài đặt › Nhân viên): which connected pages a person may work on. A director always has every
 * page; anyone else every page (`all`, those connected later too) or only the pages listed. The API checks it on
 * every request; this is what the settings show and send.
 */

export type PageAccess = { all: boolean; channels: string[] };

// Without pageAccess (an API from before Phân quyền page, during a deploy): every page, as that API does.
type Member = { role: string; pageAccess?: PageAccess };

/** The connected pages (`connected`, in its order) the person may work on. */
export function pagesOf(member: Member, connected: string[]) {
  const access = member.pageAccess;
  if (member.role === "director" || !access || access.all) return connected;
  return connected.filter((c) => access.channels.includes(c));
}

/** "Gắn page": these pages too. Someone with every page keeps every page. */
export function withPages(access: PageAccess, connected: string[], added: string[]): PageAccess {
  if (access.all) return access;
  return { all: false, channels: connected.filter((c) => access.channels.includes(c) || added.includes(c)) };
}

/** "Gỡ page": not these pages any more; null when no page would be left (at least one is needed). */
export function withoutPages(access: PageAccess, connected: string[], removed: string[]): PageAccess | null {
  const base = access.all ? connected : connected.filter((c) => access.channels.includes(c));
  const left = base.filter((c) => !removed.includes(c));
  return left.length > 0 ? { all: false, channels: left } : null;
}

/**
 * The API refused a page in the request (`channel '…' is not allowed`, state::scope): the director took it away, or
 * it was disconnected, while this tab still sends it.
 */
export const pageRefused = (status: number, error: unknown) =>
  status === 403 && typeof error === "string" && /^channel '.+' is not allowed$/.test(error);

/** Reload so the pages are read again; at most once in `gapMs`, so a page still refused after it cannot loop. */
export function reloadForPages(store: Pick<Storage, "getItem" | "setItem">, now: number, reload: () => void, gapMs = 30_000) {
  const last = Number(store.getItem("mtm-pages-reload") ?? 0);
  if (now - last < gapMs) return false;
  store.setItem("mtm-pages-reload", String(now));
  reload();
  return true;
}
