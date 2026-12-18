// Shapes mirror backend/crates/contracts (camelCase JSON).

export type MessageDto = {
  messageKey: string; // "<channelId>:<externalMessageId>" — stable identity, used to upsert
  id: number | null;
  channelId: string;
  conversationId: number | null;
  externalConversationId: string;
  externalMessageId: string;
  senderId: string;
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
};

/** Labels for the channels attached to the group. A channel uses one group. */
export type LabelGroup = { id: number; name: string; channels: string[]; labels: Label[] };

export type Label = LabelInput & { id: number; position: number; createdAt: string };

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
};

export type QuickChild = { content: string; attachments: AttachmentDto[] };

export type QuickMessageInput = Omit<QuickMessage, "id" | "createdAt" | "position" | "attachments" | "children"> & {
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

export type RealtimeEvent =
  | { type: "hello"; wsId: string; channels: string[] }
  | { type: "message.persisted"; eventId: string; channelId: string; message: MessageDto; conversation: ConversationDto }
  // Job durable, not yet in PG; replaced by message.persisted with the same messageKey.
  | { type: "message.pending"; eventId: string; channelId: string; message: MessageDto }
  // Agent reply status change: upsert, keeping the highest delivery.version.
  | { type: "message.updated"; eventId: string; channelId: string; message: MessageDto }
  | { type: "conversation.labels"; eventId: string; channelId: string; conversation: ConversationDto }
  // A note was added or deleted.
  | { type: "conversation.notes"; eventId: string; channelId: string; conversationId: number }
  // Labels or groups were edited: load them again.
  | { type: "labels.changed"; eventId: string }
  | { type: "quick_messages.changed"; eventId: string }
  | { type: "resync"; reason: string };

export const CHANNELS = (process.env.NEXT_PUBLIC_CHANNELS ?? "oa-test-001,oa-test-002,oa-test-003").split(",");
export const WS_URL = process.env.NEXT_PUBLIC_WS_URL ?? "ws://127.0.0.1:3001/ws";

/** `status` 0 = no answer (network error). */
export class HttpError extends Error {
  constructor(
    readonly status: number,
    message: string,
    /** With 409 from the label settings: what is in use already. */
    readonly conflict?: "name" | "shortcut" | "channel",
  ) {
    super(message);
  }
  /** Worth retrying with the same request: no answer, conversation not stored yet (409), server busy. */
  get retryable() {
    return this.status === 0 || this.status === 409 || this.status === 502 || this.status === 503 || this.status === 504;
  }
}

async function http<T>(path: string, init?: RequestInit): Promise<T> {
  let res: Response;
  try {
    res = await fetch(`/api${path}`, init);
  } catch (e) {
    throw new HttpError(0, `network error: ${(e as Error).message}`);
  }
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new HttpError(res.status, `${res.status} ${body.error ?? res.statusText}`, body.conflict);
  }
  return res.json() as Promise<T>;
}

const withBody = (method: "POST" | "PUT", body: unknown): RequestInit => ({
  method,
  headers: { "Content-Type": "application/json" },
  body: JSON.stringify(body),
});

const scope = () => `channels=${encodeURIComponent(CHANNELS.join(","))}`;

export const api = {
  /** `labels`: ids separated by commas (any of them) or "none". Those answers have stored conversations only. */
  conversations: (before?: string | null, labels?: string) =>
    http<Page<ConversationDto>>(
      `/conversations?${scope()}&limit=50${before ? `&before=${encodeURIComponent(before)}` : ""}${labels ? `&labels=${labels}` : ""}`,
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
    }),
  upload: (conversationId: number, file: File, type: "image" | "file") =>
    http<{ id: string }>(`/conversations/${conversationId}/media?${scope()}&type=${type}&name=${encodeURIComponent(file.name)}`, {
      method: "POST",
      headers: { "Content-Type": "application/octet-stream" },
      body: file,
    }),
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
  /** Newest first. */
  notes: (conversationId: number) => http<{ items: NoteDto[] }>(`/conversations/${conversationId}/notes?${scope()}`),
  createNote: (conversationId: number, note: NoteInput) =>
    http<NoteDto>(`/conversations/${conversationId}/notes?${scope()}`, withBody("POST", note)),
  deleteNote: (conversationId: number, id: number) => http(`/conversations/${conversationId}/notes/${id}?${scope()}`, { method: "DELETE" }),
  labelGroups: () => http<{ items: LabelGroup[] }>("/label-groups"),
  createLabelGroup: (name: string) => http<{ id: number }>("/label-groups", withBody("POST", { name })),
  updateLabelGroup: (id: number, name: string, channels: string[]) => http(`/label-groups/${id}`, withBody("PUT", { name, channels })),
  deleteLabelGroup: (id: number) => http(`/label-groups/${id}`, { method: "DELETE" }),
  createLabel: (groupId: number, label: LabelInput) => http<{ id: number }>(`/label-groups/${groupId}/labels`, withBody("POST", label)),
  updateLabel: (id: number, { name, shortcut, background, color, position, enabled }: LabelInput) =>
    http(`/labels/${id}`, withBody("PUT", { name, shortcut, background, color, position, enabled })),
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
    const { ok, status } = await fetch(mediaUrl(id), { method: "HEAD", cache: "no-store" });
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
