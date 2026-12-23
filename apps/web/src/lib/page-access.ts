/**
 * Phân quyền page (Cài đặt › Nhân viên): which connected pages a person may work on. A director always has every
 * page; anyone else every page (`all`, those connected later too) or only the pages listed. The API checks it on
 * every request; this is what the settings show and send.
 */

export type PageAccess = { all: boolean; channels: string[] };

type Member = { role: string; pageAccess: PageAccess };

/** The connected pages (`connected`, in its order) the person may work on. */
export function pagesOf(member: Member, connected: string[]) {
  if (member.role === "director" || member.pageAccess.all) return connected;
  return connected.filter((c) => member.pageAccess.channels.includes(c));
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
