// Shapes mirror backend/crates/contracts (camelCase JSON).

// With its extension: the unit tests load this file in Node, which does not guess one.
import { loginUrl } from "./next-path.ts";
import type { Connections } from "./connections.ts";
import { type PageDto, workPages } from "./pages.ts";
import { type PageAccess, pageRefused, reloadForPages } from "./page-access.ts";

export type { PageAccess };

export type MessageDto = {
  messageKey: string; // "<channelId>:<externalMessageId>" — stable identity, used to upsert
  id: number | null;
  channelId: string;
  conversationId: number | null;
  externalConversationId: string;
  externalMessageId: string;
  senderId: string;
  /** Replies sent from MTMPage: the staff member who sent it. Absent for customer messages and older replies. */
  staffId?: number;
  direction: "inbound" | "outbound";
  content: string;
  /** Absent from a backend older than images. */
  attachments?: AttachmentDto[];
  quote?: QuoteDto;
  sentAt: string;
  receivedAt: string;
  persistedAt: string | null;
  state: "pending" | "persisted" | "failed";
  traceId: string;
  delivery?: DeliveryDto;
};

/** The message that a message answers. `id` is the platform's; no `message` = the server does not have it (yet). */
export type QuoteDto = { id: string; message?: QuotedMessage | null };

/** `content` may be only its beginning. */
export type QuotedMessage = Pick<MessageDto, "messageKey" | "direction" | "content"> & { id: number; attachments: AttachmentDto[] };

export type AttachmentDto = {
  id: string;
  /** sticker: in a reply, `id` is Zalo's id of it, see `stickerUrl`. */
  type: "image" | "file" | "sticker" | "location" | "link" | "video" | "audio" | "unsupported";
  /** Files only. */
  name?: string;
  /** Bytes. Files only, when known. */
  size?: number;
  /** Locations only. */
  coordinates?: { latitude: number; longitude: number };
  /** Links only. */
  link?: LinkDto;
  /** Videos only. The poster is at `mediaUrl(posterId)`. */
  video?: { posterId?: string; description?: string };
  /** Object URL of a picked file, only in a reply the server has not stored yet. */
  localUrl?: string;
};

/** `url` is http(s), checked by the API. The picture, if any, is at `mediaUrl(attachment.id)`. */
export type LinkDto = { url: string; description?: string; hasThumbnail: boolean };

export type DeliveryDto = {
  /** unknown: the platform's answer was lost and its history does not show the reply; the agent decides. */
  status: "sending" | "sent" | "failed" | "unknown";
  attempts: number;
  /** +1 on every change; keep the highest seen (events may arrive out of order). -1 = local only, not stored yet. */
  version: number;
  error: string | null;
  deliveredAt: string | null;
  /** The customer's phone has it / has shown it. Zalo tells nothing about its PC and web apps. */
  receivedAt?: string | null;
  seenAt?: string | null;
  providerMessageId: string | null;
  /** failed or unknown, and an agent has dealt with it. */
  dismissed?: boolean;
};

export type ConversationDto = {
  id: number;
  channelId: string;
  externalConversationId: string;
  externalCustomerId: string;
  lastMessageAt: string | null;
  lastMessageExternalId: string | null;
  lastMessagePreview: string | null;
  unreadCount: number;
  updatedAt: string;
  /** May hold ids of deleted labels. Read it through lib/labels, which knows the latest change. */
  labelIds: number[];
  /** +1 on every change of labelIds; keep the highest seen. */
  labelsVersion: number;
  /** Chia hội thoại: the staff member in charge; only teamId = the team has it; neither = waiting. */
  assigneeId?: number | null;
  teamId?: number | null;
  /** +1 on every change of the two above; keep the highest seen. */
  assignmentVersion?: number;
  /** The last message was sent by the page: shown with a reply arrow. */
  lastMessageOutbound?: boolean;
  /** The staff member who sent it. */
  lastStaffId?: number | null;
  /** Thông tin khách hàng: shown in place of externalCustomerId when set. */
  customerName?: string | null;
  /** Typed by a staff member, or the newest one the customer wrote. */
  customerPhone?: string | null;
};

/**
 * The filters of the paged list. `labels`: ids separated by commas or "none"; `assignee`: staff ids, "me",
 * "team:<id>" and "none" separated by commas; `match`: how several labels match; `withPhone`: "Có SĐT"; `unreplied`: "Chưa trả lời".
 */
export type ListFilter = {
  labels?: string;
  assignee?: string;
  withPhone?: boolean;
  unreplied?: boolean;
  match?: "any" | "all" | "only";
};

/** The customer of a conversation. `phoneByStaff`: typed by a staff member, kept until cleared. */
export type CustomerDto = {
  id: number;
  channelId: string;
  externalCustomerId: string;
  name: string | null;
  phone: string | null;
  phoneByStaff: boolean;
  email: string | null;
  emailByStaff: boolean;
  address: string | null;
  /** Every phone the customer wrote, newest first, at most 20. */
  phones: { phone: string; firstSeenAt: string }[];
  createdAt: string;
};

/** All at once: an empty or absent field is cleared. */
export type CustomerInput = { name: string | null; phone: string | null; email: string | null; address: string | null };
/** What `PUT /conversations/{id}/customer` takes: only the fields changed (a field left out stays as it is; null clears it). */
export type CustomerChange = Partial<CustomerInput>;

/** The name a staff member gave the customer, else their id on the channel. */
export const customerLabel = (c: Pick<ConversationDto, "customerName" | "externalCustomerId">) =>
  c.customerName || c.externalCustomerId;

