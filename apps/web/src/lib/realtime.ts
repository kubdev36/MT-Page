"use client";

import { type QueryClient, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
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
import { HEARTBEAT_MS, reconnectDelay, silent } from "./heartbeat";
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
  withReadElsewhere,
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
  /** api.connections: Cài đặt > Danh sách pages. */
  connections: ["connections"] as const,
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

/** Read on another screen: in every list that shows it, and the counter of unread conversations. */
function applyReadElsewhere(qc: QueryClient, read: { conversationId: number; lastMessageAt: string | null }) {
  for (const queryKey of [qk.conversations, qk.byLabel]) {
    qc.setQueriesData<ConversationPages>({ queryKey }, (old) => (old ? withReadElsewhere(old, read) : old));
  }
  refreshUnreadCount(qc);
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
/**
 * When the last event came, for the realtime badge only: kept out of React state, so an event redraws what it
 * changes (through the query cache) and the badge, not the whole page that holds the socket.
 */
let lastEventAt: number | null = null;
const lastEventListeners = new Set<() => void>();
function noteEvent() {
  lastEventAt = Date.now();
  for (const l of lastEventListeners) l();
}
export const useLastEventAt = () =>
  useSyncExternalStore(
    (l) => {
      lastEventListeners.add(l);
      return () => lastEventListeners.delete(l);
    },
    () => lastEventAt,
    () => null,
  );

export function useRealtime(onInbound: (message: MessageDto) => void) {
  const qc = useQueryClient();
  const [status, setStatus] = useState<WsStatus>("connecting");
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

    // The heartbeat of the socket open now (see lib/heartbeat).
    let heartbeat: ReturnType<typeof setInterval> | undefined;
    let lastPingAt: number | null = null;
    let lastHeardAt = 0;
    let pongSeen = false;

    const connect = () => {
      setStatus(attempt.current === 0 ? "connecting" : "reconnecting");
      const socket = new WebSocket(
        `${wsUrl()}?channels=${encodeURIComponent(workPages().join(","))}`,
      );
      ws = socket;
      lastPingAt = null;
      clearInterval(heartbeat);
      heartbeat = setInterval(() => {
        if (socket.readyState !== WebSocket.OPEN) return;
        if (silent(lastPingAt, lastHeardAt, pongSeen)) {
          // The browser may take minutes to say this socket is gone: leave it and open another now.
          console.warn("realtime: socket silent, opening another");
          socket.onclose = null;
          socket.onmessage = null;
          socket.close();
          return lost(1006);
        }
        lastPingAt = Date.now();
        socket.send("ping");
      }, HEARTBEAT_MS);
      socket.onopen = () => {
        // Every time, the first too: what was published before the socket was open (while down, between two
        // pages, or between the first REST answers and this moment) never comes over it.
        resync(qc);
        attempt.current = 0;
        setStatus("open");
      };
      socket.onmessage = (e) => {
        lastHeardAt = Date.now();
        if (e.data === '{"type":"pong"}') {
          pongSeen = true;
          return;
        }
        // An event that does not read or does not apply (a shape this page does not know yet, after a deploy) must
        // not be lost without a trace, nor stop the ones after it: REST has the truth, so fetch it again.
        try {
          handle(JSON.parse(e.data) as RealtimeEvent);
        } catch (err) {
          console.warn("realtime: event not applied, fetching again", err);
          resync(qc);
        }
      };
      const handle = (ev: RealtimeEvent) => {
        noteEvent();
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
        } else if (ev.type === "conversation.read") {
          applyReadElsewhere(qc, ev);
        } else if (ev.type === "conversation.labels") {
          noteLabels(ev.conversation);
          refreshByLabel(qc);
        } else if (ev.type === "conversation.assignment") {
          applyAssignment(qc, ev.conversation);
        } else if (ev.type === "assignment.changed") {
          afterAssignmentChanged(qc);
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
      socket.onclose = (e) => lost(e.code);
    };
    /** The socket is gone (`code`: why, from the server or the browser): open another, after a while. */
    const lost = (code: number) => {
      clearInterval(heartbeat);
      if (closed) return;
      // 4401: the server ended a signed-out session. A refused upgrade only shows as 1006, so after two
      // failures ask the API, which answers 401 (and goes to the login page) if that is the reason, or 403 for a
      // page taken away (the server closes the socket then): api reloads to pick the pages again.
      if (code === 4401) return toLogin();
      if (attempt.current >= 1) {
        void api.me().catch(() => {});
        void api.unreadCount().catch(() => {});
      }
      attempt.current += 1;
      setStatus("reconnecting");
      clearTimeout(timer);
      timer = setTimeout(connect, reconnectDelay(attempt.current));
    };
    // Back on the network: no need to wait for the next try.
    const online = () => {
      if (closed || ws?.readyState === WebSocket.OPEN || ws?.readyState === WebSocket.CONNECTING) return;
      clearTimeout(timer);
      connect();
    };
    window.addEventListener("online", online);
    connect();
    return () => {
      closed = true;
      clearTimeout(timer);
      clearInterval(heartbeat);
      window.removeEventListener("online", online);
      ws?.close();
    };
  }, [qc]);

  return { status };
}

/**
 * Cài đặt > Chia hội thoại was saved: who sees which conversation may have changed, nothing else. So the lists, their
 * counters and the assignment, not every message, note and appointment (resync). Every open screen gets the event at
 * the same moment: each waits up to 2 s, so they do not all ask the API at once.
 */
let assignmentTimer: ReturnType<typeof setTimeout> | undefined;
function afterAssignmentChanged(qc: QueryClient) {
  assignmentTimer ??= setTimeout(() => {
    assignmentTimer = undefined;
    // ["messages"]: only the open conversation refetches, and finds out if it is no longer seen.
    for (const queryKey of [qk.assignmentMe, qk.assignmentSetup, qk.people, ["assignment"], qk.conversations, qk.byLabel, qk.unreadCount, qk.undelivered, ["messages"]])
      qc.invalidateQueries({ queryKey });
  }, Math.random() * 2_000);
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
