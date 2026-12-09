"use client";

import type { QueryClient } from "@tanstack/react-query";
import { api, type ConversationDto, HttpError, type MessageDto } from "./api";
import { upsertTimeline } from "./realtime";

const CLIENT_RETRIES = 4;

/**
 * Send an agent reply (ADR-009):
 *  1. show it at once (local bubble, delivery "sending", version -1);
 *  2. POST it with a clientMessageId generated ONCE here; on a network error / 409 / 503, post again
 *     with the SAME id, so the server stores it once whatever happens;
 *  3. the server answer (and later `message.updated` events) replace the bubble in place (same messageKey).
 * If the server cannot be reached at all, the bubble turns "failed" locally; "Thử lại" posts it again
 * with the same id.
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

/** "Thử lại" on a failed reply: not stored yet -> post again (same id); stored -> ask the server to resend. */
export async function retryReply(qc: QueryClient, conversation: ConversationDto, m: MessageDto) {
  if (m.id == null) {
    await sendReply(qc, conversation, m.content, m.externalMessageId.replace(/^out-/, ""));
    return;
  }
  try {
    upsertTimeline(qc, conversation.id, await api.retryReply(m.id));
  } catch {
    // Nothing changed on the server; the button stays, the agent can press it again.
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
