"use client";

import { type InfiniteData, type QueryClient, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { CHANNELS, type ConversationDto, type MessageDto, type Page, type RealtimeEvent, WS_URL } from "./api";

export type WsStatus = "connecting" | "open" | "reconnecting";

export const qk = {
  conversations: ["conversations"] as const,
  messages: (id: number) => ["messages", id] as const,
};

/**
 * Realtime is a hint, REST is the truth:
 *  - every event is upserted by key (conversation.id / message.messageKey), so duplicates are harmless;
 *  - after any reconnect or a `resync` event we refetch everything over REST,
 *    because Redis Pub/Sub does not replay what we missed while disconnected.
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

function applyMessage(qc: QueryClient, message: MessageDto, conversation: ConversationDto) {
  // Conversation list: replace by id (server state is authoritative, it already has unread/last message).
  qc.setQueryData<Page<ConversationDto>>(qk.conversations, (old) => {
    if (!old) return old;
    const rest = old.items.filter((c) => c.id !== conversation.id);
    const prev = old.items.find((c) => c.id === conversation.id);
    // Never move backwards if events arrive out of order.
    const keep = prev && prev.updatedAt > conversation.updatedAt ? prev : conversation;
    return { ...old, items: [keep, ...rest] };
  });

  // Timeline: only if it is loaded; insert into the newest page unless the key already exists.
  qc.setQueryData<InfiniteData<Page<MessageDto>>>(qk.messages(conversation.id), (old) => {
    if (!old) return old;
    const exists = old.pages.some((p) => p.items.some((m) => m.messageKey === message.messageKey));
    if (exists) {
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
