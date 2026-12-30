/**
 * Cài đặt > Danh sách pages (ADR-030): the pages as a director manages them, and what the web says about each.
 * GET /connections, directors only. Connecting a Zalo OA goes through Zalo's consent page, which sends the browser
 * back to /settings/pages/zalo with a code (see `consentAnswer`).
 */
import type { Platform } from "./pages.ts";

export type PageStatus = "active" | "token_invalid" | "webhook_lost" | "disconnected";

export type ConnectionDto = {
  id: string;
  platform: Platform;
  name: string;
  avatarUrl: string | null;
  /** config: a test page of the server's configuration (MOCK_CHANNELS); connected: connected for real. */
  source: "config" | "connected";
  externalId: string | null;
  status: PageStatus;
  statusDetail: string | null;
  statusCheckedAt: string | null;
  credentialsExpiresAt: string | null;
  lastEventAt: string | null;
  /** The server renews the token before it expires. */
  renewed: boolean;
};

export type Connections = {
  pages: ConnectionDto[];
  zalo: { canConnect: boolean; webhook: boolean; callbackPath: string };
};

export type Tone = "ok" | "warn" | "bad" | "off";

/** What the list says of a page's state, and how loud. */
export function statusOf(p: ConnectionDto, now = Date.now()): { label: string; tone: Tone } {
  if (p.source === "config") return { label: "Page thử nghiệm", tone: "off" };
  switch (p.status) {
    case "token_invalid":
      return { label: "Cần kết nối lại", tone: "bad" };
    case "webhook_lost":
      return { label: "Không nhận được tin", tone: "warn" };
    case "disconnected":
      return { label: "Đã ngắt kết nối", tone: "off" };
    default:
      if (p.credentialsExpiresAt && Date.parse(p.credentialsExpiresAt) <= now)
        return { label: p.renewed ? "Đang gia hạn mã truy cập" : "Mã truy cập hết hạn", tone: "warn" };
      return { label: "Đang hoạt động", tone: "ok" };
  }
}

/** Kết nối lại: a page the platform no longer takes, or one disconnected, of a platform the app connects. */
export const canReconnect = (p: ConnectionDto) => p.source === "connected" && p.platform === "zalo_oa" && p.status !== "active";

/** Ngắt kết nối: a page connected for real, not yet disconnected. */
export const canDisconnect = (p: ConnectionDto) => p.source === "connected" && p.status !== "disconnected";

/** Pages that need a director now. */
export const needingCare = (pages: ConnectionDto[]) =>
  pages.filter((p) => p.source === "connected" && (p.status === "token_invalid" || p.status === "webhook_lost"));

export type ConsentAnswer =
  | { kind: "code"; state: string; code: string; oaId: string | null }
  | { kind: "refused" }
  | { kind: "broken" };

/** What the consent page sent the browser back with (`?code=&oa_id=&state=`, or an error). */
export function consentAnswer(search: string): ConsentAnswer {
  const q = new URLSearchParams(search);
  const state = q.get("state")?.trim() ?? "";
  const code = q.get("code")?.trim() ?? "";
  if (q.has("error") && !code) return { kind: "refused" };
  if (!state || !code) return { kind: "broken" };
  return { kind: "code", state, code, oaId: q.get("oa_id")?.trim() || null };
}

/** "dd/mm/yyyy hh:mm" in Vietnam time; "—" when never. */
export function when(iso: string | null): string {
  if (!iso) return "—";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "—";
  return d.toLocaleString("vi-VN", {
    timeZone: "Asia/Ho_Chi_Minh",
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}

/** The tabs above the list, as Vpage's Hạn sử dụng has them (Tất cả, Sắp hết hạn, Còn hạn, Đã hết hạn). */
export type Tab = "all" | "care" | "working" | "off";

export const TABS: [Tab, string][] = [
  ["all", "Tất cả"],
  ["care", "Cần xử lý"],
  ["working", "Đang hoạt động"],
  ["off", "Đã ngắt kết nối"],
];

/** Which tab a page is under, besides Tất cả: what is not working needs a director (Cần xử lý). */
export function tabOf(p: ConnectionDto, now = Date.now()): Exclude<Tab, "all"> {
  if (p.source === "connected" && p.status === "disconnected") return "off";
  const tone = statusOf(p, now).tone;
  return tone === "bad" || tone === "warn" ? "care" : "working";
}

export const inTab = (pages: ConnectionDto[], tab: Tab, now = Date.now()) =>
  tab === "all" ? pages : pages.filter((p) => tabOf(p, now) === tab);

/**
 * The platforms MTMPage connects (worker/src/channels): the left column lists these only. Zalo cá nhân has no
 * official API and is not offered.
 */
export const CONNECTABLE: [Platform, string][] = [
  ["zalo_oa", "Zalo OA"],
  ["facebook", "Facebook"],
];
