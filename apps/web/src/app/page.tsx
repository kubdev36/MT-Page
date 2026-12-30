"use client";

import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { MessagesSquare } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { ChatPanel } from "@/components/inbox/ChatPanel";
import { AppointmentsDialog } from "@/components/inbox/Appointments";
import type { AppointmentTab } from "@/lib/api";
import { ConversationList } from "@/components/inbox/ConversationList";
import { CustomerPanel } from "@/components/inbox/CustomerPanel";
import { type QuickFilter, SideBar } from "@/components/inbox/SideBar";
import { TopNav } from "@/components/inbox/TopNav";
import { alertNewMessage } from "@/lib/alerts";
import { openDrafts } from "@/lib/drafts";
import { useMe } from "@/lib/me";
import { matchesAssignees } from "@/lib/assignee-filter";
import { useAssignmentMe, usePresence } from "@/lib/assignment";
import { api, type ConversationDto, convKey, HttpError, type MessageDto, needsAttention, sortConversations } from "@/lib/api";
import { type LabelFilter, type LabelMatch, matchesLabels, useLabels, withLabels } from "@/lib/labels";
import { useMarks } from "@/lib/marks";
import { workPages } from "@/lib/pages";
import { applyRead, flattenConversations, LOST_EVENT, qk, resync, useRealtime } from "@/lib/realtime";
import { useUnsaved, watchStoredReplies } from "@/lib/replies";

const TITLE = "MTMPage POC";

const onVisibility = (changed: () => void) => {
  document.addEventListener("visibilitychange", changed);
  return () => document.removeEventListener("visibilitychange", changed);
};

