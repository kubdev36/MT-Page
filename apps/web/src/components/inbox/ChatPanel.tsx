import { ArrowDown } from "lucide-react";
import { Fragment, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { type ConversationDto, convKey, type MessageDto } from "@/lib/api";
import { explain } from "@/lib/errors";
import { deliveryMarks, findQuoted, layoutMessages, missedCount } from "@/lib/chat";
import { draftOf } from "@/lib/drafts";
import { dayLabel } from "@/lib/format";
import { useCan } from "@/lib/me";
import { useMessages } from "@/lib/queries";
import { ChatHeader } from "./ChatHeader";
import { Composer } from "./Composer";
import { LabelBar } from "./LabelBar";
import { MessageBubble } from "./MessageBubble";

/**
 * The open conversation: its messages, its labels and the reply being written.
 * Keyed by conversation: switching starts again at the end, with the draft left there.
 * `goTo`: a message to show, e.g. a search result. A new object = go there again.
 */
export function ChatPanel({ conversation, goTo }: { conversation: ConversationDto; goTo: { messageKey: string } | null }) {
  const { q, messages } = useMessages(conversation.id);
  const canReply = useCan("conversation.reply");
  const canLabel = useCan("conversation.labels");

  const [bottom, setBottom] = useState<HTMLDivElement | null>(null);
  const newestKey = messages.at(-1)?.messageKey;
  const { newestReplyKey, lastSeenKey } = deliveryMarks(messages);
  // At the end of the chat: a ref for the observers and scroll handlers, the same in state for what renders.
  const atEnd = useRef(true);
  const [away, setAway] = useState(false);
  const leaveEnd = (left: boolean) => {
    atEnd.current = !left;
    setAway(left);
  };
  // The first message that came while the agent was reading older ones: they stay there, and a button tells.
  const [missedFrom, setMissedFrom] = useState<string | null>(null);
  const sentHere = messages.at(-1)?.delivery?.version === -1;
  // A new message, told while rendering (React's "adjusting state when a prop changes"): no second paint.
  const [shownNewest, setShownNewest] = useState(newestKey);
  if (newestKey !== shownNewest) {
    setShownNewest(newestKey);
    if (away && sentHere) setAway(false); // the agent's own reply brings the view down
    else if (away && newestKey) setMissedFrom((first) => first ?? newestKey);
  }
  useEffect(() => {
    if (atEnd.current || sentHere) {
      atEnd.current = true;
      // Braces matter: newer browsers return a Promise from scrollIntoView, and an effect must not return one.
      bottom?.scrollIntoView({ block: "end" });
    }
    // Only a new message moves the view: not `sentHere`, which changes once the reply is stored.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [bottom, newestKey]);
  const missed = missedCount(messages, missedFrom);

  // Images get their height only once loaded. Stay at the end while they do, unless the agent scrolled up.
  const lastTop = useRef(0);
  const box = useRef<HTMLDivElement>(null);

  // Older messages come in above: what the agent reads stays in its place. The browser would do it by itself, but not
  // at the very top, nor when it holds on to the date above the oldest message, which moves.
  const oldestKey = messages[0]?.messageKey;
  const oldest = useRef<{ key: string; top: number } | null>(null);
  useLayoutEffect(() => {
    const view = box.current;
    const element = oldestKey && document.getElementById(oldestKey);
    if (!view || !element) return;
    const before = oldest.current;
    const same = before && document.getElementById(before.key);
    if (same && before.key !== oldestKey) {
      view.style.overflowAnchor = "none"; // or the browser may move it as well
      view.scrollTop += same.offsetTop - before.top;
      requestAnimationFrame(() => (view.style.overflowAnchor = ""));
    }
    oldest.current = { key: oldestKey, top: element.offsetTop };
  }, [oldestKey]);
  const [content, setContent] = useState<HTMLDivElement | null>(null);
  useEffect(() => {
    if (!content || !bottom) return;
    const observer = new ResizeObserver(() => {
      if (atEnd.current) bottom.scrollIntoView({ block: "end" });
    });
    observer.observe(content);
    observer.observe(content.parentElement!); // gets shorter when files are picked below
    return () => observer.disconnect();
  }, [content, bottom]);

  const [quoting, setQuoting] = useState<MessageDto | null>(() => draftOf(convKey(conversation)).quoting);
  const stopQuoting = useCallback(() => setQuoting(null), []);

  // Going to a quoted message or a search result: loads older pages until it is there. A new object = go there
  // again, even to the same message; `reached` remembers the one already done.
  const [target, setTarget] = useState<{ messageKey: string; instant: boolean } | null>(() =>
    goTo ? { messageKey: goTo.messageKey, instant: true } : null,
  );
  const openQuoted = useCallback((messageKey: string) => setTarget({ messageKey, instant: false }), []);
  const [shownGoTo, setShownGoTo] = useState(goTo);
  if (goTo !== shownGoTo) {
    setShownGoTo(goTo);
    if (goTo) setTarget({ messageKey: goTo.messageKey, instant: true });
  }
  const reached = useRef<typeof target>(null);
  const { isPending, hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = q;
  useEffect(() => {
    if (!target || reached.current === target || isPending) return;
    const element = document.getElementById(target.messageKey);
    if (element) {
      reached.current = target;
      atEnd.current = false;
      // At once into a conversation just opened: a long way to glide, and its first scroll events are still to come.
      element.scrollIntoView({ block: "center", behavior: target.instant ? "instant" : "smooth" });
      // Lit up for 2 s, then fades: on the element itself, so the bubbles do not render again.
      element.animate(
        [{ backgroundColor: "rgb(0 104 255 / 0.15)" }, { backgroundColor: "rgb(0 104 255 / 0.15)", offset: 0.8 }, { backgroundColor: "transparent" }],
        { duration: 2500 },
      );
    } else if (!hasNextPage || isFetchNextPageError) reached.current = target;
    else if (!isFetchingNextPage) void fetchNextPage();
  }, [target, messages, isPending, hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);

  return (
    <section className="flex min-w-0 flex-1 flex-col bg-[#e4dcd3]">
      <ChatHeader conversation={conversation} />

      <div className="relative flex min-h-0 flex-1 flex-col">
        <div
          ref={box}
          onScroll={(e) => {
            const box = e.currentTarget;
            // A growing image also fires scroll events, away from the end: only moving up means the agent left it.
            if (box.scrollHeight - box.scrollTop - box.clientHeight < 80) {
              leaveEnd(false);
              setMissedFrom(null);
            } else if (box.scrollTop < lastTop.current) leaveEnd(true);
            // Also when going to a message took the view away from the end.
            else setAway(!atEnd.current);
            lastTop.current = box.scrollTop;
          }}
          className="min-h-0 flex-1 overflow-y-auto px-5 py-3"
        >
          <div ref={setContent}>
            {q.hasNextPage && (
              <div className="mb-3 text-center">
                <button
                  onClick={() => q.fetchNextPage()}
                  disabled={q.isFetchingNextPage}
                  className="rounded-full bg-white px-4 py-1.5 text-xs font-medium text-[#3b6fcf] shadow-sm hover:bg-blue-50 disabled:opacity-50"
                >
                  {q.isFetchingNextPage ? "Đang tải…" : "Xem tin nhắn cũ hơn"}
                </button>
              </div>
            )}
            {q.isLoading && <p className="py-8 text-center text-xs text-slate-500">Đang tải tin nhắn…</p>}
            {q.error && (
              <div role="alert" className="flex flex-col items-center gap-2 py-8 text-center text-xs text-red-600">
                {explain(q.error, "Chưa tải được tin nhắn.")}
                <button type="button" onClick={() => q.refetch()} className="font-medium text-[#3b6fcf] hover:underline">
                  Tải lại tin nhắn
                </button>
              </div>
            )}

            {layoutMessages(messages).map(({ message: m, newDay, first, last }) => (
              <Fragment key={m.messageKey}>
                {newDay && (
                  <div className="my-3 flex justify-center">
                    <span className="rounded-full bg-slate-400/60 px-3 py-0.5 text-[11px] text-white">{dayLabel(m.sentAt)}</span>
                  </div>
                )}
                <MessageBubble
                  message={m}
                  conversation={conversation}
                  first={first}
                  last={last}
                  showDelivery={m.messageKey === newestReplyKey || m.messageKey === lastSeenKey}
                  quoted={m.quote && findQuoted(m.quote, messages)}
                  onQuote={setQuoting}
                  onOpenQuoted={openQuoted}
                />
              </Fragment>
            ))}
            <div ref={setBottom} />
          </div>
        </div>
        {missed > 0 && (
          <button
            onClick={() => bottom?.scrollIntoView({ block: "end", behavior: "smooth" })}
            className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1.5 rounded-full bg-[#0068ff] px-4 py-2 text-sm font-medium text-white shadow-lg hover:bg-[#0057d6]"
          >
            <ArrowDown className="size-4" />
            {missed > 1 ? `Có ${missed} tin mới` : "Có tin mới"}
          </button>
        )}
      </div>

      {canLabel && <LabelBar conversation={conversation} />}

      {canReply ? (
        <Composer conversation={conversation} quoting={quoting} onQuoteDone={stopQuoting} />
      ) : (
        <p className="border-t border-slate-200 bg-slate-50 px-4 py-3 text-center text-sm text-zinc-500">
          Nhóm quyền của bạn chỉ được xem hội thoại, không trả lời được.
        </p>
      )}
    </section>
  );
}
