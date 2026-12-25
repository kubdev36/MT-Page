"use client";

import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import {
  type AssignmentMe,
  api,
  type ConversationDto,
  type MessageDto,
  needsAttention,
  provisionalId,
  type RealtimeEvent,
  toLogin,
  wsUrl,
} from "./api";
import { noteLabels } from "./labels";
import { workPages } from "./pages";
import { change, replayAfterFetch } from "./replay";
import { sharedItems } from "./shared";
import {
  canSee,
  type ConversationPages,
  findMessage,
  type MessagePages,
  upsertMessage,
  mayHoldContact,
  withAssignment,
  withCustomer,
  withPendingMessage,
  withRead,
  withStoredMessage,
} from "./timeline";

export { canSee, type ConversationPages, flattenConversations } from "./timeline";

export type WsStatus = "connecting" | "open" | "reconnecting";

export const qk = {
  conversations: ["conversations"] as const,
  messages: (id: number) => ["messages", id] as const,
  /** Pages of api.shared. */
  shared: (id: number) => ["shared", id] as const,
  notes: (id: number) => ["notes", id] as const,
  /** Every list of Lịch hẹn: of a conversation, of a tab, the notices. */
  appointments: ["appointments"] as const,
  conversationAppointments: (id: number) => ["appointments", "conversation", id] as const,
  myAppointments: (tab: string) => ["appointments", "mine", tab] as const,
  waitingAppointments: ["appointments", "waiting"] as const,
  openAppointments: ["appointments", "open"] as const,
  /** api.customer of one conversation. */
  customer: (id: number) => ["customer", id] as const,
  unreadCount: ["unread-count"] as const,
  undelivered: ["undelivered"] as const,
  labelGroups: ["label-groups"] as const,
  /** api.labelCounts, for "Lọc hội thoại theo nhãn". */
  labelCounts: ["label-counts"] as const,
  /** api.marks: the person's pins and mutes. */
  marks: ["marks"] as const,
  /** api.pages: the connected pages and the chosen ones. */
  pages: ["pages"] as const,
  quickGroups: ["quick-groups"] as const,
  /** Pages of conversations with one of these labels, or of one owner, see api.conversations. */
  byLabel: ["by-label"] as const,
  assignmentMe: ["assignment-me"] as const,
  people: ["people"] as const,
  assignmentSetup: ["assignment-setup"] as const,
  /** Owner and history of one conversation. */
  assignment: (id: number) => ["assignment", id] as const,
  /** Theo dõi nhân viên / Báo cáo > Chia hội thoại over [from, to]. */
  assignmentStats: (from: string, to: string, channels = "") => ["assignment-stats", from, to, channels] as const,
  labelReport: (kind: string, from: string, to: string, channels = "", group = "") => ["label-report", kind, from, to, channels, group] as const,
  staffReport: (from: string, to: string, channels = "") => ["staff-report", from, to, channels] as const,
  loginHistory: (from: string, to: string, kind: string, offset: number) => ["login-history", from, to, kind, offset] as const,
};

/** Sent on window when the open conversation went to someone else and is no longer seen. Detail: its id. */
export const LOST_EVENT = "mtm:conversation-lost";

/** A conversation changed hands: take its new owner, add it to the list or take it off. */
function applyAssignment(qc: QueryClient, conv: ConversationDto) {
  const sees = canSee(qc.getQueryData<AssignmentMe>(qk.assignmentMe), conv);
  change<ConversationPages>(qc, qk.conversations, (old) => withAssignment(old, conv, sees));
  if (!sees) window.dispatchEvent(new CustomEvent(LOST_EVENT, { detail: conv.id }));
  refreshByLabel(qc);
  refreshUnreadCount(qc);
  refreshUndelivered(qc);
  qc.invalidateQueries({ queryKey: qk.assignment(conv.id) });
}

/** Refetch the unread counter at most once per second: under load every event would otherwise trigger a request. */
let unreadTimer: ReturnType<typeof setTimeout> | undefined;
export function refreshUnreadCount(qc: QueryClient) {
  if (unreadTimer) return;
  unreadTimer = setTimeout(() => {
    unreadTimer = undefined;
    qc.invalidateQueries({ queryKey: qk.unreadCount });
  }, 1000);
}

/** Same for the conversations with an undelivered reply. */
let undeliveredTimer: ReturnType<typeof setTimeout> | undefined;
function refreshUndelivered(qc: QueryClient) {
  undeliveredTimer ??= setTimeout(() => {
    undeliveredTimer = undefined;
    qc.invalidateQueries({ queryKey: qk.undelivered });
  }, 1000);
}

