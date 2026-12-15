"use client";

import { type InfiniteData, type QueryClient, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import {
  CHANNELS,
  type ConversationDto,
  convKey,
  isNewer,
  type MessageDto,
  type Page,
  provisionalId,
  type RealtimeEvent,
  WS_URL,
} from "./api";

export type WsStatus = "connecting" | "open" | "reconnecting";

export const qk = {
  conversations: ["conversations"] as const,
  messages: (id: number) => ["messages", id] as const,
};

/**
 * Realtime is a hint, REST is the truth: events are upserted by key (duplicates are harmless) and never move
 * a message backwards (any order is fine); after a reconnect or `resync` we refetch over REST, because Redis
 * Pub/Sub does not replay what was missed.
 */
export function useRealtime() {
  const qc = useQueryClient();
  const [status, setStatus] = useState<WsStatus>("connecting");
  const [lastEventAt, setLastEventAt] = useState<number | null>(null);
  const attempt = useRef(0);

  useEffect(() => {
    let ws: WebSocket | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let closed = false;

    const connect = () => {
      setStatus(attempt.current === 0 ? "connecting" : "reconnecting");
      ws = new WebSocket(`${WS_URL}?channels=${encodeURIComponent(CHANNELS.join(","))}`);
      ws.onopen = () => {
        if (attempt.current > 0) resync(qc); // we may have missed events while down
        attempt.current = 0;
        setStatus("open");
      };
      ws.onmessage = (e) => {
        const ev = JSON.parse(e.data) as RealtimeEvent;
        setLastEventAt(Date.now());
        if (ev.type === "message.persisted") applyMessage(qc, ev.message, ev.conversation);
        else if (ev.type === "message.pending") applyPending(qc, ev.message);
        else if (ev.type === "message.updated" && ev.message.conversationId != null)
          upsertTimeline(qc, ev.message.conversationId, ev.message);
        else if (ev.type === "resync") resync(qc);
      };
      ws.onclose = () => {
        if (closed) return;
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

function resync(qc: QueryClient) {
  qc.invalidateQueries({ queryKey: qk.conversations });
  qc.invalidateQueries({ queryKey: ["messages"] });
}

/** Upsert into a loaded timeline, never moving a message backwards (see isNewer). */
export function upsertTimeline(qc: QueryClient, conversationId: number, message: MessageDto) {
  qc.setQueryData<InfiniteData<Page<MessageDto>>>(qk.messages(conversationId), (old) => {
    if (!old) return old;
    const current = old.pages.flatMap((p) => p.items).find((m) => m.messageKey === message.messageKey);
    if (current) {
      if (!isNewer(message, current)) return old;
      return {
        ...old,
        pages: old.pages.map((p) => ({
          ...p,
          items: p.items.map((m) => (m.messageKey === message.messageKey ? message : m)),
        })),
      };
    }
    const [first, ...others] = old.pages;
    return { ...old, pages: [{ ...first, items: [message, ...first.items] }, ...others] };
  });
}

function applyMessage(qc: QueryClient, message: MessageDto, conversation: ConversationDto) {
  // Replace by channel + external id (server state is authoritative); this also drops the provisional entry.
  const key = convKey(conversation);
  qc.setQueryData<Page<ConversationDto>>(qk.conversations, (old) => {
    if (!old) return old;
    const prev = old.items.find((c) => c.id === conversation.id);
    const rest = old.items.filter((c) => convKey(c) !== key);
    // Never move backwards if events arrive out of order.
    const keep = prev && prev.updatedAt > conversation.updatedAt ? prev : conversation;
    return { ...old, items: [keep, ...rest] };
  });
  upsertTimeline(qc, conversation.id, message);
}

/** Show the message now; its persisted event replaces it (same messageKey) after the DB commit. */
function applyPending(qc: QueryClient, message: MessageDto) {
  const key = convKey(message);
  let conversationId = provisionalId(message.channelId, message.externalConversationId);
  qc.setQueryData<Page<ConversationDto>>(qk.conversations, (old) => {
    if (!old) return old;
    const existing = old.items.find((c) => convKey(c) === key);
    if (existing) {
      conversationId = existing.id;
      const newer = !existing.lastMessageAt || message.sentAt > existing.lastMessageAt;
      const updated: ConversationDto = {
        ...existing,
        unreadCount: existing.unreadCount + 1,
        ...(newer && {
          lastMessageAt: message.sentAt,
          lastMessageExternalId: message.externalMessageId,
          lastMessagePreview: message.content,
        }),
      };
      return { ...old, items: [updated, ...old.items.filter((c) => c !== existing)] };
    }
    const provisional: ConversationDto = {
      id: conversationId,
      channelId: message.channelId,
      externalConversationId: message.externalConversationId,
      externalCustomerId: message.senderId,
      lastMessageAt: message.sentAt,
      lastMessageExternalId: message.externalMessageId,
      lastMessagePreview: message.content,
      unreadCount: 1,
      updatedAt: message.receivedAt,
    };
    return { ...old, items: [provisional, ...old.items] };
  });
  upsertTimeline(qc, conversationId, { ...message, conversationId });
}
