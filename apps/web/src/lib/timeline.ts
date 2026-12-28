// How realtime events and API answers change the cached lists, without React Query: each function takes the cached
// pages and returns the new ones (or the same object when nothing changes), so the unit tests run them in Node.
// realtime.ts puts them into the query cache.

import type { InfiniteData } from "@tanstack/react-query";
import {
  type AssignmentMe,
  type ConversationDto,
  convKey,
  isNewer,
  messagePreview,
  type MessageDto,
  type Page,
  provisionalId,
} from "./api.ts";

export type ConversationPages = InfiniteData<Page<ConversationDto>>;
export type MessagePages = InfiniteData<Page<MessageDto>>;

/** Chia hội thoại: whether the person signed in sees this conversation. True while not known: the API checks anyway. */
export function canSee(me: AssignmentMe | undefined, c: ConversationDto) {
  if (!me) return true;
  const v = me.visibility;
  return (
    v.all ||
    v.channels.includes(c.channelId) ||
    (c.assigneeId != null && c.assigneeId === me.staffId) ||
    (c.teamId != null && v.teams.includes(c.teamId))
  );
}

/** Loaded pages, flattened. The first copy wins: page 1's read merge may repeat a conversation of a later page. */
export function flattenConversations(data: ConversationPages | undefined): ConversationDto[] {
  const seen = new Set<string>();
  const out: ConversationDto[] = [];
  for (const c of data?.pages.flatMap((p) => p.items) ?? []) {
    const key = convKey(c);
    if (!seen.has(key)) {
      seen.add(key);
      out.push(c);
    }
  }
  return out;
}

export function findConversation(data: ConversationPages, match: (c: ConversationDto) => boolean) {
  for (const p of data.pages) {
    const c = p.items.find(match);
    if (c) return c;
  }
  return undefined;
}

/** Put `conv` on the first page and drop every other copy (same channel + external id) from all pages. */
export function putFirst(data: ConversationPages, conv: ConversationDto): ConversationPages {
  const key = convKey(conv);
  return {
    ...data,
    pages: data.pages.map((p, i) => {
      const items = p.items.filter((c) => convKey(c) !== key);
      return i === 0 ? { ...p, items: [conv, ...items] } : { ...p, items };
    }),
  };
}

const mapItems = <T>(data: InfiniteData<Page<T>>, f: (item: T) => T): InfiniteData<Page<T>> => ({
  ...data,
  pages: data.pages.map((p) => ({ ...p, items: p.items.map(f) })),
});

export function findMessage(data: MessagePages | undefined, messageKey: string) {
  return data?.pages.flatMap((p) => p.items).find((m) => m.messageKey === messageKey);
}

/**
 * Upsert into a loaded timeline (newest first on page 1), never moving a message backwards (see isNewer): a pending
 * copy never replaces the stored one, an older delivery state never replaces a newer one.
 */
export function upsertMessage(data: MessagePages, message: MessageDto): MessagePages {
  const current = findMessage(data, message.messageKey);
  if (current) {
    if (!isNewer(message, current)) return data;
    return mapItems(data, (m) => (m.messageKey === message.messageKey ? message : m));
  }
  const [first, ...others] = data.pages;
  return { ...data, pages: [{ ...first, items: [message, ...first.items] }, ...others] };
}

/** A stored message: its conversation goes first, as the server has it, unless the list already has a newer copy. */
export function withStoredMessage(data: ConversationPages, conversation: ConversationDto): ConversationPages {
  const prev = findConversation(data, (c) => c.id === conversation.id);
  const keep = prev && prev.updatedAt > conversation.updatedAt ? prev : conversation;
  return putFirst(data, keep);
}

/**
 * A message not stored yet: its conversation goes first with one more unread. A conversation the list does not
 * have yet gets a provisional (negative) id until the stored one replaces it. Returns the id the message goes under.
 */
