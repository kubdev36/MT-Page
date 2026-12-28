"use client";

import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { api, type ConversationDto, HttpError, type MessageDto, type QuoteDto } from "./api";
import { explain } from "./errors";
import { type PickedFile, release, uploaded } from "./files";
import { upsertTimeline } from "./realtime";

const CLIENT_RETRIES = 4;
/**
 * Retried on its own only this long: past it the bubble shows "Thử lại", so a bad line costs the agent half a minute,
 * not five timed-out tries, while the replies after it wait (one at a time per conversation).
 */
const RETRY_FOR_MS = 30_000;

/** After a failed try (that began `started`), whether to try again on its own. */
const tryAgain = (e: unknown, attempt: number, started: number, now: number) =>
  e instanceof HttpError && e.retryable && attempt < CLIENT_RETRIES && now - started < RETRY_FOR_MS;

/** Attachments of replies the server has not stored yet, by clientMessageId. */
const unsentFiles = new Map<string, PickedFile[]>();

/**
 * Replies the server does not have yet, by messageKey: being posted, or failed. Not in the query cache, where a refetch
 * would drop them without a word.
 */
type Unsaved = { conversation: ConversationDto; message: MessageDto };
const NONE: ReadonlyMap<string, Unsaved> = new Map();
let unsaved = NONE;
const listeners = new Set<() => void>();

function setUnsaved(key: string, value: Unsaved | null) {
  const next = new Map(unsaved);
  if (value) next.set(key, value);
  else next.delete(key);
  if ((next.size > 0) !== (unsaved.size > 0)) (next.size > 0 ? addEventListener : removeEventListener)("beforeunload", warnBeforeLeaving);
  unsaved = next;
  listeners.forEach((l) => l());
}

/** A reload loses them: the browser asks first. */
const warnBeforeLeaving = (e: BeforeUnloadEvent) => e.preventDefault();

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export const useUnsaved = () =>
  useSyncExternalStore(
    subscribe,
    () => unsaved,
    () => NONE,
  );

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
  const local = { ...localReply(conversation, clientMessageId, content, stickerId, quote), staffId: qc.getQueryData<{ id: number }>(["me"])?.id };
  setUnsaved(local.messageKey, { conversation, message: local });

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
  const started = Date.now();
  for (let attempt = 0; ; attempt++) {
    try {
      const ids: string[] = [];
      for (const f of files) ids.push(await uploaded(conversation.id, f));
      const stored = await api.sendReply(conversation.id, clientMessageId, local.content, ids, stickerId, local.quote?.message?.id);
      upsertTimeline(qc, conversation.id, stored);
      setUnsaved(local.messageKey, null);
      unsentFiles.delete(clientMessageId);
      for (const f of files) release(f);
      return;
    } catch (e) {
      if (!tryAgain(e, attempt, started, Date.now())) {
        const delivery = { ...local.delivery!, status: "failed" as const, error: `Không lưu được tin. ${explain(e, "Hãy thử lại.")}` };
        setUnsaved(local.messageKey, { conversation, message: { ...local, delivery } });
        return;
      }
      await new Promise((r) => setTimeout(r, 400 * 2 ** attempt));
    }
  }
}

/**
 * The buttons of a reply that failed or may not have gone: what they answer is null when done, else what to tell
 * the agent. Nothing changed on the server then, and the buttons stay.
 */
type Outcome = Promise<string | null>;

async function onServer(qc: QueryClient, conversation: ConversationDto, call: () => Promise<MessageDto>): Outcome {
  try {
    upsertTimeline(qc, conversation.id, await call());
    return null;
  } catch (e) {
    return explain(e);
  }
}

/** Not stored yet -> post again with the same id (it shows its own failure); stored -> ask the server to resend. */
export async function retryReply(qc: QueryClient, conversation: ConversationDto, m: MessageDto): Outcome {
  if (m.id == null) {
    const clientMessageId = m.externalMessageId.replace(/^out-/, "");
    const files = unsentFiles.get(clientMessageId);
    await sendReply(qc, conversation, { content: m.content, files, stickerId: stickerOf(m), quote: m.quote }, clientMessageId);
    return null;
  }
  const id = m.id;
  return onServer(qc, conversation, () => api.retryReply(id));
}

export async function confirmSent(qc: QueryClient, conversation: ConversationDto, m: MessageDto): Outcome {
  if (m.id == null) return null;
  const id = m.id;
  return onServer(qc, conversation, () => api.confirmSent(id));
}

/** The agent has dealt with it in another way. A reply the server never had is simply removed. */
export async function dismissReply(qc: QueryClient, conversation: ConversationDto, m: MessageDto): Outcome {
  if (m.id == null) {
    const clientMessageId = m.externalMessageId.replace(/^out-/, "");
    for (const f of unsentFiles.get(clientMessageId) ?? []) release(f);
    unsentFiles.delete(clientMessageId);
    setUnsaved(m.messageKey, null);
    return null;
  }
  const id = m.id;
  return onServer(qc, conversation, () => api.dismissReply(id));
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
          ...(f.type === "file" && { name: f.name, size: f.size ?? undefined }),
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
