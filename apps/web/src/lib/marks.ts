"use client";

// Ghim hội thoại and Tắt thông báo: each person's own, so no event tells other screens; this one changes its copy at
// once and asks the server again after.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useMemo } from "react";
import { api, type ConversationDto, convKey, HttpError } from "./api";
import { qk } from "./realtime";

type Muted = { id: number; channelId: string; externalConversationId: string };
type Marks = { pinned: ConversationDto[]; muted: Muted[] };
const NONE: Marks = { pinned: [], muted: [] };

export function useMarks() {
  const { data } = useQuery({ queryKey: qk.marks, queryFn: api.marks, staleTime: 60_000 });
  const marks = data ?? NONE;
  return useMemo(
    () => ({
      pinned: marks.pinned,
      pinnedIds: new Set(marks.pinned.map((c) => c.id)),
      muted: new Set(marks.muted.map((m) => m.id)),
      /** By channel + external id (convKey). */
      mutedKeys: new Set(marks.muted.map(convKey)),
    }),
    [marks],
  );
}

/** Pin or unpin, mute or unmute the conversation. `onError`: the reason, in Vietnamese. */
export function useMark(conv: ConversationDto, onError: (text: string) => void) {
  const qc = useQueryClient();
  const change = (update: (m: Marks) => Marks) => qc.setQueryData<Marks>(qk.marks, (old) => update(old ?? NONE));
  const settle = () => {
    qc.invalidateQueries({ queryKey: qk.marks });
    qc.invalidateQueries({ queryKey: qk.unreadCount });
  };
  const fail = (e: Error) =>
    onError(e instanceof HttpError && e.status === 409 && !e.retryable ? e.message.replace(/^409 /, "") : "Chưa lưu được. Hãy thử lại.");
  const pin = useMutation({
    mutationFn: (on: boolean) => (on ? api.pin(conv.id) : api.unpin(conv.id)),
    onMutate: (on) =>
      change((m) => ({ ...m, pinned: on ? [conv, ...m.pinned.filter((c) => c.id !== conv.id)] : m.pinned.filter((c) => c.id !== conv.id) })),
    onError: fail,
    onSettled: settle,
  });
  const mute = useMutation({
    mutationFn: (on: boolean) => (on ? api.mute(conv.id) : api.unmute(conv.id)),
    onMutate: (on) => change((m) => ({ ...m, muted: [...m.muted.filter((x) => x.id !== conv.id), ...(on ? [conv] : [])] })),
    onError: fail,
    onSettled: settle,
  });
  return { pin: (on: boolean) => pin.mutate(on), mute: (on: boolean) => mute.mutate(on), busy: pin.isPending || mute.isPending };
}