export function withPendingMessage(
  data: ConversationPages,
  message: MessageDto,
): { data: ConversationPages; conversationId: number } {
  const existing = findConversation(data, (c) => convKey(c) === convKey(message));
  if (existing) {
    const newer = !existing.lastMessageAt || message.sentAt > existing.lastMessageAt;
    const updated: ConversationDto = {
      ...existing,
      unreadCount: existing.unreadCount + 1,
      ...(newer && {
        lastMessageAt: message.sentAt,
        lastMessageExternalId: message.externalMessageId,
        lastMessagePreview: messagePreview(message),
        lastMessageOutbound: false,
      }),
    };
    return { data: putFirst(data, updated), conversationId: existing.id };
  }
  const id = provisionalId(message.channelId, message.externalConversationId);
  const provisional: ConversationDto = {
    id,
    channelId: message.channelId,
    externalConversationId: message.externalConversationId,
    externalCustomerId: message.senderId,
    lastMessageAt: message.sentAt,
    lastMessageExternalId: message.externalMessageId,
    lastMessagePreview: messagePreview(message),
    unreadCount: 1,
    updatedAt: message.receivedAt,
    labelIds: [],
    labelsVersion: 0,
  };
  return { data: putFirst(data, provisional), conversationId: id };
}

/**
 * Take the unread count of a mark-as-read answer. Only the count: the answer knows stored messages, the list may
 * already show a pending one. An answer older than the list is dropped (a message was stored in the meantime).
 */
export function withRead(data: ConversationPages, conv: ConversationDto): ConversationPages {
  return mapItems(data, (c) =>
    c.id === conv.id && conv.updatedAt >= c.updatedAt ? { ...c, unreadCount: conv.unreadCount, updatedAt: conv.updatedAt } : c,
  );
}

/**
 * Someone read the conversation on another screen (conversation.read): no longer unread here either, unless this
 * list has a message newer than the one read, which came after and is still unread. Times compared as instants: the
 * event writes them as PostgreSQL does (+00:00), REST as serde does (Z).
 */
export function withReadElsewhere(data: ConversationPages, read: { conversationId: number; lastMessageAt: string | null }): ConversationPages {
  const readUpTo = read.lastMessageAt == null ? null : Date.parse(read.lastMessageAt);
  return mapItems(data, (c) =>
    c.id === read.conversationId &&
    c.unreadCount > 0 &&
    (c.lastMessageAt == null || (readUpTo != null && Date.parse(c.lastMessageAt) <= readUpTo))
      ? { ...c, unreadCount: 0 }
      : c,
  );
}

/**
 * Might the server have taken a phone or email from this text (domain::contacts)? Loose on purpose: a miss would
 * leave the customer details stale, a false hit costs one request.
 */
export const mayHoldContact = (content: string | null | undefined) => !!content && /\d(?:[ .-]?\d){8}|@/.test(content);

/** A staff member changed the customer: only the name and phone, wherever the conversation is listed. */
export function withCustomer(data: ConversationPages, conv: ConversationDto): ConversationPages {
  return mapItems(data, (c) =>
    c.id === conv.id ? { ...c, customerName: conv.customerName ?? null, customerPhone: conv.customerPhone ?? null } : c,
  );
}

/**
 * A conversation changed hands. Someone who no longer sees it loses it from the list; someone who now sees it gets
 * it first; otherwise the list takes its new owner, unless it already has a newer assignment (events may cross).
 */
export function withAssignment(data: ConversationPages, conv: ConversationDto, sees: boolean): ConversationPages {
  const prev = findConversation(data, (c) => c.id === conv.id);
  if (!sees) {
    return prev ? { ...data, pages: data.pages.map((p) => ({ ...p, items: p.items.filter((c) => c.id !== conv.id) })) } : data;
  }
  if (!prev) return putFirst(data, conv);
  return mapItems(data, (c) =>
    c.id === conv.id && (conv.assignmentVersion ?? 0) > (c.assignmentVersion ?? 0)
      ? { ...c, assigneeId: conv.assigneeId, teamId: conv.teamId, assignmentVersion: conv.assignmentVersion }
      : c,
  );
}
