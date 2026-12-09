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
  sentAt: string;
  receivedAt: string;
  persistedAt: string | null;
  state: "pending" | "persisted" | "failed";
  traceId: string;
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
};

export type Page<T> = { items: T[]; nextCursor: string | null };

export type RealtimeEvent =
  | { type: "hello"; wsId: string; channels: string[] }
  | { type: "message.persisted"; eventId: string; channelId: string; message: MessageDto; conversation: ConversationDto }
  // Mode C: job durable, message not yet in PG. Replaced later by message.persisted (same messageKey).
  | { type: "message.pending"; eventId: string; channelId: string; message: MessageDto }
  | { type: "resync"; reason: string };

export const CHANNELS = (process.env.NEXT_PUBLIC_CHANNELS ?? "oa-test-001,oa-test-002,oa-test-003").split(",");
export const WS_URL = process.env.NEXT_PUBLIC_WS_URL ?? "ws://127.0.0.1:3001/ws";

async function http<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`/api${path}`, init);
  if (!res.ok) {
    const body = await res.json().catch(() => ({}));
    throw new Error(`${res.status} ${body.error ?? res.statusText}`);
  }
  return res.json() as Promise<T>;
}

const scope = () => `channels=${encodeURIComponent(CHANNELS.join(","))}`;

export const api = {
  conversations: () => http<Page<ConversationDto>>(`/conversations?${scope()}`),
  messages: (conversationId: number, before?: string | null) =>
    http<Page<MessageDto>>(
      `/conversations/${conversationId}/messages?${scope()}&limit=50${before ? `&before=${encodeURIComponent(before)}` : ""}`,
    ),
  markRead: (conversationId: number) =>
    http<ConversationDto>(`/conversations/${conversationId}/read?${scope()}`, { method: "POST" }),
};

/** Newest-first conversation order, same rule as the backend (last_message_at DESC, id DESC). */
export function sortConversations(list: ConversationDto[]): ConversationDto[] {
  return [...list].sort((a, b) => {
    const t = (b.lastMessageAt ?? "").localeCompare(a.lastMessageAt ?? "");
    return t !== 0 ? t : b.id - a.id;
  });
}

/** Timeline order: oldest first for display; ties broken by external id like the backend. */
export function sortMessages(list: MessageDto[]): MessageDto[] {
  return [...list].sort((a, b) => {
    const t = new Date(a.sentAt).getTime() - new Date(b.sentAt).getTime();
    return t !== 0 ? t : a.externalMessageId.localeCompare(b.externalMessageId);
  });
}

/** Conversation identity that survives the provisional -> stored switch (mode C). */
export const convKey = (c: { channelId: string; externalConversationId: string }) => `${c.channelId}:${c.externalConversationId}`;

/**
 * Id of a conversation that only exists as pending messages (mode C), same formula as the backend
 * (contracts::provisional_conversation_id): FNV-1a 64 of "channel:externalConversationId", negative, < 2^52.
 */
export function provisionalId(channelId: string, externalConversationId: string): number {
  let h = 0xcbf29ce484222325n;
  for (const b of new TextEncoder().encode(`${channelId}:${externalConversationId}`)) {
    h ^= BigInt(b);
    h = (h * 0x100000001b3n) & 0xffffffffffffffffn;
  }
  return -1 - Number(h % (1n << 52n));
}

/** A message only moves forward: pending < persisted/failed. Never replace a persisted message by a pending one. */
export const stateRank = (s: MessageDto["state"]) => (s === "pending" ? 1 : 2);