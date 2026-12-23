import type { LoginEvent, LoginKind } from "./api.ts";
import { toCsv } from "./csv.ts";

/** Cài đặt > Lịch sử đăng nhập/đăng xuất, like Vpage's. "Chọn lại page" is not there: MTMPage has no page to pick. */

/** "Loại log". */
export const KINDS: [LoginKind, string][] = [
  ["", "Tất cả"],
  ["login", "Đăng nhập"],
  ["logout", "Đăng xuất"],
  ["refused", "Đăng nhập không thành công"],
];

/** A page of the table. */
export const PAGE = 50;

/** The "Loại log" cell. */
export function kindOf(e: LoginEvent): string {
  switch (e.result) {
    case "ok":
      return "Đăng nhập";
    case "logout":
      return "Đăng xuất";
    case "wrong":
      return e.displayName === null ? "Sai tên đăng nhập" : "Sai mật khẩu";
    case "locked":
      return "Tài khoản bị khóa";
    case "hours":
      return "Ngoài giờ đăng nhập";
  }
}

/** Not a sign-in or a sign-out: shown in red. */
export const refused = (e: LoginEvent) => e.result !== "ok" && e.result !== "logout";

/** "Trần Lệ Mai Anh - lan"; only the name typed when there is no such account. */
export const personOf = (e: LoginEvent) => (e.displayName === null ? e.username : `${e.displayName} - ${e.username}`);

const two = (n: number) => String(n).padStart(2, "0");

/** "07:43, 23/12/2026", Vietnam time (UTC+7, no summer time) wherever the browser is. */
export function when(at: string): string {
  const d = new Date(new Date(at).getTime() + 7 * 3600_000);
  return `${two(d.getUTCHours())}:${two(d.getUTCMinutes())}, ${two(d.getUTCDate())}/${two(d.getUTCMonth() + 1)}/${d.getUTCFullYear()}`;
}

/** "Xuất excel": the columns of the table, the whole User-Agent. */
export function historyCsv(items: LoginEvent[]): string {
  return toCsv([
    ["Loại log", "Người thao tác", "Ngày tạo", "IP", "userAgent"],
    ...items.map((e) => [kindOf(e), personOf(e), when(e.at), e.ip ?? "", e.userAgent ?? ""]),
  ]);
}
