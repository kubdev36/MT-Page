import {
  ArrowDown,
  Bot,
  Check,
  CheckCheck,
  CircleAlert,
  CircleMinus,
  Clock,
  CreditCard,
  Ellipsis,
  Image as ImageIcon,
  Link,
  Mail,
  MapPin,
  MessageSquareText,
  Mic,
  Paperclip,
  Pencil,
  RefreshCw,
  Reply,
  RotateCw,
  Search,
  Send,
  SlidersHorizontal,
  Smile,
  Sparkles,
  X,
  type LucideIcon,
} from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import {
  Fragment,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { cn } from "@/lib/utils";
import {
  type ConversationDto,
  convKey,
  type DeliveryDto,
  FILE_EXTENSIONS,
  IMAGE_TYPES,
  MAX_ATTACHMENTS,
  type MessageDto,
  type QuickMessage,
  type QuotedMessage,
  stickerUrl,
} from "@/lib/api";
import { useMessages } from "@/lib/queries";
import { splitStores } from "@/lib/stores";
import { addPicked, fromServer, type PickedFile } from "@/lib/files";
import {
  draftOf,
  type Following,
  publishDrafts,
  saveDraft,
} from "@/lib/drafts";
import {
  fillQuick,
  findQuick,
  type QuickSearchBy,
  useQuickGroups,
  useQuickMessages,
} from "@/lib/quick";
import { useCan, useMe } from "@/lib/me";
import {
  confirmSent,
  dismissReply,
  retryReply,
  sendReply,
} from "@/lib/replies";
import { Avatar } from "./Avatar";
import { StaffAvatar } from "./StaffAvatar";
import { usePeople } from "@/lib/assignment";
import { LabelBar } from "./LabelBar";
import { LinkedText } from "./LinkedText";
import { MessageFiles } from "./MessageFiles";
import { MessageImages, MessageSticker } from "./MessageImages";
import { MessageLink } from "./MessageLink";
import { MessageLocation, MessageStore } from "./MessageLocation";
import {
  canQuote,
  findQuoted,
  MessageQuote,
  QuotedText,
  quoteOf,
} from "./MessageQuote";
import { MessageVideo } from "./MessageVideo";
import { PickedFiles } from "./PickedFiles";
import { QuickPicker } from "./QuickPicker";
import { MessageUnsupported } from "./MessageUnsupported";
import { MessageVoice } from "./MessageVoice";
import { StickerPicker } from "./StickerPicker";
import { StorePicker } from "./StorePicker";
import {
  channelLabel,
  clockTime,
  dayLabel,
  relativeTime,
  shortDateTime,
} from "@/lib/format";

/** Same limit as the API (domain::MAX_REPLY_CHARS). */
const MAX_REPLY_CHARS = 2000;
const GROUP_GAP_MS = 5 * 60_000;

/**
 * Keyed by conversation: switching starts again at the end, with the draft left there.
 * `goTo`: a message to show, e.g. a search result. A new object = go there again.
 */
export function ChatPanel({
  conversation,
  goTo,
}: {
  conversation: ConversationDto;
  goTo: { messageKey: string } | null;
}) {
  const { q, messages } = useMessages(conversation.id);
  const canReply = useCan("conversation.reply");
  const canLabel = useCan("conversation.labels");

  const [bottom, setBottom] = useState<HTMLDivElement | null>(null);
  const newestKey = messages.at(-1)?.messageKey;
  const newestReplyKey = messages.findLast(
    (m) => m.direction === "outbound",
  )?.messageKey;
  const lastSeenKey = messages.findLast((m) => m.delivery?.seenAt)?.messageKey;
  const atEnd = useRef(true);
  // The first message that came while the agent was reading older ones: they stay there, and a button tells.
  const [missedFrom, setMissedFrom] = useState<string | null>(null);
  const sentHere = messages.at(-1)?.delivery?.version === -1;
  useEffect(() => {
    if (atEnd.current || sentHere) {
      atEnd.current = true;
      // Braces matter: newer browsers return a Promise from scrollIntoView, and an effect must not return one.
      bottom?.scrollIntoView({ block: "end" });
    } else if (newestKey) setMissedFrom((first) => first ?? newestKey);
    // Only a new message moves the view: not `sentHere`, which changes once the reply is stored.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [bottom, newestKey]);
  const missed =
    missedFrom === null
      ? 0
      : messages.length -
        messages.findIndex((m) => m.messageKey === missedFrom);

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

  const [quoting, setQuoting] = useState<MessageDto | null>(
    () => draftOf(convKey(conversation)).quoting,
  );
  const stopQuoting = useCallback(() => setQuoting(null), []);

  // Going to a quoted message: loads older pages until it is there.
  const [target, setTarget] = useState<string | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  const {
    isPending,
    hasNextPage,
    isFetchingNextPage,
    isFetchNextPageError,
    fetchNextPage,
  } = q;
  useEffect(() => {
    if (goTo) setTarget(goTo.messageKey);
  }, [goTo]);
  useEffect(() => {
    if (!target || isPending) return;
    const element = document.getElementById(target);
    if (element) {
      atEnd.current = false;
      // At once into a conversation just opened: a long way to glide, and its first scroll events are still to come.
      element.scrollIntoView({
        block: "center",
        behavior: target === goTo?.messageKey ? "instant" : "smooth",
      });
      setFlash(target);
      setTarget(null);
    } else if (!hasNextPage || isFetchNextPageError) setTarget(null);
    else if (!isFetchingNextPage) void fetchNextPage();
  }, [
    target,
    goTo,
    messages,
    isPending,
    hasNextPage,
    isFetchingNextPage,
    isFetchNextPageError,
    fetchNextPage,
  ]);
  useEffect(() => {
    if (!flash) return;
    const timer = setTimeout(() => setFlash(null), 2000);
    return () => clearTimeout(timer);
  }, [flash]);

  return (
    <section className="flex min-w-0 flex-1 flex-col bg-[#e4dcd3]">
      <header className="flex h-14 shrink-0 items-center gap-3 border-b border-slate-300 bg-slate-100 px-3">
        <Avatar id={conversation.externalCustomerId} size={40} badge={false} />
        <div className="min-w-0 flex-1">
          <div className="flex items-center gap-2">
            <span className="truncate text-[15px] font-semibold">
              {conversation.externalCustomerId}
            </span>
            <RefreshCw className="size-3.5 text-[#3b6fcf]" />
            <Pencil className="size-3.5 text-[#3b6fcf]" />
          </div>
          <div className="truncate text-xs text-slate-500">
            {channelLabel(conversation.channelId)}
          </div>
          <div className="mt-0.5 flex gap-2 text-[#3b6fcf]">
            <Link className="size-3" />
          </div>
        </div>
        <div className="flex items-center gap-1 text-[#3b6fcf]">
          {[Search, RotateCw, CircleMinus, Sparkles, Mail, Reply, Ellipsis].map(
            (Icon, i) => (
              <button
                key={i}
                disabled
                title="Ngoài phạm vi POC"
                className="rounded p-2 hover:bg-blue-50"
              >
                <Icon className="size-5" />
              </button>
            ),
          )}
        </div>
      </header>

      <div className="relative flex min-h-0 flex-1 flex-col">
        <div
          ref={box}
          onScroll={(e) => {
            const box = e.currentTarget;
            // A growing image also fires scroll events, away from the end: only moving up means the agent left it.
            if (box.scrollHeight - box.scrollTop - box.clientHeight < 80) {
              atEnd.current = true;
              setMissedFrom(null);
            } else if (box.scrollTop < lastTop.current) atEnd.current = false;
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
            {q.isLoading && (
              <p className="py-8 text-center text-xs text-slate-500">
                Đang tải tin nhắn…
              </p>
            )}
            {q.error && (
              <p className="py-8 text-center text-xs text-red-600">
                Lỗi: {(q.error as Error).message}
              </p>
            )}

            {messages.map((m, i) => {
              const prev = messages[i - 1];
              const next = messages[i + 1];
              const newDay =
                !prev ||
                new Date(prev.sentAt).toDateString() !==
                  new Date(m.sentAt).toDateString();
              const firstOfGroup = newDay || !sameGroup(prev, m);
              const lastOfGroup = !next || !sameGroup(m, next);
              return (
                <Fragment key={m.messageKey}>
                  {newDay && (
                    <div className="my-3 flex justify-center">
                      <span className="rounded-full bg-slate-400/60 px-3 py-0.5 text-[11px] text-white">
                        {dayLabel(m.sentAt)}
                      </span>
                    </div>
                  )}
                  <Bubble
                    message={m}
                    conversation={conversation}
                    first={firstOfGroup}
                    last={lastOfGroup}
                    showDelivery={
                      m.messageKey === newestReplyKey ||
                      m.messageKey === lastSeenKey
                    }
                    quoted={m.quote && findQuoted(m.quote, messages)}
                    flash={m.messageKey === flash}
                    onQuote={() => setQuoting(m)}
                    onOpenQuoted={setTarget}
                  />
                </Fragment>
              );
            })}
            <div ref={setBottom} />
          </div>
        </div>
        {missed > 0 && (
          <button
            onClick={() =>
              bottom?.scrollIntoView({ block: "end", behavior: "smooth" })
            }
            className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1.5 rounded-full bg-[#0068ff] px-4 py-2 text-sm font-medium text-white shadow-lg hover:bg-[#0057d6]"
          >
            <ArrowDown className="size-4" />
            {missed > 1 ? `Có ${missed} tin mới` : "Có tin mới"}
          </button>
        )}
      </div>

      {canLabel && <LabelBar conversation={conversation} />}

      {canReply ? (
        <Composer
          conversation={conversation}
          quoting={quoting}
          onQuoteDone={stopQuoting}
        />
      ) : (
        <p className="border-t border-slate-200 bg-slate-50 px-4 py-3 text-center text-sm text-zinc-500">
          Nhóm quyền của bạn chỉ được xem hội thoại, không trả lời được.
        </p>
      )}
    </section>
  );
}

function sameGroup(a: MessageDto, b: MessageDto) {
  return (
    a.direction === b.direction &&
    a.staffId === b.staffId &&
    Math.abs(new Date(b.sentAt).getTime() - new Date(a.sentAt).getTime()) <
      GROUP_GAP_MS
  );
}

function Bubble({
  message: m,
  conversation,
  first,
  last,
  showDelivery,
  quoted,
  flash,
  onQuote,
  onOpenQuoted,
}: {
  message: MessageDto;
  conversation: ConversationDto;
  first: boolean;
  last: boolean;
  showDelivery: boolean;
  quoted?: QuotedMessage;
  /** Just reached from a message that quotes it. */
  flash: boolean;
  onQuote: () => void;
  onOpenQuoted: (messageKey: string) => void;
}) {
  const qc = useQueryClient();
  const people = usePeople();
  const inbound = m.direction === "inbound";
  const delivery = m.delivery;
  const failed = delivery?.status === "failed";
  const images = m.attachments?.filter((a) => a.type === "image") ?? [];
  const files = m.attachments?.filter((a) => a.type === "file") ?? [];
  const stickers = m.attachments?.filter((a) => a.type === "sticker") ?? [];
  const locations = m.attachments?.filter((a) => a.type === "location") ?? [];
  const videos = m.attachments?.filter((a) => a.type === "video") ?? [];
  const voices = m.attachments?.filter((a) => a.type === "audio") ?? [];
  const links = m.attachments?.filter((a) => a.type === "link") ?? [];
  const unsupported =
    m.attachments?.filter((a) => a.type === "unsupported") ?? [];
  const hasImages = images.length > 0;
  // The card says it already.
  const onlyTheLink = links.some((a) => a.link?.url === m.content.trim());
  const { text, found: stores } = splitStores(onlyTheLink ? "" : m.content);
  const info = delivery
    ? `gửi: ${delivery.status} · lần thử ${delivery.attempts}${delivery.error ? ` · ${delivery.error}` : ""}`
    : m.state;
  const avatar = (
    <div className="w-8 shrink-0">
      {last &&
        (inbound ? (
          <Avatar id={conversation.externalCustomerId} size={32} badge={false} />
        ) : (
          // Same picture as in the conversation list: who sent it.
          <StaffAvatar
            person={m.staffId != null ? people.byId.get(m.staffId) : undefined}
            id={m.staffId}
            size={32}
            hint="Người gửi"
          />
        ))}
    </div>
  );
  return (
    <div
      id={m.messageKey}
      className={cn(
        "group rounded-lg transition-colors duration-500",
        first ? "mt-3" : "mt-1.5",
        flash && "bg-[#0068ff]/15",
      )}
    >
      <div
        className={cn(
          "flex items-end gap-2",
          inbound ? "justify-start" : "justify-end",
        )}
      >
        {inbound ? avatar : <MessageMeta message={m} onQuote={onQuote} />}
        <div
          title={`${clockTime(m.sentAt)} · ${info} · trace ${m.traceId}`}
          className={cn(
            "flex max-w-[65%] shrink-0 flex-col gap-1",
            inbound ? "items-start" : "items-end",
            failed && "opacity-70",
          )}
        >
          {(hasImages || text || m.quote) && (
            <div
              className={cn(
                "max-w-full overflow-hidden rounded-lg text-[15px] leading-[1.45] shadow-sm",
                !hasImages && "px-3 py-2",
                // As wide as the image: a long caption wraps under it.
                hasImages && text && "w-min min-w-48",
                "border text-zinc-900",
                // Same colours as the file cards.
                inbound
                  ? "border-slate-200 bg-white"
                  : "border-[#c5dcfb] bg-[#e5efff]",
              )}
            >
              {m.quote && (
                <MessageQuote
                  quoted={quoted}
                  conversation={conversation}
                  onOpen={onOpenQuoted}
                  className={hasImages ? "m-2" : text ? "mb-1.5" : undefined}
                />
              )}
              {hasImages && <MessageImages attachments={images} />}
              {text && (
                <p
                  className={cn(
                    "whitespace-pre-wrap break-words",
                    hasImages && "px-3 py-2",
                  )}
                >
                  <LinkedText text={text} />
                </p>
              )}
            </div>
          )}
          {stickers.map((a) => (
            <MessageSticker
              key={a.id}
              attachment={inbound ? a : { ...a, localUrl: stickerUrl(a.id) }}
            />
          ))}
          {stores.map((s) => (
            <MessageStore key={s.map} store={s} sentAt={m.sentAt} />
          ))}
          {locations.map(
            (a) =>
              a.coordinates && (
                <MessageLocation
                  key={a.id}
                  at={a.coordinates}
                  sentAt={m.sentAt}
                />
              ),
          )}
          {videos.map((a) => (
            <MessageVideo key={a.id} attachment={a} sentAt={m.sentAt} />
          ))}
          {voices.map((a) => (
            <MessageVoice key={a.id} attachment={a} sentAt={m.sentAt} />
          ))}
          {links.map(
            (a) =>
              a.link && (
                <MessageLink
                  key={a.id}
                  attachment={a}
                  link={a.link}
                  sentAt={m.sentAt}
                />
              ),
          )}
          {unsupported.map((a) => (
            <MessageUnsupported key={a.id} sentAt={m.sentAt} />
          ))}
          {files.length > 0 && (
            <MessageFiles files={files} inbound={inbound} sentAt={m.sentAt} />
          )}
        </div>
        {inbound ? <MessageMeta message={m} onQuote={onQuote} /> : avatar}
      </div>
      {delivery?.status === "unknown" ? (
        <div
          title={delivery.error ?? undefined}
          className="mt-1 mr-10 flex items-center justify-end gap-2 text-xs text-amber-700"
        >
          <span className="flex items-center gap-1">
            <CircleAlert className="size-3" />
            Chưa rõ đã gửi
          </span>
          <button
            onClick={() => retryReply(qc, conversation, m)}
            className="font-medium hover:underline"
          >
            Gửi lại
          </button>
          <button
            onClick={() => confirmSent(qc, conversation, m)}
            className="font-medium hover:underline"
          >
            Đánh dấu đã gửi
          </button>
          <DismissButton
            message={m}
            onClick={() => dismissReply(qc, conversation, m)}
          />
        </div>
      ) : failed ? (
        <div
          title={delivery?.error ?? undefined}
          className="mt-1 mr-10 flex items-center justify-end gap-2 text-xs text-red-600"
        >
          <span className="flex items-center gap-1">
            <CircleAlert className="size-3" />
            Gửi lỗi
          </span>
          <button
            onClick={() => retryReply(qc, conversation, m)}
            className="font-medium hover:underline"
          >
            Thử lại
          </button>
          <DismissButton
            message={m}
            onClick={() => dismissReply(qc, conversation, m)}
          />
        </div>
      ) : (
        showDelivery && delivery && <DeliveryLine delivery={delivery} />
      )}
    </div>
  );
}

/** The conversation is marked in the list until the reply is sent or the agent says it needs nothing more. */
function DismissButton({
  message: m,
  onClick,
}: {
  message: MessageDto;
  onClick: () => void;
}) {
  if (m.delivery?.dismissed)
    return <span className="text-slate-500">Đã bỏ qua</span>;
  return (
    <button
      onClick={onClick}
      title={
        m.id == null ? "Xóa tin này, không gửi nữa" : "Không nhắc tin này nữa"
      }
      className="text-slate-600 hover:underline"
    >
      Bỏ qua
    </button>
  );
}

/** Beside the bubble, on hover. Its place is always reserved, so nothing moves. */
function MessageMeta({
  message: m,
  onQuote,
}: {
  message: MessageDto;
  onQuote: () => void;
}) {
  const inbound = m.direction === "inbound";
  return (
    <div
      className={cn(
        "flex min-w-0 items-center gap-2 self-center text-slate-600 opacity-0 transition-opacity group-hover:opacity-100",
        inbound && "flex-row-reverse",
      )}
    >
      <div className="min-w-0 text-[11px] leading-4">
        {!inbound && (
          <div className="truncate text-xs font-medium">Nhân viên</div>
        )}
        <div className="flex items-center gap-1">
          {/* Wraps between the two beside a wide bubble. */}
          <span>
            {relativeTime(m.sentAt)} -{" "}
            <span className="whitespace-nowrap">{shortDateTime(m.sentAt)}</span>
          </span>
          {/* Only once the message is in the database. */}
          {inbound && m.state !== "pending" && (
            <Check className="size-3 shrink-0" aria-label="Đã lưu" />
          )}
        </div>
      </div>
      <button
        onClick={onQuote}
        disabled={!canQuote(m)}
        title={
          canQuote(m) ? "Trả lời tin này" : "Chỉ trả lời được tin đã gửi xong"
        }
        className="shrink-0 rounded p-1 enabled:hover:bg-white enabled:hover:text-[#0068ff] disabled:opacity-40"
      >
        <Reply className="size-4" />
      </button>
    </div>
  );
}

/** Under the newest reply, and under the last one the customer has seen. */
function DeliveryLine({ delivery: d }: { delivery: DeliveryDto }) {
  const [Icon, text] =
    d.status !== "sent"
      ? [Clock, "Đang gửi…"]
      : d.seenAt
        ? [CheckCheck, `Đã xem ${clockTime(d.seenAt)}`]
        : d.receivedAt
          ? [CheckCheck, `Đã nhận ${clockTime(d.receivedAt)}`]
          : [Check, `Đã gửi ${clockTime(d.deliveredAt)}`];
  return (
    <div
      title={
        d.status === "sent" && !d.seenAt
          ? "Zalo chỉ báo khi khách nhận hoặc xem trên điện thoại. Khách có thể đã xem trên máy tính."
          : undefined
      }
      className={cn(
        "mt-1 mr-10 flex items-center justify-end gap-1 text-xs",
        d.seenAt ? "text-[#0068ff]" : "text-slate-600",
      )}
    >
      <Icon className="size-3.5" />
      {text}
    </div>
  );
}

/** Enter sends, Shift+Enter adds a line; Enter is ignored while an IME is composing Vietnamese. */
function Composer({
  conversation,
  quoting,
  onQuoteDone,
}: {
  conversation: ConversationDto;
  quoting: MessageDto | null;
  onQuoteDone: () => void;
}) {
  const qc = useQueryClient();
  const key = convKey(conversation);
  const [text, setText] = useState(() => draftOf(key).text);
  const [picked, setPicked] = useState<PickedFile[]>(() => draftOf(key).picked);
  const [following, setFollowing] = useState<Following[]>(
    () => draftOf(key).following,
  );
  // "Ưu tiên gửi" of the quick message put in: the text alone first, then the pictures and files.
  const [textFirst, setTextFirst] = useState(() => draftOf(key).textFirst);
  useEffect(
    () => saveDraft(key, { text, picked, following, quoting, textFirst }),
    [key, text, picked, following, quoting, textFirst],
  );
  // The child message being changed for this send only: the quick message itself stays as it is.
  const [editing, setEditing] = useState<{ key: string; index: number } | null>(
    null,
  );
  const editIndex = editing?.key === key ? editing.index : null;
  const changeFollowing = (index: number, change: Partial<Following>) =>
    setFollowing(
      following.map((f, k) => (k === index ? { ...f, ...change } : f)),
    );
  // Done: a child left with no text and no file is not sent at all.
  const doneEditing = (next: number | null = null) => {
    const f = editIndex !== null ? following[editIndex] : undefined;
    const dropped =
      f !== undefined && !f.content.trim() && f.files.length === 0;
    if (dropped) setFollowing(following.filter((_, k) => k !== editIndex));
    setEditing(
      next === null
        ? null
        : { key, index: dropped && editIndex! < next ? next - 1 : next },
    );
  };
  useEffect(() => publishDrafts, []);
  const [notice, setNotice] = useState<string | null>(null);
  const [panel, setPanel] = useState<"stickers" | "stores" | "quick" | null>(
    null,
  );
  const closePanel = useCallback(() => setPanel(null), []);
  const input = useRef<HTMLTextAreaElement>(null);
  const imageInput = useRef<HTMLInputElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  // Not committed yet: no DB id to reply to.
  const provisional = conversation.id < 0;
  const empty = !text.trim() && picked.length === 0 && following.length === 0;

  // "/" then a shortcut, at the start or after a space, just before the caret.
  const [quickPage, setQuickPage] = useState(conversation.channelId);
  const [searchBy, setSearchBy] = useState<QuickSearchBy>("all");
  const [category, setCategory] = useState<string | null>(null);
  const {
    messages: quickMessages,
    numbers: quickNumbers,
    autoNumbers,
  } = useQuickMessages(quickPage);
  const me = useMe();
  // Vpage: with the numbers turned off, those without a shortcut are not found by typing.
  const typable = useMemo(
    () =>
      autoNumbers ? quickMessages : quickMessages.filter((m) => m.shortcut),
    [autoNumbers, quickMessages],
  );
  const { groups: quickGroups } = useQuickGroups();
  const quickPages = [
    ...new Set(quickGroups.flatMap((g) => g.channels)),
  ].sort();
  const categories = [
    ...new Set(quickMessages.flatMap((m) => (m.category ? [m.category] : []))),
  ];
  const [caret, setCaret] = useState(0);
  const [dismissed, setDismissed] = useState<number | null>(null);
  const [search, setSearch] = useState("");
  const [active, setActive] = useState(0);
  const slash = useMemo(() => {
    const m = /(^|\s)\/([^\s/]{0,20})$/.exec(text.slice(0, caret));
    return m ? { start: m.index + m[1].length, query: m[2] } : null;
  }, [text, caret]);
  // The "/shortcut" a pick replaces: also when the agent went on in the search box.
  const token = slash !== null && slash.start !== dismissed ? slash : null;
  const typed = token !== null && panel === null && quickMessages.length > 0;
  const found = useMemo(
    () =>
      typed
        ? findQuick(typable, token.query, searchBy, category, quickNumbers)
        : panel === "quick"
          ? findQuick(quickMessages, search, searchBy, category, quickNumbers)
          : [],
    [
      typed,
      token,
      panel,
      search,
      searchBy,
      category,
      quickMessages,
      typable,
      quickNumbers,
    ],
  );
  // A "/" in the middle of a text that matches nothing must not cover the chat.
  const showTyped = typed && found.length > 0;
  useEffect(
    () => setActive(0),
    [token?.query, search, panel, searchBy, category, quickPage],
  );
  const closeQuick = useCallback(() => {
    setPanel((p) => (p === "quick" ? null : p));
    setDismissed(slash?.start ?? null);
  }, [slash?.start]);

  useEffect(() => {
    const focus = (e: KeyboardEvent) => {
      if (e.key !== "F6") return;
      e.preventDefault(); // the browser would go to its address bar
      input.current?.focus();
    };
    window.addEventListener("keydown", focus);
    return () => window.removeEventListener("keydown", focus);
  }, []);

  useEffect(() => {
    if (quoting) input.current?.focus();
  }, [quoting]);

  const addFiles = (files: File[]) => {
    const added = addPicked(picked, files);
    setPicked(added.picked);
    setNotice(added.notice);
  };
  const send = () => {
    if (empty || provisional) return;
    if (quoting && !text.trim() && picked.length + following.length > 0) {
      setNotice(
        "Zalo chỉ cho trích dẫn kèm tin chữ. Hãy nhập nội dung, hoặc bỏ trích dẫn.",
      );
      return;
    }
    setText("");
    setPicked([]);
    setFollowing([]);
    setEditing(null);
    setTextFirst(false);
    setNotice(null);
    const content = text.trim();
    const reply = (
      content: string,
      files: PickedFile[],
      textFirst: boolean,
    ) => {
      if (textFirst && content && files.length > 0) {
        void sendReply(qc, conversation, { content });
        void sendReply(qc, conversation, { files });
      } else if (content || files.length > 0)
        void sendReply(qc, conversation, { content, files });
    };
    if (quoting) {
      // A quote takes a text only, so the pictures and files follow as a message of their own.
      void sendReply(qc, conversation, { content, quote: quoteOf(quoting) });
      if (picked.length > 0)
        void sendReply(qc, conversation, { files: picked });
      onQuoteDone();
    } else reply(content, picked, textFirst);
    // In order: the replies of a conversation are sent one after another.
    for (const f of following) reply(f.content, f.files, f.textFirst);
  };
  // Into the input, in place of the "/shortcut" typed or where the caret is: the agent can change it before sending.
  const insertQuick = (m: QuickMessage) => {
    const fill = (s: string) =>
      fillQuick(s, {
        staff: me?.displayName ?? "Nhân viên",
        customer: conversation.externalCustomerId,
      });
    const content = fill(m.content);
    const from = token
      ? token.start
      : (input.current?.selectionStart ?? text.length);
    const to = token ? caret : (input.current?.selectionEnd ?? text.length);
    const next = text.slice(0, from) + content + text.slice(to);
    if (next.length > MAX_REPLY_CHARS) {
      setNotice(
        `Tin dài quá ${MAX_REPLY_CHARS} ký tự, chưa chèn được "${m.title}".`,
      );
      return;
    }
    const files = fromServer(m.attachments, true);
    const room = MAX_ATTACHMENTS - picked.length;
    setText(next);
    setPicked([...picked, ...files.slice(0, room)]);
    setFollowing([
      ...following,
      ...m.children.map((c) => ({
        content: fill(c.content),
        files: fromServer(c.attachments, true),
        textFirst: m.textFirst,
      })),
    ]);
    if (files.length > 0) setTextFirst(m.textFirst);
    setNotice(
      files.length > room
        ? `Mỗi lần được tối đa ${MAX_ATTACHMENTS} ảnh và file: ${files.length - room} ảnh, file của "${m.title}" chưa được thêm.`
        : null,
    );
    setPanel(null);
    setSearch("");
    const at = from + content.length;
    setCaret(at);
    requestAnimationFrame(() => {
      input.current?.focus();
      input.current?.setSelectionRange(at, at);
    });
  };
  // Goes out at once and alone; a text being typed stays.
  const sendSticker = (stickerId: string) => {
    closePanel();
    void sendReply(qc, conversation, { stickerId });
    input.current?.focus();
  };
  // Only put into the input: the agent can read and change it before sending.
  const insertStore = (store: string) => {
    closePanel();
    const joined = text.trim() ? `${text.trimEnd()}\n${store}` : store;
    if (joined.length > MAX_REPLY_CHARS)
      setNotice(
        `Tin dài quá ${MAX_REPLY_CHARS} ký tự, chưa chèn được địa chỉ.`,
      );
    else setText(joined);
    input.current?.focus();
  };

  return (
    <div className="relative shrink-0 bg-white">
      {panel === "stickers" && (
        <StickerPicker onPick={sendSticker} onClose={closePanel} />
      )}
      {panel === "stores" && (
        <StorePicker onPick={insertStore} onClose={closePanel} />
      )}
      {(showTyped || panel === "quick") && (
        <QuickPicker
          found={found}
          total={quickMessages.length}
          numbers={quickNumbers}
          active={active}
          onActive={setActive}
          query={panel === "quick" ? search : (token?.query ?? "")}
          onQuery={(q) => {
            setSearch(q);
            setPanel("quick");
          }}
          by={searchBy}
          onBy={setSearchBy}
          categories={categories}
          category={category}
          onCategory={setCategory}
          pages={quickPages}
          page={quickPage}
          onPage={(p) => {
            setQuickPage(p);
            setCategory(null);
          }}
          onPick={insertQuick}
          onClose={closeQuick}
        />
      )}
      {quoting && (
        <div className="mx-3 mt-2.5 flex items-center gap-2 rounded-r border-l-[3px] border-[#0068ff] bg-slate-100 py-1.5 pr-2 pl-2.5">
          <Reply className="size-4 shrink-0 text-[#0068ff]" />
          <div className="min-w-0 flex-1">
            <QuotedText
              quoted={quoteOf(quoting).message!}
              conversation={conversation}
            />
          </div>
          <button
            onClick={onQuoteDone}
            title="Bỏ trích dẫn (Esc)"
            className="shrink-0 rounded p-1 text-slate-500 hover:bg-slate-200"
          >
            <X className="size-4" />
          </button>
        </div>
      )}
      {picked.length > 0 && (
        <div className="px-3 pt-3">
          <PickedFiles picked={picked} onChange={setPicked} />
          {textFirst && (
            <p className="mt-1.5 flex items-center gap-1.5 text-xs text-slate-500">
              Gửi chữ trước, ảnh và file sau
              <button
                onClick={() => setTextFirst(false)}
                title="Gửi ảnh trước, chữ đi kèm ảnh"
                className="rounded p-0.5 hover:bg-slate-200"
              >
                <X className="size-3" />
              </button>
            </p>
          )}
        </div>
      )}
      {following.length > 0 && (
        <div className="space-y-1 px-3 pt-2.5 text-xs">
          <p className="text-slate-500">Gửi ngay sau tin này:</p>
          {following.map((f, i) =>
            i === editIndex ? (
              <div
                key={i}
                className="space-y-2 rounded border border-slate-300 bg-white p-2"
              >
                <textarea
                  autoFocus
                  value={f.content}
                  maxLength={MAX_REPLY_CHARS}
                  rows={3}
                  onChange={(e) =>
                    changeFollowing(i, { content: e.target.value })
                  }
                  onKeyDown={(e) => {
                    if (e.key === "Escape") doneEditing();
                  }}
                  placeholder="Nội dung tin nhắn con"
                  className="w-full resize-y rounded border border-slate-200 px-2 py-1.5 text-sm outline-none focus:border-[#0068ff]"
                />
                {f.files.length > 0 && (
                  <PickedFiles
                    picked={f.files}
                    onChange={(files) => changeFollowing(i, { files })}
                  />
                )}
                <div className="flex items-center gap-2">
                  <span className="flex-1 text-slate-500">
                    Chỉ đổi cho lần gửi này, tin nhắn nhanh vẫn giữ nguyên.
                  </span>
                  <button
                    onClick={() => doneEditing()}
                    className="rounded bg-[#0068ff] px-3 py-1 font-medium text-white hover:bg-[#0058d6]"
                  >
                    Xong
                  </button>
                </div>
              </div>
            ) : (
              <div
                key={i}
                className="flex items-center gap-2 rounded bg-slate-100 py-1 pr-1 pl-2.5"
              >
                <MessageSquareText className="size-3.5 shrink-0 text-slate-500" />
                <span className="min-w-0 flex-1 truncate" title={f.content}>
                  {f.content || "(không có chữ)"}
                </span>
                {f.files.length > 0 && (
                  <span className="shrink-0 text-slate-500">
                    {f.files.length} ảnh, file
                  </span>
                )}
                <button
                  onClick={() => doneEditing(i)}
                  title="Sửa tin này (chỉ cho lần gửi này)"
                  className="shrink-0 rounded p-0.5 text-slate-500 hover:bg-slate-200"
                >
                  <Pencil className="size-3.5" />
                </button>
                <button
                  onClick={() => {
                    setEditing(null);
                    setFollowing(following.filter((_, k) => k !== i));
                  }}
                  title="Bỏ tin này"
                  className="shrink-0 rounded p-0.5 text-slate-500 hover:bg-slate-200"
                >
                  <X className="size-3.5" />
                </button>
              </div>
            ),
          )}
        </div>
      )}
      {notice && <p className="px-3 pt-2 text-xs text-red-600">{notice}</p>}
      <div className="flex">
        <div className="flex min-w-0 flex-1 gap-3 px-3 py-2.5">
          <span className="flex size-8 shrink-0 flex-col items-center justify-center rounded-full border-2 border-[#0068ff] leading-none font-bold text-[#0068ff]">
            <span className="text-[10px]">OA</span>
            <span className="text-[7px]">Zalo</span>
          </span>
          <textarea
            ref={input}
            value={text}
            onChange={(e) => {
              setText(e.target.value);
              setCaret(e.target.selectionStart);
            }}
            onSelect={(e) => setCaret(e.currentTarget.selectionStart)}
            onPaste={(e) => {
              const files = [...e.clipboardData.files];
              if (files.length === 0) return;
              e.preventDefault();
              addFiles(files);
            }}
            onKeyDown={(e) => {
              if (showTyped && !e.nativeEvent.isComposing) {
                if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                  e.preventDefault();
                  setActive(
                    (active + (e.key === "ArrowDown" ? 1 : found.length - 1)) %
                      found.length,
                  );
                  return;
                }
                if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
                  e.preventDefault();
                  insertQuick(found[Math.min(active, found.length - 1)]);
                  return;
                }
                if (e.key === "Escape") return; // the picker closes, the quote stays
              }
              if (
                e.key === "Enter" &&
                !e.shiftKey &&
                !e.nativeEvent.isComposing
              ) {
                e.preventDefault();
                send();
              } else if (e.key === "Escape" && !e.nativeEvent.isComposing)
                onQuoteDone();
            }}
            rows={3}
            maxLength={MAX_REPLY_CHARS}
            disabled={provisional}
            placeholder={
              provisional
                ? "Đang tạo hội thoại…"
                : `Trả lời từ Minh Tuấn Mobile (${conversation.channelId})\n[F6] Nhấn Enter để gửi, Shift + Enter để xuống dòng`
            }
            className="max-h-40 min-h-15 flex-1 resize-none text-sm leading-5 outline-none placeholder:text-slate-500 disabled:bg-white"
          />
        </div>
        <button
          onClick={send}
          disabled={provisional || empty}
          title="Gửi"
          className="flex w-12 shrink-0 items-center justify-center bg-slate-100 text-[#0068ff] hover:bg-slate-200 disabled:text-slate-400 disabled:hover:bg-slate-100"
        >
          <Send className="size-5" />
        </button>
      </div>

      <div className="flex h-12 items-center justify-between bg-slate-100 px-3 text-slate-800">
        <SlidersHorizontal className="size-5 text-slate-500" />
        <div className="flex items-center gap-6">
          <button
            data-panel-toggle
            onClick={() => setPanel(panel === "quick" ? null : "quick")}
            disabled={provisional}
            title="Tin nhắn nhanh (hoặc gõ / trong ô nhập)"
            className={cn(TOOL, panel === "quick" && "text-[#0068ff]")}
          >
            <MessageSquareText className="size-5" />
          </button>
          <button
            onClick={() => imageInput.current?.click()}
            disabled={provisional}
            title="Gửi ảnh (hoặc dán ảnh vào ô nhập)"
            className={TOOL}
          >
            <ImageIcon className="size-5" />
          </button>
          <button
            onClick={() => fileInput.current?.click()}
            disabled={provisional}
            title="Gửi file PDF, DOC, DOCX, CSV (tối đa 5 MB)"
            className={TOOL}
          >
            <Paperclip className="size-5" />
          </button>
          <button
            data-panel-toggle
            onClick={() => setPanel(panel === "stickers" ? null : "stickers")}
            disabled={provisional}
            title="Gửi sticker"
            className={cn(TOOL, panel === "stickers" && "text-[#0068ff]")}
          >
            <Smile className="size-5" />
          </button>
          <OutOfScope icon={Bot} title="Trả lời tự động" />
          <OutOfScope icon={CreditCard} title="Thanh toán" />
          <button
            data-panel-toggle
            onClick={() => setPanel(panel === "stores" ? null : "stores")}
            disabled={provisional}
            title="Gửi địa chỉ cửa hàng"
            className={cn(TOOL, panel === "stores" && "text-[#0068ff]")}
          >
            <MapPin className="size-5" />
          </button>
          <OutOfScope icon={Mic} title="Ghi âm" />
        </div>
        {[
          { ref: imageInput, accept: IMAGE_TYPES },
          { ref: fileInput, accept: FILE_EXTENSIONS },
        ].map(({ ref, accept }, i) => (
          <input
            key={i}
            ref={ref}
            type="file"
            accept={accept.join(",")}
            multiple
            hidden
            onChange={(e) => {
              addFiles([...(e.target.files ?? [])]);
              e.target.value = ""; // picking the same file again must fire onChange
            }}
          />
        ))}
      </div>
    </div>
  );
}

const TOOL = "transition hover:text-[#0068ff] disabled:text-slate-300";

function OutOfScope({
  icon: Icon,
  title,
}: {
  icon: LucideIcon;
  title: string;
}) {
  return (
    <button
      disabled
      title={`${title}: ngoài phạm vi POC`}
      className="cursor-not-allowed"
    >
      <Icon className="size-5" />
    </button>
  );
}
