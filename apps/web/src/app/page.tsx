"use client";

import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { MessagesSquare } from "lucide-react";
import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { ChatPanel } from "@/components/inbox/ChatPanel";
import { ConversationList } from "@/components/inbox/ConversationList";
import { CustomerPanel } from "@/components/inbox/CustomerPanel";
import { type QuickFilter, SideBar } from "@/components/inbox/SideBar";
import { TopNav } from "@/components/inbox/TopNav";
import { api, CHANNELS, convKey, sortConversations } from "@/lib/api";
import { applyRead, flattenConversations, qk, useRealtime } from "@/lib/realtime";

const onVisibility = (changed: () => void) => {
  document.addEventListener("visibilitychange", changed);
  return () => document.removeEventListener("visibilitychange", changed);
};

export default function InboxPage() {
  const qc = useQueryClient();
  const { status, lastEventAt } = useRealtime();
  // Keyed by channel + external id, not DB id, so the selection survives the provisional -> stored id switch.
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [channel, setChannel] = useState("all");
  const [filter, setFilter] = useState<QuickFilter>("all");

  const conversations = useInfiniteQuery({
    queryKey: qk.conversations,
    queryFn: ({ pageParam }) => api.conversations(pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
  });
  // The list is paged, so the header counter comes from the server, not from the loaded pages.
  const unreadCount = useQuery({ queryKey: qk.unreadCount, queryFn: api.unreadCount });
  const { mutate: markRead } = useMutation({
    mutationFn: api.markRead,
    onSuccess: (conv) => {
      applyRead(qc, conv);
      qc.invalidateQueries({ queryKey: qk.unreadCount });
    },
  });

  const all = useMemo(() => flattenConversations(conversations.data), [conversations.data]);
  const items = useMemo(
    () =>
      sortConversations(all).filter(
        (c) => (channel === "all" || c.channelId === channel) && (filter === "all" || c.unreadCount > 0),
      ),
    [all, channel, filter],
  );
  const selected = all.find((c) => convKey(c) === selectedKey) ?? null;
  // Opening a conversation reads it, and so does a message that arrives while it is open and the tab is in view.
  // Provisional (negative id): not in PG yet, nothing to mark as read. `updatedAt`: a pending message counts as
  // unread before it is stored, so its stored copy must be marked again although the count stays the same.
  const tabVisible = useSyncExternalStore(onVisibility, () => !document.hidden, () => false);
  const unreadId = tabVisible && selected && selected.id > 0 && selected.unreadCount > 0 ? selected.id : null;
  const unreadSince = selected?.updatedAt;
  useEffect(() => {
    if (unreadId !== null) markRead(unreadId);
  }, [unreadId, unreadSince, markRead]);
  const unreadConversations = unreadCount.data?.count ?? all.filter((c) => c.unreadCount > 0).length;

  return (
    <div className="flex h-screen flex-col text-zinc-900">
      <TopNav
        unread={unreadConversations}
        channels={CHANNELS}
        channel={channel}
        onChannel={setChannel}
        status={status}
        lastEventAt={lastEventAt}
      />
      <div className="flex min-h-0 flex-1">
        <SideBar
          filter={filter}
          onFilter={setFilter}
          onRefresh={() => {
            qc.invalidateQueries({ queryKey: qk.conversations });
            qc.invalidateQueries({ queryKey: ["messages"] });
            qc.invalidateQueries({ queryKey: qk.unreadCount });
          }}
        />
        <ConversationList
          items={items}
          isLoading={conversations.isLoading}
          error={conversations.error as Error | null}
          hasMore={conversations.hasNextPage}
          loadingMore={conversations.isFetchingNextPage}
          onLoadMore={conversations.fetchNextPage}
          selected={selected?.id ?? null}
          onSelect={(c) => setSelectedKey(convKey(c))}
        />
        {selected ? (
          <>
            <ChatPanel key={selected.id} conversation={selected} />
            <CustomerPanel key={`p${selected.id}`} conversation={selected} />
          </>
        ) : (
          <div className="flex flex-1 flex-col items-center justify-center gap-3 bg-[#eceff1] text-slate-500">
            <MessagesSquare className="size-12 text-[#3b6fcf]/50" />
            <p className="text-sm">Chọn một hội thoại để bắt đầu</p>
          </div>
        )}
      </div>
    </div>
  );
}
