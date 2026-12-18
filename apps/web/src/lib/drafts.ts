"use client";

import { useSyncExternalStore } from "react";
import type { MessageDto } from "./api";
import type { PickedFile } from "./files";

/** Sent right after the reply: the child messages of a quick message. */
export type Following = { content: string; files: PickedFile[]; textFirst: boolean };

/** What the agent has not sent yet, by convKey. In memory: kept between conversations, not across a reload. */
export type Draft = { text: string; picked: PickedFile[]; following: Following[]; quoting: MessageDto | null; textFirst: boolean };

const drafts = new Map<string, Draft>();
const NONE: ReadonlyMap<string, Draft> = new Map();
let published = NONE;
const listeners = new Set<() => void>();

export const draftOf = (key: string): Draft => drafts.get(key) ?? { text: "", picked: [], following: [], quoting: null, textFirst: false };

/** Called on every key press, so the list is not told: see publishDrafts. */
export function saveDraft(key: string, draft: Draft) {
  if (draft.text.trim() || draft.picked.length > 0 || draft.following.length > 0 || draft.quoting) drafts.set(key, draft);
  else drafts.delete(key);
}

/** When the agent leaves a conversation: the list shows its draft from then on. */
export function publishDrafts() {
  published = new Map(drafts);
  listeners.forEach((l) => l());
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export const useDrafts = () =>
  useSyncExternalStore(
    subscribe,
    () => published,
    () => NONE,
  );
