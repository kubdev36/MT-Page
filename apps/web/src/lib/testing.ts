// Messages and conversations for the unit tests (*.test.ts). Not used by the app.

import type { ConversationDto, DeliveryDto, MessageDto, Page } from "./api.ts";
import type { InfiniteData } from "@tanstack/react-query";

export const CHANNEL = "oa-test-001";

/** A customer's message, stored, sent at 09:00 UTC on 2026-12-19 unless `over` says otherwise. */
export function msg(key: string, over: Partial<MessageDto> = {}): MessageDto {
  const at = new Date(Date.UTC(2026, 11, 19, 9, 0)).toISOString();
  return {
    messageKey: `${CHANNEL}:${key}`,
    id: 1,
    channelId: CHANNEL,
    conversationId: 10,
    externalConversationId: "conv-1",
    externalMessageId: key,
    senderId: "cust-1",
    direction: "inbound",
    content: key,
    attachments: [],
    sentAt: at,
    receivedAt: at,
    persistedAt: at,
    state: "persisted",
    traceId: "t",
    ...over,
  };
}

/** An agent's reply, sent, with its delivery state. */
export function reply(key: string, delivery: Partial<DeliveryDto> = {}, over: Partial<MessageDto> = {}): MessageDto {
  return msg(key, {
    direction: "outbound",
    senderId: "agent",
    externalMessageId: `out-${key}`,
    messageKey: `${CHANNEL}:out-${key}`,
    staffId: 7,
    delivery: {
      status: "sent",
      attempts: 1,
      version: 2,
      error: null,
      deliveredAt: "2026-12-19T09:00:05Z",
      providerMessageId: `pm-${key}`,
      ...delivery,
    },
    ...over,
  });
}

/** `minutes` after 09:00 UTC on 2026-12-19 (+ `days`). */
export const at = (minutes: number, days = 0) => new Date(Date.UTC(2026, 11, 19 + days, 9, minutes)).toISOString();

export function conv(id: number, over: Partial<ConversationDto> = {}): ConversationDto {
  return {
    id,
    channelId: CHANNEL,
    externalConversationId: `conv-${id}`,
    externalCustomerId: `cust-${id}`,
    lastMessageAt: at(0),
    lastMessageExternalId: "m0",
    lastMessagePreview: "hi",
    unreadCount: 0,
    updatedAt: at(0),
    labelIds: [],
    labelsVersion: 0,
    ...over,
  };
}

/** Cached infinite-query pages, one array per page. */
export function pages<T>(...items: T[][]): InfiniteData<Page<T>> {
  return { pages: items.map((i) => ({ items: i, nextCursor: null }) as unknown as Page<T>), pageParams: items.map((_, i) => i) };
}

export const items = <T>(data: InfiniteData<Page<T>>) => data.pages.map((p) => p.items);