/** Labels for the channels attached to the group. A channel uses one group. */
/** Báo cáo > Nhãn hội thoại, one label (see the API's LabelReportRowDto). `groupId` null: deleted. */
export type LabelReportRow = { labelId: number; name: string; groupId: number | null; total: number; added: number; removed: number; byDay: number[] };
export type LabelReport = { days: number; rows: LabelReportRow[] };
/** "Nhãn hội thoại" (the labels conversations have) or "Lịch sử gắn gỡ nhãn". */
export type LabelReportKind = "usage" | "history";

export type LabelGroup = { id: number; name: string; channels: string[]; labels: Label[] };

/** `version`: changes on every save; sent back when edited, see LabelInput. */
export type Label = LabelInput & { id: number; position: number; createdAt: string; version: number };

export type LabelInput = {
  name: string;
  /** Pressed with Alt: 1-9 or A-Z. */
  shortcut: string | null;
  /** #rrggbb */
  background: string;
  color: string;
  /** Absent = after the others when created, not changed when edited. */
  position?: number;
  /** Off: cannot be added any more, but stays on the conversations that have it. */
  enabled: boolean;
  /** When edited: the version it had when opened. Someone saved it since: 409, nothing changed. */
  version?: number;
};

/** Quick messages for the channels attached to the group (ADR-026). In display order. */
export type QuickGroup = {
  id: number;
  name: string;
  channels: string[];
  messages: QuickMessage[];
  /** Vpage "/STT": those without a shortcut are found as "/" and their number among the enabled ones. */
  autoNumbers: boolean;
};

export type QuickMessage = {
  id: number;
  /** Typed after "/", without it. */
  shortcut: string | null;
  title: string;
  /** #rrggbb, of the title. */
  background: string;
  color: string;
  category: string | null;
  position: number;
  content: string;
  attachments: AttachmentDto[];
  /** Sent after it, in order. */
  children: QuickChild[];
  enabled: boolean;
  /** "Ưu tiên gửi": the text alone first, then the pictures and files. Otherwise pictures first, the text with them. */
  textFirst: boolean;
  createdAt: string;
  /** Changes on every save; sent back when edited: someone saved it since = 409, nothing changed. */
  version: number;
};

export type QuickChild = { content: string; attachments: AttachmentDto[] };

export type QuickMessageInput = Omit<QuickMessage, "id" | "createdAt" | "position" | "attachments" | "children" | "version"> & {
  /** When edited: the version it had when opened. */
  version?: number;
  /** Absent = after the others when created, not changed when edited. */
  position?: number;
  attachmentIds: string[];
  children: { content: string; attachmentIds: string[] }[];
};

/** Internal, never sent to the customer. `color`: background, #rrggbb. */
export type NoteDto = { id: number; content: string; color: string | null; attachments: AttachmentDto[]; actor: string; createdAt: string };

/** `clientNoteId`: made once per note, the same on a retry. */
export type NoteInput = { clientNoteId: string; content: string; color: string | null; attachmentIds: string[] };

/** `message` = the newest message that matches; without it only the customer matches. */
export type SearchHit = {
  conversation: ConversationDto;
  message: { messageKey: string; content: string; sentAt: string } | null;
};

export type Page<T> = { items: T[]; nextCursor: string | null };

export type Repeat = "none" | "daily" | "weekly" | "monthly";
export type AppointmentStatus = "pending" | "done" | "cancelled";
/** The tabs of Lịch hẹn, as in Vpage. */
export type AppointmentTab = "all" | "upcoming" | "done" | "overdue" | "cancelled";

/** A Lịch hẹn. A pending one past `remindAt` is "Quá hạn". */
export type AppointmentDto = {
  id: number;
  conversationId: number;
  content: string;
  remindAt: string;
  recipientIds: number[];
  repeat: Repeat;
  /** "YYYY-MM-DD", Vietnam time: the last day an occurrence may fall on. */
  repeatUntil: string | null;
  status: AppointmentStatus;
  createdBy: number | null;
  createdByName: string | null;
  createdAt: string;
  finishedByName: string | null;
  finishedAt: string | null;
  /** In the lists not of one conversation; absent = not one the person sees now. */
  conversation?: ConversationDto;
};

export type AppointmentInput = {
  content: string;
  remindAt: string;
  recipientIds: number[];
  repeat: Repeat;
  repeatUntil: string | null;
};

export type AppointmentCounts = Record<AppointmentTab, number>;

/** The ⏰ of a conversation in the list: its soonest appointment not finished, and how many it has. */
export type OpenAppointmentMark = { conversationId: number; appointmentId: number; content: string; remindAt: string; count: number };

export type RealtimeEvent =
  | { type: "hello"; wsId: string; channels: string[] }
  | { type: "message.persisted"; eventId: string; channelId: string; message: MessageDto; conversation: ConversationDto }
  // Job durable, not yet in PG; replaced by message.persisted with the same messageKey.
  | { type: "message.pending"; eventId: string; channelId: string; message: MessageDto }
  // Agent reply status change: upsert, keeping the highest delivery.version.
  | { type: "message.updated"; eventId: string; channelId: string; message: MessageDto }
  | { type: "conversation.labels"; eventId: string; channelId: string; conversation: ConversationDto }
  // A staff member changed the customer's name, phone, email or address.
  | { type: "customer.updated"; eventId: string; channelId: string; conversation: ConversationDto }
  // A note was added or deleted.
  | { type: "conversation.notes"; eventId: string; channelId: string; conversationId: number }
  // Someone read it (unread is one count for the shop). lastMessageAt: the last message when it was read.
  | { type: "conversation.read"; eventId: string; channelId: string; conversationId: number; lastMessageAt: string | null }
  // Labels or groups were edited: load them again.
  | { type: "labels.changed"; eventId: string }
  | { type: "quick_messages.changed"; eventId: string }
  // The conversation went to someone else (Chia hội thoại).
  | {
      type: "conversation.assignment";
      eventId: string;
      channelId: string;
      conversation: ConversationDto;
      previousAssigneeId: number | null;
      previousTeamId: number | null;
    }
  // Cài đặt > Chia hội thoại was saved: who sees what may have changed.
  | { type: "assignment.changed"; eventId: string }
  // A Lịch hẹn of the person was added, changed, finished or is due.
  | { type: "appointments.changed"; eventId: string; staff: number[] }
  | { type: "resync"; reason: string };

