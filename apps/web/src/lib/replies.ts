"use client";

import type { QueryClient } from "@tanstack/react-query";
import { api, type ConversationDto, HttpError, type MessageDto } from "./api";
import { upsertTimeline } from "./realtime";

const CLIENT_RETRIES = 4;

/**
 * Shows a local bubble at once, then POSTs with a clientMessageId generated ONCE: every retry (network error,
 * 409, 503, or "Thử lại") reuses the SAME id, so the server stores the reply once whatever happens.
 */
export async function sendReply(
  qc: QueryClient,
  conversation: ConversationDto,
  content: string,
  clientMessageId: string = crypto.randomUUID(),
) {
  const local = localReply(conversation, clientMessageId, content);
  upsertTimeline(qc, conversation.id, local);
  for (let attempt = 0; ; attempt++) {
    try {
      const stored = await api.sendReply(conversation.id, clientMessageId, content);
      upsertTimeline(qc, conversation.id, stored);
      return;
    } catch (e) {
      const retryable = e instanceof HttpError && e.retryable;
      if (!retryable || attempt >= CLIENT_RETRIES) {
        upsertTimeline(qc, conversation.id, {
          ...local,
          delivery: { ...local.delivery!, status: "failed", error: `Không lưu được tin: ${(e as Error).message}` },
        });
        return;
      }
      await new Promise((r) => setTimeout(r, 400 * 2 ** attempt));
    }
  }
}

/** Not stored yet -> post again with the same id; stored -> ask the server to resend. */
export async function retryReply(qc: QueryClient, conversation: ConversationDto, m: MessageDto) {
  if (m.id == null) {
    await sendReply(qc, conversation, m.content, m.externalMessageId.replace(/^out-/, ""));
    return;
  }
  try {
    upsertTimeline(qc, conversation.id, await api.retryReply(m.id));
  } catch {
    // Nothing changed on the server; the retry button stays.
  }
}

function localReply(c: ConversationDto, clientMessageId: string, content: string): MessageDto {
  const now = new Date().toISOString();
  const externalMessageId = `out-${clientMessageId}`;
  return {
    messageKey: `${c.channelId}:${externalMessageId}`,
    id: null,
    channelId: c.channelId,
    conversationId: c.id,
    externalConversationId: c.externalConversationId,
    externalMessageId,
    senderId: "agent",
    direction: "outbound",
    content,
    sentAt: now,
    receivedAt: now,
    persistedAt: null,
    state: "pending",
    traceId: "",
    delivery: { status: "sending", attempts: 0, version: -1, error: null, deliveredAt: null, providerMessageId: null },
  };
}