/** Same for the lists by label. */
let byLabelTimer: ReturnType<typeof setTimeout> | undefined;
function refreshByLabel(qc: QueryClient) {
  byLabelTimer ??= setTimeout(() => {
    byLabelTimer = undefined;
    qc.invalidateQueries({ queryKey: qk.byLabel });
  }, 1000);
}

/** Does this change of a reply add its conversation to the undelivered ones, or may it remove it? */
function touchesUndelivered(qc: QueryClient, m: MessageDto) {
  const listed =
    qc.getQueryData<{ items: ConversationDto[] }>(qk.undelivered)?.items ?? [];
  return (
    needsAttention(m.delivery) || listed.some((c) => c.id === m.conversationId)
  );
}

/** Take the unread count of a mark-as-read answer (see withRead), in every list that shows the conversation. */
export function applyRead(qc: QueryClient, conv: ConversationDto) {
  for (const queryKey of [qk.conversations, qk.byLabel]) {
    qc.setQueriesData<ConversationPages>({ queryKey }, (old) => (old ? withRead(old, conv) : old));
  }
}

/** The customer's name or phone changed: in every list, and their details are loaded again. */
export function applyCustomer(qc: QueryClient, conv: ConversationDto) {
  change<ConversationPages>(qc, qk.conversations, (old) => withCustomer(old, conv));
  qc.setQueriesData<ConversationPages>({ queryKey: qk.byLabel }, (old) => (old ? withCustomer(old, conv) : old));
  qc.invalidateQueries({ queryKey: qk.customer(conv.id) });
}

/**
 * Realtime is a hint, REST is the truth: events are upserted by key (duplicates are harmless) and never move
 * a message backwards (any order is fine); after a reconnect or `resync` we refetch over REST, because Redis
 * Pub/Sub does not replay what was missed.
 */
export function useRealtime(onInbound: (message: MessageDto) => void) {
  const qc = useQueryClient();
  const [status, setStatus] = useState<WsStatus>("connecting");
  const [lastEventAt, setLastEventAt] = useState<number | null>(null);
  const attempt = useRef(0);
  const inbound = useRef(onInbound);
  useEffect(() => {
    inbound.current = onInbound;
  });

  useEffect(() => replayAfterFetch(qc), [qc]);

  useEffect(() => {
    let ws: WebSocket | null = null;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let closed = false;
    // A message comes twice, pending and then stored, but is new once.
    const known = new Set<string>();
    const isNew = (m: MessageDto) => {
      if (m.direction !== "inbound" || known.has(m.messageKey)) return false;
      if (known.size >= 2000) known.clear();
      known.add(m.messageKey);
      return true;
    };

    const connect = () => {
      setStatus(attempt.current === 0 ? "connecting" : "reconnecting");
      ws = new WebSocket(
        `${wsUrl()}?channels=${encodeURIComponent(workPages().join(","))}`,
      );
      ws.onopen = () => {
        // Every time, the first too: what was published before the socket was open (while down, between two
        // pages, or between the first REST answers and this moment) never comes over it.
        resync(qc);
        attempt.current = 0;
        setStatus("open");
      };
      ws.onmessage = (e) => {
        const ev = JSON.parse(e.data) as RealtimeEvent;
        setLastEventAt(Date.now());
        if (ev.type === "message.persisted")
          applyMessage(qc, ev.message, ev.conversation);
        else if (ev.type === "message.pending") applyPending(qc, ev.message);
        if (ev.type === "message.persisted" || ev.type === "message.pending") {
          refreshUnreadCount(qc);
          if (isNew(ev.message)) inbound.current(ev.message);
        } else if (
          ev.type === "message.updated" &&
          ev.message.conversationId != null
        ) {
          upsertTimeline(qc, ev.message.conversationId, ev.message);
          if (touchesUndelivered(qc, ev.message)) refreshUndelivered(qc);
        } else if (ev.type === "conversation.labels") {
          noteLabels(ev.conversation);
          refreshByLabel(qc);
        } else if (ev.type === "conversation.assignment") {
          applyAssignment(qc, ev.conversation);
        } else if (ev.type === "assignment.changed") {
          qc.invalidateQueries({ queryKey: qk.assignmentMe });
          qc.invalidateQueries({ queryKey: qk.assignmentSetup });
          qc.invalidateQueries({ queryKey: qk.people });
          resync(qc);
        } else if (ev.type === "customer.updated") {
          applyCustomer(qc, ev.conversation);
        } else if (ev.type === "conversation.notes") {
          qc.invalidateQueries({ queryKey: qk.notes(ev.conversationId) });
        } else if (ev.type === "appointments.changed") {
          qc.invalidateQueries({ queryKey: qk.appointments });
        } else if (ev.type === "quick_messages.changed") {
          qc.invalidateQueries({ queryKey: qk.quickGroups });
        } else if (ev.type === "labels.changed") {
          qc.invalidateQueries({ queryKey: qk.labelGroups });
          refreshByLabel(qc);
        } else if (ev.type === "resync") resync(qc);
      };
      ws.onclose = (e) => {
        if (closed) return;
        // 4401: the server ended a signed-out session. A refused upgrade only shows as 1006, so after two
        // failures ask the API, which answers 401 (and goes to the login page) if that is the reason, or 403 for a
        // page taken away (the server closes the socket then): api reloads to pick the pages again.
        if (e.code === 4401) return toLogin();
        if (attempt.current >= 1) {
          void api.me().catch(() => {});
          void api.unreadCount().catch(() => {});
        }
        attempt.current += 1;
        setStatus("reconnecting");
        const delay = Math.min(10_000, 500 * 2 ** Math.min(attempt.current, 5));
        timer = setTimeout(connect, delay);
      };
    };
    connect();
    return () => {
      closed = true;
      clearTimeout(timer);
      ws?.close();
    };
  }, [qc]);

  return { status, lastEventAt };
}

