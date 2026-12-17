"use client";

import type { QueryClient } from "@tanstack/react-query";
import { api, type ConversationDto, HttpError, type MessageDto, type QuoteDto } from "./api";
import { upsertTimeline } from "./realtime";

const CLIENT_RETRIES = 4;

/** `url` = object URL of the file, for the preview. */
export type PickedFile = { file: File; type: "image" | "file"; url: string };

/** Attachments of replies the server has not stored yet, by clientMessageId, with the upload id once uploaded. */
const unsentFiles = new Map<string, (PickedFile & { id?: string })[]>();

/** Replies of one conversation are stored one at a time, so a text cannot overtake a file still uploading. */
const queues = new Map<number, Promise<void>>();

/**
 * Shows a local bubble at once, then POSTs with a clientMessageId generated ONCE: every retry (network error,
 * 409, 503, or "Thử lại") reuses the SAME id, so the server stores the reply once whatever happens.
 */
export async function sendReply(
  qc: QueryClient,
  conversation: ConversationDto,
  { content = "", files = [], stickerId, quote }: { content?: string; files?: PickedFile[]; stickerId?: string; quote?: QuoteDto },
  clientMessageId: string = crypto.randomUUID(),
) {
  if (files.length > 0) unsentFiles.set(clientMessageId, files);
  const local = localReply(conversation, clientMessageId, content, stickerId, quote);
  upsertTimeline(qc, conversation.id, local);

  const turn = (queues.get(conversation.id) ?? Promise.resolve()).then(() =>
    storeReply(qc, conversation, local, clientMessageId),
  );
  queues.set(conversation.id, turn);
  await turn;
  if (queues.get(conversation.id) === turn) queues.delete(conversation.id);
}

/** Never rejects: a failure is shown on the bubble. */
async function storeReply(qc: QueryClient, conversation: ConversationDto, local: MessageDto, clientMessageId: string) {
  const files = unsentFiles.get(clientMessageId) ?? [];
  const stickerId = stickerOf(local);
  for (let attempt = 0; ; attempt++) {
    try {
      const ids: string[] = [];
      for (const f of files) ids.push((f.id ??= (await api.upload(conversation.id, f.file, f.type)).id));
      const stored = await api.sendReply(conversation.id, clientMessageId, local.content, ids, stickerId, local.quote?.message?.id);
      upsertTimeline(qc, conversation.id, stored);
      unsentFiles.delete(clientMessageId);
      for (const f of files) URL.revokeObjectURL(f.url);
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
    const clientMessageId = m.externalMessageId.replace(/^out-/, "");
    const files = unsentFiles.get(clientMessageId);
    await sendReply(qc, conversation, { content: m.content, files, stickerId: stickerOf(m), quote: m.quote }, clientMessageId);
    return;
  }
  try {
    upsertTimeline(qc, conversation.id, await api.retryReply(m.id));
  } catch {
    // Nothing changed on the server; the retry button stays.
  }
}

export async function confirmSent(qc: QueryClient, conversation: ConversationDto, m: MessageDto) {
  if (m.id == null) return;
  try {
    upsertTimeline(qc, conversation.id, await api.confirmSent(m.id));
  } catch {
    // Nothing changed on the server; the buttons stay.
  }
}

const stickerOf = (m: MessageDto) => m.attachments?.find((a) => a.type === "sticker")?.id;

function localReply(c: ConversationDto, clientMessageId: string, content: string, stickerId?: string, quote?: QuoteDto): MessageDto {
  const files = unsentFiles.get(clientMessageId) ?? [];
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
    attachments: stickerId
      ? [{ id: stickerId, type: "sticker" }]
      : files.map((f) => ({
          id: f.url,
          type: f.type,
          localUrl: f.url,
          ...(f.type === "file" && { name: f.file.name, size: f.file.size }),
        })),
    quote,
    sentAt: now,
    receivedAt: now,
    persistedAt: null,
    state: "pending",
    traceId: "",
    delivery: { status: "sending", attempts: 0, version: -1, error: null, deliveredAt: null, providerMessageId: null },
  };
}
