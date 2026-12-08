"use client";

import { useInfiniteQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { api, sortMessages } from "./api";
import { qk } from "./realtime";

/** Message history of one conversation (cursor pages, oldest -> newest once merged). Shared cache entry. */
export function useMessages(conversationId: number) {
  const q = useInfiniteQuery({
    queryKey: qk.messages(conversationId),
    queryFn: ({ pageParam }) => api.messages(conversationId, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
  });
  const messages = useMemo(() => sortMessages(q.data?.pages.flatMap((p) => p.items) ?? []), [q.data]);
  return { q, messages };
}