/**
 * The API on port 3001 of the host the page came from: the login cookie is sent with the socket only when the
 * host names match (ports do not count for cookies). NEXT_PUBLIC_WS_URL changes it: a whole URL, or a path like
 * `/ws` on the host and port of the page (behind nginx, which passes it to the API).
 */
export const wsUrl = () => socketUrl(process.env.NEXT_PUBLIC_WS_URL, window.location);

export function socketUrl(configured: string | undefined, page: { protocol: string; hostname: string; host: string }) {
  // A page over https may only open wss://, and a Secure cookie only travels on it.
  const scheme = page.protocol === "https:" ? "wss" : "ws";
  if (!configured) return `${scheme}://${page.hostname}:3001/ws`;
  return configured.startsWith("/") ? `${scheme}://${page.host}${configured}` : configured;
}

/** Signed out, or the session ran out: to the login page, then back here. */
export function toLogin() {
  if (window.location.pathname === "/login") return;
  window.location.assign(
    loginUrl(window.location.pathname + window.location.search),
  );
}

/** `status` 0 = no answer (network error). */
// Fields written out, not as constructor parameters: Node's TypeScript (the unit tests) does not take those.
export class HttpError extends Error {
  readonly status: number;
  /** With 409 from the label settings: what is in use already. */
  readonly conflict?: "name" | "shortcut" | "channel";
  /** The sentence the server wrote for the person (its `message`), when it wrote one: see lib/errors. */
  readonly said?: string;
  constructor(status: number, message: string, conflict?: "name" | "shortcut" | "channel", said?: string) {
    super(message);
    this.status = status;
    this.conflict = conflict;
    this.said = said;
  }
  /** Worth retrying with the same request: no answer, conversation not stored yet (409), server busy. */
  get retryable() {
    return this.status === 0 || this.status === 409 || this.status === 502 || this.status === 503 || this.status === 504;
  }
}

/** How long a request may take, its answer read, before it counts as no answer. */
export const REQUEST_TIMEOUT_MS = 30_000;
/** A whole file, up (a picture of up to 10 MB, MAX_IMAGE_BYTES) or down (a voice message), on a slow line. */
export const FILE_TIMEOUT_MS = 180_000;
/** Storing a reply: the API only writes it down (the worker sends it later), so a slow answer means a bad line. */
export const REPLY_TIMEOUT_MS = 15_000;

/** The answer of one request, its body read: null for 204. */
export type Answer = { status: number; statusText: string; body: unknown };

/**
 * One request, given `ms` to answer and to send its body. A line that hangs (Wi-Fi going, a proxy holding the
 * connection) would otherwise keep the request open for minutes: a reply would stay "sending", and the ones after it
 * wait behind it (lib/replies). Out of time, or no answer: HttpError 0, which callers retry with the same request.
 * Stopped by the caller's own signal (React Query cancelling a search): that AbortError, as fetch gives it.
 */
export async function fetchWithin(url: string, init: RequestInit | undefined, ms: number, get: typeof fetch = fetch): Promise<Answer> {
  const own = init?.signal ?? undefined;
  const timeout = AbortSignal.timeout(ms);
  const signal = own ? AbortSignal.any([own, timeout]) : timeout;
  try {
    const res = await get(url, { ...init, signal });
    const text = res.status === 204 ? "" : await res.text();
    let body: unknown = null;
    if (text) {
      try {
        body = JSON.parse(text);
      } catch {
        // Not ours (a proxy's error page): only the status says something.
        body = {};
      }
    }
    return { status: res.status, statusText: res.statusText, body };
  } catch (e) {
    if (own?.aborted) throw e;
    if (timeout.aborted) throw new HttpError(0, "Máy chủ không trả lời. Kiểm tra mạng rồi thử lại.");
    throw new HttpError(0, `Không kết nối được máy chủ (${(e as Error).message}). Kiểm tra mạng rồi thử lại.`);
  }
}

async function http<T>(path: string, init?: RequestInit, ms = REQUEST_TIMEOUT_MS): Promise<T> {
  const res = await fetchWithin(`/api${path}`, init, ms);
  if (res.status === 401 && path !== "/auth/login") toLogin();
  if (res.status < 200 || res.status > 299) {
    const body = (res.body ?? {}) as { message?: string; error?: string; conflict?: HttpError["conflict"] };
    if (pageRefused(res.status, body.error) && typeof window !== "undefined")
      reloadForPages(window.sessionStorage, Date.now(), () => window.location.reload());
    throw new HttpError(
      res.status,
      body.message ?? `${res.status} ${body.error ?? res.statusText}`,
      body.conflict,
      typeof body.message === "string" ? body.message : undefined,
    );
  }
  if (res.status === 204) return undefined as T;
  return res.body as T;
}

const withBody = (method: "POST" | "PUT", body: unknown): RequestInit => ({
  method,
  headers: { "Content-Type": "application/json" },
  body: JSON.stringify(body),
});

/** The pages the person works on (lib/pages). */
const scope = () => `channels=${encodeURIComponent(workPages().join(","))}`;

/** "director": Giám đốc doanh nghiệp, "agent": Nhân viên trực page. */
export type Role = "director" | "agent";

