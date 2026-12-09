"use client";

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { MessagesSquare } from "lucide-react";
import { useMemo, useState } from "react";
import { ChatPanel } from "@/components/inbox/ChatPanel";
import { ConversationList } from "@/components/inbox/ConversationList";
import { CustomerPanel } from "@/components/inbox/CustomerPanel";
import { type QuickFilter, SideBar } from "@/components/inbox/SideBar";
import { TopNav } from "@/components/inbox/TopNav";
import { api, CHANNELS, type ConversationDto, convKey, type Page, sortConversations } from "@/lib/api";
import { qk, useRealtime } from "@/lib/realtime";

export default function InboxPage() {
  const qc = useQueryClient();
  const { status, lastEventAt } = useRealtime();
  // Selected by channel + external id, not by DB id: in mode C a conversation starts with a provisional
  // negative id and gets its real id once committed; the selection must survive that switch.
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [channel, setChannel] = useState("all");
  const [filter, setFilter] = useState<QuickFilter>("all");

  const conversations = useQuery({ queryKey: qk.conversations, queryFn: api.conversations });
  const markRead = useMutation({
    mutationFn: api.markRead,
    onSuccess: (conv) =>
      qc.setQueryData<Page<ConversationDto>>(qk.conversations, (old) =>
        old ? { ...old, items: old.items.map((c) => (c.id === conv.id ? conv : c)) } : old,
      ),
  });

  const all = conversations.data?.items ?? [];
  const items = useMemo(
    () =>
      sortConversations(all).filter(
        (c) => (channel === "all" || c.channelId === channel) && (filter === "all" || c.unreadCount > 0),
      ),
    [all, channel, filter],
  );
  // Read the selected conversation from the live list so realtime updates show in every panel.
  const selected = all.find((c) => convKey(c) === selectedKey) ?? null;
  const unreadConversations = all.filter((c) => c.unreadCount > 0).length;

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
          }}
        />
        <ConversationList
          items={items}
          isLoading={conversations.isLoading}
          error={conversations.error as Error | null}
          selected={selected?.id ?? null}
          onSelect={(c) => {
            setSelectedKey(convKey(c));
            // A provisional conversation (negative id) is not in PG yet: nothing to mark as read.
            if (c.unreadCount > 0 && c.id > 0) markRead.mutate(c.id);
          }}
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
