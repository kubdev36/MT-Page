"use client";

import type { QueryClient } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";
import { api, type ConversationDto, convKey, HttpError } from "./api";
import type { PickedFile } from "./files";
import { qk } from "./realtime";

/** What has not been saved yet, kept between conversations, not across a reload. Replaced as a whole on every change. */
export type NoteDraft = { text: string; color: string | null; picked: PickedFile[]; saving?: boolean; problem?: string | null };

const EMPTY: NoteDraft = { text: "", color: null, picked: [] };
const drafts = new Map<string, NoteDraft>();
const listeners = new Set<() => void>();

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export const useNoteDraft = (c: ConversationDto) =>
  useSyncExternalStore(
    subscribe,
    () => drafts.get(convKey(c)) ?? EMPTY,
    () => EMPTY,
  );

/**
 * An edit also forgets the id of a save that failed: that save may have reached the server, and the same id would
 * bring back the old content.
 */
export function editNote(c: ConversationDto, change: Partial<NoteDraft>) {
  clientIds.delete(convKey(c));
  put(c, { ...(drafts.get(convKey(c)) ?? EMPTY), problem: null, ...change });
}

const clientIds = new Map<string, string>();

function put(c: ConversationDto, draft: NoteDraft) {
  drafts.set(convKey(c), draft);
  listeners.forEach((l) => l());
}

export const hasContent = (d: NoteDraft) => d.text.trim() !== "" || d.picked.length > 0;

/** The draft stays until the note is stored and shown; a failure is told beside it. */
export async function saveNote(qc: QueryClient, c: ConversationDto) {
  const key = convKey(c);
  const draft = drafts.get(key);
  if (!draft || draft.saving || !hasContent(draft)) return;
  put(c, { ...draft, saving: true, problem: null });
  const clientNoteId = clientIds.get(key) ?? crypto.randomUUID();
  clientIds.set(key, clientNoteId);
  try {
    const ids: string[] = [];
    for (const f of draft.picked) ids.push((f.id ??= (await api.upload(c.id, f.file, f.type)).id));
    await api.createNote(c.id, { clientNoteId, content: draft.text.trim(), color: draft.color, attachmentIds: ids });
  } catch (e) {
    const reason = e instanceof HttpError && !e.retryable ? `: ${e.message}` : ". Kiểm tra mạng rồi lưu lại.";
    put(c, { ...draft, saving: false, problem: `Chưa lưu được ghi chú${reason}` });
    return;
  }
  await qc.invalidateQueries({ queryKey: qk.notes(c.id) });
  for (const f of draft.picked) URL.revokeObjectURL(f.url);
  clientIds.delete(key);
  drafts.delete(key);
  listeners.forEach((l) => l());
}