/** `rights`: keys of the rights of its group (Phân quyền), e.g. "conversation.reply". */
export type Me = {
  id: number;
  username: string;
  displayName: string;
  role: Role;
  rights: string[];
};

/** A row of Cài đặt > Nhân viên. */
export type StaffMember = {
  id: number;
  username: string;
  displayName: string;
  role: Role;
  groupId: number;
  groupName: string;
  locked: boolean;
  lastSeenAt: string | null;
  lastLoginAt: string | null;
  createdAt: string;
  loginHours: LoginHours;
  /** Phân quyền page. A director always has every page. */
  pageAccess: PageAccess;
};


/** Minutes after midnight, Vietnam time; from > to wraps past midnight. Never applies to a director. */
export type LoginHours = { enabled: boolean; from: number; to: number };

export type StaffChange = {
  displayName?: string;
  groupId?: number;
  locked?: boolean;
  loginHours?: LoginHours;
  pageAccess?: PageAccess;
};

/** Cài đặt > Nhân viên > Nhóm quyền. "director" and "agent" are the two built-in groups, which cannot be changed. */
export type PermissionGroup = {
  id: number;
  name: string;
  kind: "director" | "agent" | "custom";
  active: boolean;
  staffCount: number;
  /** What the group may do (fixed for the built-in groups). */
  rights: string[];
};

/** A row of the Phân quyền tab. */
export type Right = { section: string; key: string; label: string };

/** Chia hội thoại: "staff" = Chia theo nhân viên, "team" = Chia theo nhóm, "shift" = Chia theo ca, "manual" = Chia thủ công. */
export type AssignMode = "staff" | "team" | "shift" | "manual";
/** "unread" = Chưa đọc, "unreplied" = Chưa trả lời. */
export type WaitKind = "unread" | "unreplied";

/** Cài đặt > Chia hội thoại. Durations in minutes; times of day in minutes after midnight, Vietnam time. */
export type AssignmentSettings = {
  enabled: boolean;
  mode: AssignMode;
  hours: LoginHours;
  staff: {
    limitEnabled: boolean;
    limitKind: WaitKind;
    limit: number;
    onlineOnly: boolean;
    awayMinutes: number;
    transferEnabled: boolean;
    transferKind: WaitKind;
    transferMinutes: number;
    fallbackAll: boolean;
    outsidersSeeAll: boolean;
    unconfiguredVisible: boolean;
    selfStatus: boolean;
  };
  team: { outsidersSeeAll: boolean; unconfiguredVisible: boolean };
  /** Chia theo ca: only those in a shift now; when a shift ends, what someone holds stays with them unless the transfer moves it. */
  shift: {
    onlineOnly: boolean;
    awayMinutes: number;
    transferEnabled: boolean;
    transferKind: WaitKind;
    transferMinutes: number;
    outsidersSeeAll: boolean;
    unconfiguredVisible: boolean;
    selfStatus: boolean;
  };
  manual: { returnEnabled: boolean; returnMinutes: number };
};

/** `member`: ticked in the list. `leader`: Trưởng nhóm, or "Được phép chia hội thoại" in manual mode. */
export type AssignmentMember = {
  staffId: number;
  member: boolean;
  leader: boolean;
  ratio: number | null;
  paused: boolean;
  since?: string | null;
  /** Ngày nghỉ, "2026-12-24" (Chia theo ca): their shifts starting on these days are skipped. */
  daysOff?: string[];
};

/** A "Ca làm việc" of Chia theo ca: days 1 = Thứ 2 ... 7 = Chủ nhật; minutes after midnight, Vietnam time; to < from ends the next day. */
export type AssignmentShift = {
  id?: number | null;
  name: string;
  weekdays: number[];
  from: number;
  to: number;
  staff: number[];
};

export type AssignmentTeam = {
  id?: number | null;
  name: string;
  ratio: number | null;
  members: { staffId: number; leader: boolean }[];
};

/** A "Cấu hình". `id` null = new. */
export type AssignmentConfig = {
  id?: number | null;
  mode: AssignMode;
  name: string;
  channels: string[];
  transferEnabled: boolean;
  transferStaff: number[];
  members: AssignmentMember[];
  teams: AssignmentTeam[];
  /** Ca làm việc ("shift"). */
  shifts?: AssignmentShift[];
};

/** `version`: which save it is; sent back, a save made meanwhile by someone else gets 409 instead of being undone. */
export type AssignmentSetup = { settings: AssignmentSettings; configs: AssignmentConfig[]; version?: number };

/** Someone conversations can go to. */
export type Person = {
  id: number;
  /** Only for those who split or manage conversations or staff (GET /assignment/people). */
  username?: string;
  displayName: string;
  /** As `username`. */
  groupName?: string;
  locked: boolean;
  online: boolean;
  receiving: boolean;
};

/** What the inbox needs to know about the person signed in. */
export type AssignmentMe = {
  staffId: number;
  enabled: boolean;
  mode: AssignMode;
  /** Shows "Bắt đầu / Ngừng nhận hội thoại". */
  selfStatus: boolean;
  receiving: boolean;
  canAssign: boolean;
  /** Theo dõi nhân viên and Báo cáo > Chia hội thoại are open to them. Absent from an older backend. */
  seesStats?: boolean;
  visibility: { all: boolean; channels: string[]; teams: number[] };
  teams: { id: number; name: string }[];
};

