"use client";

import { useInfiniteQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { api, sortMessages } from "./api";
import { qk } from "./realtime";
import { useUnsaved } from "./replies";

export function useMessages(conversationId: number) {
  const q = useInfiniteQuery({
    queryKey: qk.messages(conversationId),
    queryFn: ({ pageParam }) => api.messages(conversationId, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
  });
  const unsaved = useUnsaved();
  const messages = useMemo(() => {
    const stored = q.data?.pages.flatMap((p) => p.items) ?? [];
    const keys = new Set(stored.map((m) => m.messageKey));
    const local = [...unsaved.values()].map((u) => u.message).filter((m) => m.conversationId === conversationId && !keys.has(m.messageKey));
    return sortMessages([...stored, ...local]);
  }, [q.data, unsaved, conversationId]);
  return { q, messages };
}
