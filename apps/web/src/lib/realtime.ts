"use client";

import {
  type InfiniteData,
  type QueryClient,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import {
  type AssignmentMe,
  api,
  CHANNELS,
  type ConversationDto,
  convKey,
  isNewer,
  messagePreview,
  type MessageDto,
  needsAttention,
  type Page,
  provisionalId,
  type RealtimeEvent,
  toLogin,
  wsUrl,
} from "./api";
import { noteLabels } from "./labels";
import { sharedItems } from "./shared";

export type WsStatus = "connecting" | "open" | "reconnecting";

export const qk = {
  conversations: ["conversations"] as const,
  messages: (id: number) => ["messages", id] as const,
  /** Pages of api.shared. */
  shared: (id: number) => ["shared", id] as const,
  notes: (id: number) => ["notes", id] as const,
  unreadCount: ["unread-count"] as const,
  undelivered: ["undelivered"] as const,
  labelGroups: ["label-groups"] as const,
  quickGroups: ["quick-groups"] as const,
  /** Pages of conversations with one of these labels, or of one owner, see api.conversations. */
  byLabel: ["by-label"] as const,
  assignmentMe: ["assignment-me"] as const,
  people: ["people"] as const,
  assignmentSetup: ["assignment-setup"] as const,
  /** Owner and history of one conversation. */
  assignment: (id: number) => ["assignment", id] as const,
  /** Theo dõi nhân viên / Báo cáo > Chia hội thoại over [from, to]. */
  assignmentStats: (from: string, to: string, channels = "") => ["assignment-stats", from, to, channels] as const,
};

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

/** Sent on window when the open conversation went to someone else and is no longer seen. Detail: its id. */
export const LOST_EVENT = "mtm:conversation-lost";

/** A conversation changed hands: take its new owner, add it to the list or take it off. */
function applyAssignment(qc: QueryClient, conv: ConversationDto) {
  const sees = canSee(qc.getQueryData<AssignmentMe>(qk.assignmentMe), conv);
  const take = (c: ConversationDto) =>
    c.id === conv.id && (conv.assignmentVersion ?? 0) > (c.assignmentVersion ?? 0)
      ? { ...c, assigneeId: conv.assigneeId, teamId: conv.teamId, assignmentVersion: conv.assignmentVersion }
      : c;
  qc.setQueryData<ConversationPages>(qk.conversations, (old) => {
    if (!old) return old;
    const prev = findConversation(old, (c) => c.id === conv.id);
    if (!sees) {
      return prev
        ? { ...old, pages: old.pages.map((p) => ({ ...p, items: p.items.filter((c) => c.id !== conv.id) })) }
        : old;
    }
    if (!prev) return putFirst(old, conv);
    return { ...old, pages: old.pages.map((p) => ({ ...p, items: p.items.map(take) })) };
  });
  if (!sees) window.dispatchEvent(new CustomEvent(LOST_EVENT, { detail: conv.id }));
  refreshByLabel(qc);
  refreshUnreadCount(qc);
  refreshUndelivered(qc);
  qc.invalidateQueries({ queryKey: qk.assignment(conv.id) });
}

/** Refetch the unread counter at most once per second: under load every event would otherwise trigger a request. */
let unreadTimer: ReturnType<typeof setTimeout> | undefined;
export function refreshUnreadCount(qc: QueryClient) {
  if (unreadTimer) return;
  unreadTimer = setTimeout(() => {
    unreadTimer = undefined;
    qc.invalidateQueries({ queryKey: qk.unreadCount });
  }, 1000);
}

/** Same for the conversations with an undelivered reply. */
let undeliveredTimer: ReturnType<typeof setTimeout> | undefined;
function refreshUndelivered(qc: QueryClient) {
  undeliveredTimer ??= setTimeout(() => {
    undeliveredTimer = undefined;
    qc.invalidateQueries({ queryKey: qk.undelivered });
  }, 1000);
}

/** Same for the lists by label. */
let byLabelTimer: ReturnType<typeof setTimeout> | undefined;
function refreshByLabel(qc: QueryClient) {
  byLabelTimer ??= setTimeout(() => {
    byLabelTimer = undefined;
    qc.invalidateQueries({ queryKey: qk.byLabel });
  }, 1000);
}

/** Does this change of a reply add its conversation to the undelivered ones, or may it remove it? */
function touchesUndelivered(qc: QueryClient, m: MessageDto) {
  const listed =
    qc.getQueryData<{ items: ConversationDto[] }>(qk.undelivered)?.items ?? [];
  return (
    needsAttention(m.delivery) || listed.some((c) => c.id === m.conversationId)
  );
}

export type ConversationPages = InfiniteData<Page<ConversationDto>>;

/** Loaded pages, flattened. The first copy wins: page 1's read merge may repeat a conversation of a later page. */
export function flattenConversations(
  data: ConversationPages | undefined,
): ConversationDto[] {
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

function findConversation(
  data: ConversationPages,
  match: (c: ConversationDto) => boolean,
) {
  for (const p of data.pages) {
    const c = p.items.find(match);
    if (c) return c;
  }
  return undefined;
}

/** Put `conv` on the first page and drop every other copy (same channel + external id) from all pages. */
function putFirst(
  data: ConversationPages,
  conv: ConversationDto,
): ConversationPages {
  const key = convKey(conv);
  return {
    ...data,
    pages: data.pages.map((p, i) => {
      const items = p.items.filter((c) => convKey(c) !== key);
      return i === 0 ? { ...p, items: [conv, ...items] } : { ...p, items };
    }),
  };
}

/**
 * Take the unread count of a mark-as-read answer. Only the count: the answer knows stored messages, the list may
 * already show a pending one. An answer older than the list is dropped (a message was stored in the meantime).
 */
export function applyRead(qc: QueryClient, conv: ConversationDto) {
  const read = (c: ConversationDto) =>
    c.id === conv.id && conv.updatedAt >= c.updatedAt
      ? { ...c, unreadCount: conv.unreadCount, updatedAt: conv.updatedAt }
      : c;
  for (const queryKey of [qk.conversations, qk.byLabel]) {
    qc.setQueriesData<ConversationPages>({ queryKey }, (old) =>
      old
        ? {
            ...old,
            pages: old.pages.map((p) => ({ ...p, items: p.items.map(read) })),
          }
        : old,
    );
  }
}

let connectedBefore = false;

/**
 * Realtime is a hint, REST is the truth: events are upserted by key (duplicates are harmless) and never move
 * a message backwards (any order is fine); after a reconnect or `resync` we refetch over REST, because Redis
 * Pub/Sub does not replay what was missed.
 */
export function useRealtime(onInbound: (message: MessageDto) => void) {
  const qc = useQueryClient();
  const [status, setStatus] = useState<WsStatus>("connecting");
  const [lastEventAt, setLastEventAt] = useState<number | null>(null);
  const attempt = useRef(0);
  const inbound = useRef(onInbound);
  useEffect(() => {
    inbound.current = onInbound;
  });

  useEffect(() => {
    let ws: WebSocket | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let closed = false;
    // A message comes twice, pending and then stored, but is new once.
    const known = new Set<string>();
    const isNew = (m: MessageDto) => {
      if (m.direction !== "inbound" || known.has(m.messageKey)) return false;
      if (known.size >= 2000) known.clear();
      known.add(m.messageKey);
      return true;
    };

    const connect = () => {
      setStatus(attempt.current === 0 ? "connecting" : "reconnecting");
      ws = new WebSocket(
        `${wsUrl()}?channels=${encodeURIComponent(CHANNELS.join(","))}`,
      );
      ws.onopen = () => {
        if (connectedBefore) resync(qc); // we may have missed events while down, or between two pages
        connectedBefore = true;
        attempt.current = 0;
        setStatus("open");
      };
      ws.onmessage = (e) => {
        const ev = JSON.parse(e.data) as RealtimeEvent;
        setLastEventAt(Date.now());
        if (ev.type === "message.persisted")
          applyMessage(qc, ev.message, ev.conversation);
        else if (ev.type === "message.pending") applyPending(qc, ev.message);
        if (ev.type === "message.persisted" || ev.type === "message.pending") {
          refreshUnreadCount(qc);
          if (isNew(ev.message)) inbound.current(ev.message);
        } else if (
          ev.type === "message.updated" &&
          ev.message.conversationId != null
        ) {
          upsertTimeline(qc, ev.message.conversationId, ev.message);
          if (touchesUndelivered(qc, ev.message)) refreshUndelivered(qc);
        } else if (ev.type === "conversation.labels") {
          noteLabels(ev.conversation);
          refreshByLabel(qc);
        } else if (ev.type === "conversation.assignment") {
          applyAssignment(qc, ev.conversation);
        } else if (ev.type === "assignment.changed") {
          qc.invalidateQueries({ queryKey: qk.assignmentMe });
          qc.invalidateQueries({ queryKey: qk.assignmentSetup });
          qc.invalidateQueries({ queryKey: qk.people });
          resync(qc);
        } else if (ev.type === "conversation.notes") {
          qc.invalidateQueries({ queryKey: qk.notes(ev.conversationId) });
        } else if (ev.type === "quick_messages.changed") {
          qc.invalidateQueries({ queryKey: qk.quickGroups });
        } else if (ev.type === "labels.changed") {
          qc.invalidateQueries({ queryKey: qk.labelGroups });
          refreshByLabel(qc);
        } else if (ev.type === "resync") resync(qc);
      };
      ws.onclose = (e) => {
        if (closed) return;
        // 4401: the server ended a signed-out session. A refused upgrade only shows as 1006, so after two
        // failures ask the API, which answers 401 (and goes to the login page) if that is the reason.
        if (e.code === 4401) return toLogin();
        if (attempt.current >= 1) void api.me().catch(() => {});
        attempt.current += 1;
        setStatus("reconnecting");
        const delay = Math.min(10_000, 500 * 2 ** Math.min(attempt.current, 5));
        timer = setTimeout(connect, delay);
      };
    };
    connect();
    return () => {
      closed = true;
      clearTimeout(timer);
      ws?.close();
    };
  }, [qc]);

  return { status, lastEventAt };
}

export function resync(qc: QueryClient) {
  qc.invalidateQueries({ queryKey: qk.conversations });
  qc.invalidateQueries({ queryKey: qk.unreadCount });
  qc.invalidateQueries({ queryKey: qk.undelivered });
  qc.invalidateQueries({ queryKey: qk.labelGroups });
  qc.invalidateQueries({ queryKey: qk.quickGroups });
  qc.invalidateQueries({ queryKey: qk.byLabel });
  qc.invalidateQueries({ queryKey: ["messages"] });
  qc.invalidateQueries({ queryKey: ["shared"] });
  qc.invalidateQueries({ queryKey: ["notes"] });
  qc.invalidateQueries({ queryKey: ["assignment"] });
}

/** Upsert into a loaded timeline, never moving a message backwards (see isNewer). */
export function upsertTimeline(
  qc: QueryClient,
  conversationId: number,
  message: MessageDto,
) {
  const loaded = qc.getQueryData<InfiniteData<Page<MessageDto>>>(
    qk.messages(conversationId),
  );
  const before = loaded?.pages
    .flatMap((p) => p.items)
    .find((m) => m.messageKey === message.messageKey);
  // Once per message: api.shared knows it from the moment it is stored.
  if (
    message.state !== "pending" &&
    (!before || before.state === "pending") &&
    sharedItems(message).length > 0
  ) {
    qc.invalidateQueries({ queryKey: qk.shared(conversationId) });
  }
  qc.setQueryData<InfiniteData<Page<MessageDto>>>(
    qk.messages(conversationId),
    (old) => {
      if (!old) return old;
      const current = old.pages
        .flatMap((p) => p.items)
        .find((m) => m.messageKey === message.messageKey);
      if (current) {
        if (!isNewer(message, current)) return old;
        return {
          ...old,
          pages: old.pages.map((p) => ({
            ...p,
            items: p.items.map((m) =>
              m.messageKey === message.messageKey ? message : m,
            ),
          })),
        };
      }
      const [first, ...others] = old.pages;
      return {
        ...old,
        pages: [{ ...first, items: [message, ...first.items] }, ...others],
      };
    },
  );
}

function applyMessage(
  qc: QueryClient,
  message: MessageDto,
  conversation: ConversationDto,
) {
  noteLabels(conversation);
  // Replace by channel + external id (server state is authoritative); this also drops the provisional entry.
  qc.setQueryData<ConversationPages>(qk.conversations, (old) => {
    if (!old) return old;
    const prev = findConversation(old, (c) => c.id === conversation.id);
    // Never move backwards if events arrive out of order.
    const keep =
      prev && prev.updatedAt > conversation.updatedAt ? prev : conversation;
    return putFirst(old, keep);
  });
  upsertTimeline(qc, conversation.id, message);
}

/** Show the message now; its persisted event replaces it (same messageKey) after the DB commit. */
function applyPending(qc: QueryClient, message: MessageDto) {
  const key = convKey(message);
  let conversationId = provisionalId(
    message.channelId,
    message.externalConversationId,
  );
  qc.setQueryData<ConversationPages>(qk.conversations, (old) => {
    if (!old) return old;
    const existing = findConversation(old, (c) => convKey(c) === key);
    if (existing) {
      conversationId = existing.id;
      const newer =
        !existing.lastMessageAt || message.sentAt > existing.lastMessageAt;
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
      return putFirst(old, updated);
    }
    const provisional: ConversationDto = {
      id: conversationId,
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
    return putFirst(old, provisional);
  });
  upsertTimeline(qc, conversationId, { ...message, conversationId });
}