/** One person or team. Đã chia and Đã chuyển are of the range; Trạng thái is now. */
export type AssignmentStat = {
  id: number;
  name: string;
  /** Staff only. */
  username: string | null;
  /** Đã chia > Tổng: given in the range, even if moved on later. */
  assigned: number;
  /** Đã chia > Khách hàng mới. */
  newCustomers: number;
  /** Đã chia > Nhận từ nhân viên khác. */
  fromOthers: number;
  /** Answered after it was given. */
  handled: number;
  /** Đã chuyển > Do nhân viên offline / ngoài ca làm việc. */
  movedOffline: number;
  /** Đã chuyển > Do quá thời gian không xử lý. */
  movedLate: number;
  /** Đã chuyển > Quản lý chuyển thủ công. */
  movedManual: number;
  /** Trạng thái > Đang phụ trách. */
  holding: number;
  /** Trạng thái > Đang xử lý: read, the customer waits for an answer. */
  processing: number;
  /** Trạng thái > Chưa xử lý: not read yet. */
  unhandled: number;
};

export type AssignmentStats = {
  from: string;
  to: string;
  newCustomers: number;
  oldCustomers: number;
  staff: AssignmentStat[];
  teams: AssignmentStat[];
};

/** Báo cáo nhân viên > Tương tác theo nhân viên: one person, or "Tổng" (`staffId: null`). */
export type StaffReportRow = {
  staffId: number | null;
  name: string;
  /** Tương tác > Nhắn tin: the (conversation, day) pairs they wrote in. */
  interactions: number;
  /** Khách hàng > Tổng = newCustomers + oldCustomers. */
  customers: number;
  /** Created in the range ("Theo ngày tạo"). */
  newCustomers: number;
  oldCustomers: number;
  /** SĐT mang về. */
  phones: number;
  /** Thời gian phản hồi trung bình. null: no answer in the range. */
  avgResponseSecs: number | null;
  replies: number;
};

export type StaffReport = { total: StaffReportRow; rows: StaffReportRow[] };

/** Cài đặt > Lịch sử đăng nhập/đăng xuất. ok = Đăng nhập; wrong: wrong password or no such account. */
export type LoginResult = "ok" | "logout" | "wrong" | "locked" | "hours";
/** "Loại log": "" = all. */
export type LoginKind = "" | "login" | "logout" | "refused";

export type LoginEvent = {
  id: number;
  result: LoginResult;
  /** As typed at the login: with "wrong" maybe no account at all. */
  username: string;
  /** The account's name now; null: no such account. */
  displayName: string | null;
  ip: string | null;
  userAgent: string | null;
  at: string;
};

export type LoginHistory = { total: number; items: LoginEvent[] };

export type AssignmentEvent = {
  id: number;
  fromStaff: string | null;
  toStaff: string | null;
  fromTeam: string | null;
  toTeam: string | null;
  /** null = the automatic split. */
  byStaff: string | null;
  reason: "auto" | "returning" | "reclaim" | "return" | "manual" | "transfer" | "page";
  at: string;
};

export type ConversationAssignment = {
  conversation: ConversationDto;
  /** "transfer": only to the ones in `to`. */
  can: "any" | "transfer" | "none";
  to: number[];
  history: AssignmentEvent[];
};

