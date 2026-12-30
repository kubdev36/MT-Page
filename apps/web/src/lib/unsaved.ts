"use client";

import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import type { ConversationDto, MessageDto } from "./api";

/**
 * Replies the server does not have yet, by messageKey: being posted, or failed. Not in the query cache, where a refetch
 * would drop them without a word. Sending them is replies.ts.
 */
export type Unsaved = { conversation: ConversationDto; message: MessageDto };
const NONE: ReadonlyMap<string, Unsaved> = new Map();
let unsaved = NONE;
const listeners = new Set<() => void>();

/** A reload loses them: the browser asks first. */
const warnBeforeLeaving = (e: BeforeUnloadEvent) => e.preventDefault();

export function setUnsaved(key: string, value: Unsaved | null) {
  const next = new Map(unsaved);
  if (value) next.set(key, value);
  else next.delete(key);
  if ((next.size > 0) !== (unsaved.size > 0)) (next.size > 0 ? addEventListener : removeEventListener)("beforeunload", warnBeforeLeaving);
  unsaved = next;
  listeners.forEach((l) => l());
}

export const unsavedReplies = () => unsaved;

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

/**
 * Replies whose POST is running, and those of them a timeline showed stored meanwhile: an answer lost (timed out,
 * line cut) after the server stored the reply must not mark it failed once the stored copy is in.
 */
const posting = new Set<string>();
const storedWhilePosting = new Set<string>();

/** Runs `post` for the reply `key`; `stored()` tells it whether a timeline has shown the reply stored meanwhile. */
export async function whilePosting<T>(key: string, post: (stored: () => boolean) => Promise<T>): Promise<T> {
  posting.add(key);
  try {
    return await post(() => storedWhilePosting.has(key));
  } finally {
    posting.delete(key);
    storedWhilePosting.delete(key);
  }
}

/** What else goes with a reply once it is stored (replies.ts: its picked files). */
let onStored: (u: Unsaved) => void = () => {};
export const whenStored = (f: (u: Unsaved) => void) => {
  onStored = f;
};

/**
 * Drops the local bubble of a reply as soon as its stored copy is in a timeline, however it came (socket event, POST
 * answer, or refetch after a reconnect). Without it a reply that failed here but was stored stayed "undelivered" in
 * the list and the sidebar, with no bubble left to dismiss, and the browser asked before every reload.
 */
export function watchStoredReplies(qc: QueryClient) {
  return qc.getQueryCache().subscribe((e) => {
    if (unsaved.size === 0 || e.type !== "updated" || e.action.type !== "success" || e.query.queryKey[0] !== "messages") return;
    const data = e.query.state.data as { pages?: { items: MessageDto[] }[] } | undefined;
    for (const p of data?.pages ?? []) {
      for (const m of p.items) {
        const u = m.id != null ? unsaved.get(m.messageKey) : undefined;
        if (!u) continue;
        if (posting.has(m.messageKey)) storedWhilePosting.add(m.messageKey);
        onStored(u);
        setUnsaved(m.messageKey, null);
      }
    }
  });
}