export function resync(qc: QueryClient) {
  qc.invalidateQueries({ queryKey: qk.conversations });
  qc.invalidateQueries({ queryKey: qk.unreadCount });
  qc.invalidateQueries({ queryKey: qk.undelivered });
  qc.invalidateQueries({ queryKey: qk.labelGroups });
  qc.invalidateQueries({ queryKey: qk.quickGroups });
  qc.invalidateQueries({ queryKey: qk.byLabel });
  qc.invalidateQueries({ queryKey: ["messages"] });
  qc.invalidateQueries({ queryKey: ["shared"] });
  qc.invalidateQueries({ queryKey: ["notes"] });
  qc.invalidateQueries({ queryKey: qk.appointments });
  qc.invalidateQueries({ queryKey: ["assignment"] });
}

/** Upsert into a loaded timeline, never moving a message backwards (see upsertMessage). */
export function upsertTimeline(qc: QueryClient, conversationId: number, message: MessageDto) {
  const before = findMessage(qc.getQueryData<MessagePages>(qk.messages(conversationId)), message.messageKey);
  // Once per message: api.shared knows it from the moment it is stored.
  if (message.state !== "pending" && (!before || before.state === "pending") && sharedItems(message).length > 0) {
    qc.invalidateQueries({ queryKey: qk.shared(conversationId) });
  }
  change<MessagePages>(qc, qk.messages(conversationId), (old) => upsertMessage(old, message));
}

function applyMessage(qc: QueryClient, message: MessageDto, conversation: ConversationDto) {
  noteLabels(conversation);
  // Replace by channel + external id (server state is authoritative); this also drops the provisional entry.
  change<ConversationPages>(qc, qk.conversations, (old) => withStoredMessage(old, conversation));
  upsertTimeline(qc, conversation.id, message);
  // The server took a phone or email from it: the open customer details show it, and the other numbers.
  if (message.direction === "inbound" && mayHoldContact(message.content)) {
    qc.invalidateQueries({ queryKey: qk.customer(conversation.id) });
  }
}

/** Show the message now; its persisted event replaces it (same messageKey) after the DB commit. */
function applyPending(qc: QueryClient, message: MessageDto) {
  let conversationId: number | null = null;
  // Not made again after a fetch (see change): it counts one more unread, and the answer may count it already.
  // Its stored event follows, and that one is.
  qc.setQueryData<ConversationPages>(qk.conversations, (old) => {
    if (!old) return old;
    const next = withPendingMessage(old, message);
    conversationId = next.conversationId;
    return next.data;
  });
  // No list loaded yet: the message goes under the id the stored conversation will have once known.
  conversationId ??= provisionalId(message.channelId, message.externalConversationId);
  upsertTimeline(qc, conversationId, { ...message, conversationId });
}