export const api = {
  assignmentSetup: () => http<AssignmentSetup & { channels: string[] }>("/assignment"),
  saveAssignment: (setup: AssignmentSetup) =>
    http<AssignmentSetup & { channels: string[] }>("/assignment", withBody("PUT", setup)),
  assignmentMe: () => http<AssignmentMe>("/assignment/me"),
  setReceiving: (receiving: boolean) => http<void>("/assignment/me/receiving", withBody("PUT", { receiving })),
  presence: (active: boolean) => http<void>("/assignment/presence", withBody("POST", { active })),
  people: () => http<{ items: Person[] }>("/assignment/people").then((r) => r.items),
  conversationAssignment: (id: number) => http<ConversationAssignment>(`/conversations/${id}/assignment`),
  /** Days "YYYY-MM-DD", Vietnam time, both included. `channels` absent: every page the person may see. */
  assignmentStats: (from: string, to: string, channels?: string[]) =>
    http<AssignmentStats>(
      `/assignment/stats?from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}` +
        (channels ? `&channels=${encodeURIComponent(channels.join(","))}` : ""),
    ),
  /** Days "YYYY-MM-DD", Vietnam time, both included, within the 90 days kept. Newest first. */
  loginHistory: (from: string, to: string, kind: LoginKind, offset: number, limit: number) =>
    http<LoginHistory>(
      `/login-history?from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}&offset=${offset}&limit=${limit}` +
        (kind ? `&kind=${kind}` : ""),
    ),
  /** Chọn các pages cần quản lý: the connected pages and the ones the person chose. */
  pages: () => http<{ pages: PageDto[] }>("/pages"),
  /** The pages the person works on from now on (at least one). */
  selectPages: (channels: string[]) => http<void>("/pages/selection", withBody("PUT", { channels })),
  /** Cài đặt > Danh sách pages (directors): every page and whether it works. */
  connections: () => http<Connections>("/connections"),
  /** Takes a connected page off: its token is deleted, its conversations stay. */
  disconnectPage: (id: string) => http<void>(`/connections/${encodeURIComponent(id)}`, { method: "DELETE" }),
  /** The address of Zalo's consent page; `channel`: connecting that page again. */
  zaloConnectStart: (channel?: string) =>
    http<{ url: string; redirectUri: string }>("/connections/zalo_oa/start", withBody("POST", channel ? { channel } : {})),
  /** What Zalo's consent page sent back: the page is connected. */
  zaloConnectFinish: (answer: { state: string; code: string; oaId: string | null }) =>
    http<{ id: string; name: string }>("/connections/zalo_oa/finish", withBody("POST", answer)),
  /** Days "YYYY-MM-DD", Vietnam time, both included, a year at most. `channels` absent: every page. */
  staffReport: (from: string, to: string, channels?: string[]) =>
    http<StaffReport>(
      `/reports/staff?from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}` +
        (channels ? `&channels=${encodeURIComponent(channels.join(","))}` : ""),
    ),
  /** Days "YYYY-MM-DD", Vietnam time, both included, 93 at most. `channels` absent: every page. */
  labelReport: (kind: LabelReportKind, from: string, to: string, channels?: string[], group?: number) =>
    http<LabelReport>(
      `/reports/labels/${kind}?from=${encodeURIComponent(from)}&to=${encodeURIComponent(to)}` +
        (channels ? `&channels=${encodeURIComponent(channels.join(","))}` : "") +
        (group !== undefined ? `&group=${group}` : ""),
    ),
  assign: (id: number, to: { staffId?: number | null; teamId?: number | null }, version: number) =>
    http<ConversationDto>(`/conversations/${id}/assignment`, withBody("POST", { ...to, version })),
  /** `staffIds` empty = "Chia theo tỉ lệ đã cài đặt". */
  split: (conversationIds: number[], staffIds: number[]) =>
    http<{ items: { id: number; conversation?: ConversationDto; error?: string }[] }>(
      "/assignment/split",
      withBody("POST", { conversationIds, staffIds }),
    ),
  login: (username: string, password: string) =>
    http<Me>("/auth/login", withBody("POST", { username, password })),
  logout: () => http<void>("/auth/logout", { method: "POST" }),
  me: () => http<Me>("/auth/me"),
  // An API from before Phân quyền page sends no pageAccess: every page, as it does.
  staff: () =>
    http<{ items: (Omit<StaffMember, "pageAccess"> & { pageAccess?: PageAccess })[] }>("/staff").then((r) =>
      r.items.map((s) => ({ ...s, pageAccess: s.pageAccess ?? { all: true, channels: [] } })),
    ),
  addStaff: (input: {
    username: string;
    displayName: string;
    password: string;
    groupId: number;
  }) => http<{ id: number }>("/staff", withBody("POST", input)),
  updateStaff: (username: string, change: StaffChange) =>
    http<void>(
      `/staff/${encodeURIComponent(username)}`,
      withBody("PUT", change),
    ),
  permissionGroups: () =>
    http<{ items: PermissionGroup[]; rights: Right[] }>(
      "/permission-groups",
    ).then((r) => r.items),
  permissions: () =>
    http<{ items: PermissionGroup[]; rights: Right[] }>("/permission-groups"),
  setRight: (groupId: number, key: string, granted: boolean) =>
    http<void>(
      `/permission-groups/${groupId}/rights/${encodeURIComponent(key)}`,
      withBody("PUT", { granted }),
    ),
  createGroup: (name: string) =>
    http<{ id: number }>("/permission-groups", withBody("POST", { name })),
  updateGroup: (id: number, change: { name?: string; active?: boolean }) =>
    http<void>(`/permission-groups/${id}`, withBody("PUT", change)),
  deleteGroup: (id: number) =>
    http<void>(`/permission-groups/${id}`, { method: "DELETE" }),
  deleteStaff: (username: string) =>
    http<void>(`/staff/${encodeURIComponent(username)}`, { method: "DELETE" }),
  resetPassword: (username: string, password: string) =>
    http<void>(
      `/staff/${encodeURIComponent(username)}/password`,
      withBody("PUT", { password }),
    ),
  /**
   * `labels`: ids separated by commas (any of them) or "none". `assignee`: staff ids, "me", "team:<id>" and "none" separated by commas (one of them).
   * `withPhone`: "Có SĐT", only those whose customer has a phone. Those answers have stored conversations only.
   */
  conversations: (before?: string | null, f: ListFilter = {}) =>
    http<Page<ConversationDto>>(
      `/conversations?${scope()}&limit=50${before ? `&before=${encodeURIComponent(before)}` : ""}${f.labels ? `&labels=${f.labels}` : ""}${f.assignee ? `&assignee=${encodeURIComponent(f.assignee)}` : ""}${f.withPhone ? "&phone=1" : ""}${f.unreplied ? "&unreplied=1" : ""}${f.labels && f.labels !== "none" && f.match && f.match !== "any" ? `&match=${f.match}` : ""}`,
    ),
  /** Ghim hội thoại, Tắt thông báo: the person's own. Pinned conversations come whole: they may be far down the list. */
  marks: () => http<{ pinned: ConversationDto[]; muted: { id: number; channelId: string; externalConversationId: string }[] }>(`/conversations/marks?${scope()}`),
  pin: (id: number) => http<void>(`/conversations/${id}/pin?${scope()}`, { method: "PUT" }),
  unpin: (id: number) => http<void>(`/conversations/${id}/pin`, { method: "DELETE" }),
  mute: (id: number) => http<void>(`/conversations/${id}/mute?${scope()}`, { method: "PUT" }),
  unmute: (id: number) => http<void>(`/conversations/${id}/mute`, { method: "DELETE" }),
  /** "Tìm tin nhắn" in one conversation: newest first, at most 50. */
  searchIn: (id: number, text: string) =>
    http<{ items: { messageKey: string; content: string; sentAt: string }[] }>(
      `/conversations/${id}/search?${scope()}&q=${encodeURIComponent(text)}`,
    ),
  messages: (conversationId: number, before?: string | null) =>
    http<Page<MessageDto>>(
      `/conversations/${conversationId}/messages?${scope()}&limit=50${before ? `&before=${encodeURIComponent(before)}` : ""}`,
    ),
  /** Stored messages with images, videos, files or links, newest first. */
  shared: (conversationId: number, before?: string | null) =>
    http<Page<MessageDto>>(
      `/conversations/${conversationId}/shared?${scope()}&limit=30${before ? `&before=${encodeURIComponent(before)}` : ""}`,
    ),
  /** How many conversations the person sees have each label; labels on none are absent. */
  labelCounts: () => http<{ items: { labelId: number; count: number }[] }>(`/conversations/label-counts?${scope()}`),
  unreadCount: () => http<{ count: number }>(`/conversations/unread-count?${scope()}`),
  /** Conversations with a reply that did not reach the customer, also those the list has not loaded. */
  undelivered: () => http<{ items: ConversationDto[] }>(`/conversations/undelivered?${scope()}`),
  search: (text: string, signal?: AbortSignal) =>
    http<{ items: SearchHit[] }>(`/conversations/search?${scope()}&q=${encodeURIComponent(text)}`, { signal }),
  markRead: (conversationId: number) =>
    http<ConversationDto>(`/conversations/${conversationId}/read?${scope()}`, { method: "POST" }),
  /** Agent reply. Idempotent on clientMessageId: retry with the same id after any error. */
  sendReply: (
    conversationId: number,
    clientMessageId: string,
    content: string,
    attachmentIds: string[],
    stickerId?: string,
    quoteMessageId?: number,
  ) =>
    http<MessageDto>(`/conversations/${conversationId}/messages?${scope()}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ clientMessageId, content, ...(attachmentIds.length > 0 && { attachmentIds }), stickerId, quoteMessageId }),
    }, REPLY_TIMEOUT_MS),
  upload: (conversationId: number, file: File, type: "image" | "file") =>
    http<{ id: string }>(`/conversations/${conversationId}/media?${scope()}&type=${type}&name=${encodeURIComponent(file.name)}`, {
      method: "POST",
      headers: { "Content-Type": "application/octet-stream" },
      body: file,
    }, FILE_TIMEOUT_MS),
  retryReply: (messageId: number) => http<MessageDto>(`/messages/${messageId}/retry?${scope()}`, { method: "POST" }),
  /** An "unknown" reply the agent has seen in the platform's own app. */
  confirmSent: (messageId: number) =>
    http<MessageDto>(`/messages/${messageId}/confirm-sent?${scope()}`, { method: "POST" }),
  dismissReply: (messageId: number) => http<MessageDto>(`/messages/${messageId}/dismiss?${scope()}`, { method: "POST" }),
  quickGroups: () => http<{ items: QuickGroup[] }>("/quick-message-groups"),
  createQuickGroup: (name: string) => http<{ id: number }>("/quick-message-groups", withBody("POST", { name })),
  /** `autoNumbers` absent = not changed. */
  updateQuickGroup: (id: number, name: string, channels: string[], autoNumbers?: boolean) =>
    http(`/quick-message-groups/${id}`, withBody("PUT", { name, channels, autoNumbers })),
  deleteQuickGroup: (id: number) => http(`/quick-message-groups/${id}`, { method: "DELETE" }),
  createQuick: (groupId: number, m: QuickMessageInput) => http<{ id: number }>(`/quick-message-groups/${groupId}/messages`, withBody("POST", m)),
  /** All or none. */
  importQuick: (groupId: number, items: QuickMessageInput[]) =>
    http<{ ids: number[] }>(`/quick-message-groups/${groupId}/import`, withBody("POST", { items })),
  updateQuick: (id: number, m: QuickMessageInput) => http(`/quick-messages/${id}`, withBody("PUT", m)),
  deleteQuick: (ids: number[]) => http<{ deleted: number }>("/quick-messages/delete", withBody("POST", { ids })),
  copyQuick: (ids: number[], toGroup: number) => http<{ copied: number }>(`/quick-message-groups/${toGroup}/copy`, withBody("POST", { ids })),
  /** A picture or file for quick messages. */
  uploadQuick: (file: File, type: "image" | "file") =>
    http<{ id: string }>(`/quick-messages/media?type=${type}&name=${encodeURIComponent(file.name)}`, {
      method: "POST",
      headers: { "Content-Type": "application/octet-stream" },
      body: file,
    }),
  /** A copy of a quick message's picture or file, for one reply or note. */
  copyMedia: (conversationId: number, from: string) =>
    http<{ id: string }>(`/conversations/${conversationId}/media/copy?${scope()}&from=${encodeURIComponent(from)}`, { method: "POST" }),
  customer: (conversationId: number) => http<CustomerDto>(`/conversations/${conversationId}/customer?${scope()}`),
  updateCustomer: (conversationId: number, input: CustomerChange) =>
    http<CustomerDto>(`/conversations/${conversationId}/customer?${scope()}`, withBody("PUT", input)),
  /** Newest first. */
  appointments: (conversationId: number) =>
    http<{ items: AppointmentDto[] }>(`/conversations/${conversationId}/appointments?${scope()}`).then((r) => r.items),
  myAppointments: (tab: AppointmentTab) =>
    http<{ items: AppointmentDto[]; counts: AppointmentCounts }>(`/appointments?tab=${tab}&${scope()}`),
  openAppointments: () =>
    http<{ items: OpenAppointmentMark[] }>(`/appointments/open?${scope()}`).then((r) => r.items),
  /** "Bạn có N lịch nhắc hẹn": those not finished the person is told of. */
  waitingAppointments: () => http<{ count: number }>(`/appointments/waiting?${scope()}`).then((r) => r.count),
  createAppointment: (conversationId: number, input: AppointmentInput) =>
    http<AppointmentDto>(`/conversations/${conversationId}/appointments?${scope()}`, withBody("POST", input)),
  updateAppointment: (id: number, input: AppointmentInput) =>
    http<AppointmentDto>(`/appointments/${id}?${scope()}`, withBody("PUT", input)),
  finishAppointment: (id: number, how: "done" | "cancel") =>
    http<AppointmentDto>(`/appointments/${id}/${how}?${scope()}`, { method: "POST" }),
  notes: (conversationId: number) => http<{ items: NoteDto[] }>(`/conversations/${conversationId}/notes?${scope()}`),
  createNote: (conversationId: number, note: NoteInput) =>
    http<NoteDto>(`/conversations/${conversationId}/notes?${scope()}`, withBody("POST", note)),
  deleteNote: (conversationId: number, id: number) => http(`/conversations/${conversationId}/notes/${id}?${scope()}`, { method: "DELETE" }),
  labelGroups: () => http<{ items: LabelGroup[] }>("/label-groups"),
  createLabelGroup: (name: string) => http<{ id: number }>("/label-groups", withBody("POST", { name })),
  updateLabelGroup: (id: number, name: string, channels: string[]) => http(`/label-groups/${id}`, withBody("PUT", { name, channels })),
  deleteLabelGroup: (id: number) => http(`/label-groups/${id}`, { method: "DELETE" }),
  createLabel: (groupId: number, label: LabelInput) => http<{ id: number }>(`/label-groups/${groupId}/labels`, withBody("POST", label)),
  updateLabel: (id: number, { name, shortcut, background, color, position, enabled, version }: LabelInput) =>
    http(`/labels/${id}`, withBody("PUT", { name, shortcut, background, color, position, enabled, version })),
  deleteLabels: (ids: number[]) => http<{ deleted: number }>("/labels/delete", withBody("POST", { ids })),
  copyLabels: (ids: number[], toGroup: number) => http<{ copied: number }>(`/label-groups/${toGroup}/copy`, withBody("POST", { ids })),
  /** Safe to repeat. */
  setLabel: (conversationId: number, labelId: number, on: boolean) =>
    http<ConversationDto>(`/conversations/${conversationId}/labels/${labelId}?${scope()}`, { method: on ? "PUT" : "DELETE" }),
};

/** Same limits as the API (media crate, domain::MAX_ATTACHMENTS). */
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
export const MAX_FILE_BYTES = 5 * 1024 * 1024;
export const MAX_ATTACHMENTS = 10;
export const IMAGE_TYPES = ["image/jpeg", "image/png", "image/gif", "image/webp"];
/** By extension: browsers often do not know the type of these. */
export const FILE_EXTENSIONS = [".pdf", ".doc", ".docx", ".csv"];

/** Stickers agents can send. Downloaded by scripts/get-stickers.mjs. */
export const stickerUrl = (id: string) => `/stickers/${id}.png`;

export const mediaUrl = (id: string, attempt = 0) =>
  `/api/media/${encodeURIComponent(id)}?${scope()}${attempt > 0 ? `&try=${attempt}` : ""}`;

export async function fileStatus(id: string): Promise<"ready" | "waiting" | "gone" | "error"> {
  try {
    const { ok, status } = await fetch(mediaUrl(id), { method: "HEAD", cache: "no-store", signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS) });
    return ok ? "ready" : status === 404 ? "waiting" : status === 410 ? "gone" : "error";
  } catch {
    return "error";
  }
}

/** Must match the backend's contracts::message_preview. */
export function messagePreview(m: Pick<MessageDto, "content" | "attachments">) {
  const first = m.attachments?.[0];
  if (m.content !== "" || !first) return m.content;
  if (first.type === "file") return `[File] ${first.name ?? ""}`;
  if (first.type === "link") return `[Liên kết] ${first.link?.description ?? first.link?.url ?? ""}`;
  return {
    sticker: "[Sticker]",
    location: "[Vị trí]",
    video: "[Video]",
    audio: "[Tin thoại]",
    image: "[Hình ảnh]",
    unsupported: "[Tin chưa hỗ trợ]",
  }[first.type];
}

/** Same order as the backend: last_message_at DESC, id DESC. */
export function sortConversations(list: ConversationDto[]): ConversationDto[] {
  return [...list].sort((a, b) => {
    const t = (b.lastMessageAt ?? "").localeCompare(a.lastMessageAt ?? "");
    return t !== 0 ? t : b.id - a.id;
  });
}

/** Oldest first; ties broken by external id like the backend. */
export function sortMessages(list: MessageDto[]): MessageDto[] {
  return [...list].sort((a, b) => {
    const t = new Date(a.sentAt).getTime() - new Date(b.sentAt).getTime();
    return t !== 0 ? t : a.externalMessageId.localeCompare(b.externalMessageId);
  });
}

/** Did not reach the customer, or may not have, and nobody has dealt with it. */
export const needsAttention = (d: DeliveryDto | undefined) => (d?.status === "failed" || d?.status === "unknown") && !d.dismissed;

/** Conversation identity that survives the provisional -> stored switch. */
export const convKey = (c: { channelId: string; externalConversationId: string }) => `${c.channelId}:${c.externalConversationId}`;

/** Must match the backend's contracts::provisional_conversation_id (FNV-1a 64, negative, < 2^52). */
export function provisionalId(channelId: string, externalConversationId: string): number {
  let h = 0xcbf29ce484222325n;
  for (const b of new TextEncoder().encode(`${channelId}:${externalConversationId}`)) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return -1 - Number(h % (1n << 52n));
}

/** pending < persisted/failed: a persisted message is never replaced by a pending one. */
export const stateRank = (s: MessageDto["state"]) => (s === "pending" ? 1 : 2);
/** Never move backwards: higher state wins, then the higher delivery.version of an agent reply. */
export function isNewer(incoming: MessageDto, current: MessageDto): boolean {
  const rank = stateRank(incoming.state) - stateRank(current.state);
  if (rank !== 0) return rank > 0;
  if (incoming.delivery && current.delivery) return incoming.delivery.version >= current.delivery.version;
  return true;
}