export default function InboxPage() {
  const qc = useQueryClient();
  useEffect(() => watchStoredReplies(qc), [qc]);
  // Before a conversation opens: its composer starts from the draft left there on an earlier visit.
  const me = useMe();
  if (me) openDrafts(me.id);
  // As it was when selected: a search result may not be in the loaded list.
  const [selection, setSelection] = useState<ConversationDto | null>(null);
  // Channel + external id, not DB id, so the selection survives the provisional -> stored id switch.
  const selectedKey = selection && convKey(selection);
  const [goTo, setGoTo] = useState<{ messageKey: string } | null>(null);
  const tabVisible = useSyncExternalStore(onVisibility, () => !document.hidden, () => false);
  // Tắt thông báo: no sound for those. Channel + external id: a message may come before its conversation is stored.
  const mutedKeys = useRef<ReadonlySet<string>>(new Set());
  const { status } = useRealtime((m: MessageDto) => {
    if ((!tabVisible || convKey(m) !== selectedKey) && !mutedKeys.current.has(convKey(m))) alertNewMessage();
  });
  const [channel, setChannel] = useState("all");
  const [filter, setFilter] = useState<QuickFilter>("all");
  const labels = useLabels();
  const [chosenLabels, setLabelFilter] = useState<LabelFilter>(null);
  const [labelMatch, setLabelMatch] = useState<LabelMatch>("any");
  const labelFilter = labels.existing(chosenLabels);
  // "Lọc hội thoại được phân công": "" = all, else staff ids, "me", "team:<id>" and "none" separated by commas.
  const [assignee, setAssignee] = useState("");
  // "Có SĐT": only those whose customer has a phone.
  const [withPhone, setWithPhone] = useState(false);
  // "Chưa trả lời": only those whose last message is the customer's.
  const [unreplied, setUnreplied] = useState(false);
  // The tab "Lịch hẹn" is open on; null = closed.
  const [appointments, setAppointments] = useState<AppointmentTab | null>(null);
  const marks = useMarks();
  const assignment = useAssignmentMe();
  usePresence();
  // The open conversation went to someone else and this person no longer sees it.
  useEffect(() => {
    const lost = (e: Event) => setSelection((s) => (s?.id === (e as CustomEvent<number>).detail ? null : s));
    window.addEventListener(LOST_EVENT, lost);
    return () => window.removeEventListener(LOST_EVENT, lost);
  }, []);

  const conversations = useInfiniteQuery({
    queryKey: qk.conversations,
    queryFn: ({ pageParam }) => api.conversations(pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
  });
  // The list is paged, so the server finds the conversations by label. What is loaded already is checked here.
  const labelParam = Array.isArray(labelFilter) ? labelFilter.join(",") : (labelFilter ?? "");
  const filtered = labelParam !== "" || assignee !== "" || withPhone || unreplied;
  const byLabel = useInfiniteQuery({
    queryKey: [...qk.byLabel, labelParam, labelMatch, assignee, withPhone, unreplied],
    queryFn: ({ pageParam }) =>
      api.conversations(pageParam, { labels: labelParam, assignee, withPhone, unreplied, match: labelMatch }),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
    enabled: filtered,
  });
  // The list is paged, so the header counter comes from the server, not from the loaded pages.
  const unreadCount = useQuery({ queryKey: qk.unreadCount, queryFn: api.unreadCount });
  const { mutate: markRead } = useMutation({
    mutationFn: api.markRead,
    // Not read on the server, it would stay bold here and on every other screen: a bad line or a busy server gets
    // a few more tries. Refused (out of scope, gone): nothing to do.
    retry: (failures, e) => failures < 3 && e instanceof HttpError && e.retryable,
    onSuccess: (conv) => {
      applyRead(qc, conv);
      // Also when it is not in the loaded list.
      setSelection((s) => (s?.id === conv.id ? { ...s, unreadCount: conv.unreadCount } : s));
      qc.invalidateQueries({ queryKey: ["search"] });
      qc.invalidateQueries({ queryKey: qk.unreadCount });
    },
  });

  const { states, ids: labelIds } = labels;
  const all = useMemo(() => flattenConversations(conversations.data).map((c) => withLabels(states, c)), [conversations.data, states]);
  // Replies the platform did not take, and those our server did not.
  const undelivered = useQuery({ queryKey: qk.undelivered, queryFn: api.undelivered });
  const unsaved = useUnsaved();
  const attention = useMemo(() => {
    const local = [...unsaved.values()].filter((u) => needsAttention(u.message.delivery)).map((u) => u.conversation);
    return new Map([...(undelivered.data?.items ?? []), ...local].map((c) => [convKey(c), withLabels(states, c)]));
  }, [undelivered.data, unsaved, states]);
  const attentionKeys = useMemo(() => new Set(attention.keys()), [attention]);

  // The open conversation stays in a filtered list although reading it or resending ends the reason for it.
  const accepts = useCallback(
    (c: ConversationDto) =>
      (channel === "all" || c.channelId === channel) &&
      matchesLabels(c, labelFilter, labelIds, labelMatch) &&
      matchesAssignees(c, assignee, assignment?.staffId) &&
      (!withPhone || !!c.customerPhone) &&
      (!unreplied || (c.lastMessageAt != null && !c.lastMessageOutbound)) &&
      (filter === "all" || convKey(c) === selectedKey || (filter === "unread" ? c.unreadCount > 0 : attentionKeys.has(convKey(c)))),
    // `labelFilter` is made anew every time: its text stands for it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [channel, filter, selectedKey, attentionKeys, labelParam, labelMatch, labelIds, assignee, assignment?.staffId, withPhone, unreplied],
  );
  const items = useMemo(() => {
    const loaded = new Map(all.map((c) => [convKey(c), c]));
    // Those may be far down the paged list.
    const more = filter === "undelivered" ? [...attention.values()] : [];
    if (filtered) more.push(...flattenConversations(byLabel.data).map((c) => withLabels(states, c)));
    for (const c of more) if (!loaded.has(convKey(c))) loaded.set(convKey(c), c);
    // Pinned ones first, newest pin first, in the copy that is newer.
    for (const p of marks.pinned) {
      const c = loaded.get(convKey(p));
      if (!c || c.updatedAt < p.updatedAt) loaded.set(convKey(p), withLabels(states, p));
    }
    const sorted = sortConversations([...loaded.values()]).filter(accepts);
    const pins = marks.pinned.flatMap((p) => sorted.filter((c) => c.id === p.id));
    return [...pins, ...sorted.filter((c) => !marks.pinnedIds.has(c.id))];
  }, [all, filter, attention, accepts, filtered, byLabel.data, states, marks]);
  useEffect(() => {
    mutedKeys.current = marks.mutedKeys;
  }, [marks.mutedKeys]);
  const list = filtered ? byLabel : conversations;
  const selected = all.find((c) => convKey(c) === selectedKey) ?? (selection && withLabels(states, selection));
  // Opening a conversation reads it, and so does a message that arrives while it is open and the tab is in view.
  // Provisional (negative id): not in PG yet, nothing to mark as read. `updatedAt`: a pending message counts as
  // unread before it is stored, so its stored copy must be marked again although the count stays the same.
  const unreadId = tabVisible && selected && selected.id > 0 && selected.unreadCount > 0 ? selected.id : null;
  const unreadSince = selected?.updatedAt;
  useEffect(() => {
    if (unreadId !== null) markRead(unreadId);
  }, [unreadId, unreadSince, markRead]);
  const unreadConversations = unreadCount.data?.count ?? all.filter((c) => c.unreadCount > 0).length;
  useEffect(() => {
    document.title = unreadConversations > 0 ? `(${unreadConversations > 99 ? "99+" : unreadConversations}) ${TITLE}` : TITLE;
  }, [unreadConversations]);

  return (
    <div className="flex h-screen flex-col text-zinc-900">
      <TopNav
        page="/"
        unread={unreadConversations}
        channels={workPages()}
        channel={channel}
        onChannel={setChannel}
        status={status}
      />
      <div className="flex min-h-0 flex-1">
        <SideBar
          filter={filter}
          onFilter={setFilter}
          onRefresh={() => resync(qc)}
          undelivered={attention.size}
          labelFilter={labelFilter}
          onLabelFilter={setLabelFilter}
          labelMatch={labelMatch}
          onLabelMatch={setLabelMatch}
          assignee={assignee}
          onAssignee={setAssignee}
          withPhone={withPhone}
          onWithPhone={setWithPhone}
          unreplied={unreplied}
          onUnreplied={setUnreplied}
          onAppointments={() => setAppointments("all")}
        />
        <ConversationList
          items={items}
          loaded={all}
          accepts={accepts}
          undelivered={attentionKeys}
          labelFilter={labelFilter}
          onLabelFilter={setLabelFilter}
          labelMatch={labelMatch}
          assignee={assignee}
          onAssignee={setAssignee}
          withPhone={withPhone}
          onWithPhone={setWithPhone}
          unreplied={unreplied}
          onUnreplied={setUnreplied}
          pinned={marks.pinnedIds}
          muted={marks.muted}
          isLoading={list.isLoading}
          error={list.error as Error | null}
          hasMore={list.hasNextPage && filter !== "undelivered"}
          loadingMore={list.isFetchingNextPage}
          onLoadMore={list.fetchNextPage}
          onAppointments={setAppointments}
          selected={selectedKey}
          onSelect={(c, messageKey) => {
            setSelection(c);
            setGoTo(messageKey ? { messageKey } : null);
          }}
        />
        {selected ? (
          <>
            <ChatPanel key={selected.id} conversation={selected} goTo={goTo} />
            <CustomerPanel key={`p${selected.id}`} conversation={selected} onAssignee={setAssignee} onGoTo={(messageKey) => setGoTo({ messageKey })} />
          </>
        ) : (
          <div className="flex flex-1 flex-col items-center justify-center gap-3 bg-[#eceff1] text-slate-500">
            <MessagesSquare className="size-12 text-[#3b6fcf]/50" />
            <p className="text-sm">Chọn một hội thoại để bắt đầu</p>
          </div>
        )}
        {appointments && (
          <AppointmentsDialog
            tab={appointments}
            conversation={selected}
            onOpen={(c) => {
              setSelection(c);
              setGoTo(null);
            }}
            onClose={() => setAppointments(null)}
          />
        )}
      </div>
    </div>
  );
}

