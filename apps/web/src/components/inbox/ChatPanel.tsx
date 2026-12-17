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
  Settings,
  SlidersHorizontal,
  Smile,
  Sparkles,
  Tag,
  X,
  type LucideIcon,
} from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import { Fragment, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import {
  type ConversationDto,
  convKey,
  type DeliveryDto,
  FILE_EXTENSIONS,
  IMAGE_TYPES,
  MAX_ATTACHMENTS,
  MAX_FILE_BYTES,
  MAX_IMAGE_BYTES,
  type MessageDto,
  type QuotedMessage,
  stickerUrl,
} from "@/lib/api";
import { useMessages } from "@/lib/queries";
import { splitStores } from "@/lib/stores";
import { draftOf, publishDrafts, saveDraft } from "@/lib/drafts";
import { confirmSent, dismissReply, type PickedFile, retryReply, sendReply } from "@/lib/replies";
import { Avatar } from "./Avatar";
import { FileBadge, MessageFiles } from "./MessageFiles";
import { MessageImages, MessageSticker } from "./MessageImages";
import { MessageLink } from "./MessageLink";
import { MessageLocation, MessageStore } from "./MessageLocation";
import { canQuote, findQuoted, MessageQuote, QuotedText, quoteOf } from "./MessageQuote";
import { MessageVideo } from "./MessageVideo";
import { MessageUnsupported } from "./MessageUnsupported";
import { MessageVoice } from "./MessageVoice";
import { StickerPicker } from "./StickerPicker";
import { StorePicker } from "./StorePicker";
import { channelLabel, clockTime, dayLabel, fileSize, relativeTime, shortDateTime } from "@/lib/format";

/** Same limit as the API (domain::MAX_REPLY_CHARS). */
const MAX_REPLY_CHARS = 2000;
const GROUP_GAP_MS = 5 * 60_000;

/** Display only: tagging is not part of the POC, so every tag is shown as not applied. */
const TAGS: [string, string][] = [
  ["NH ANDROID", "bg-lime-300 text-green-900"],
  ["KHÁCH PHÁ", "bg-rose-500 text-white"],
  ["HẾT HÀNG", "bg-teal-400 text-white"],
  ["NH IPHONE NEW", "bg-red-600 text-white"],
  ["NH MÁY CŨ", "bg-lime-200 text-green-900"],
  ["NH SAM SUNG", "bg-yellow-200 text-yellow-900"],
  ["NH ÂM THANH", "bg-pink-400 text-white"],
  ["NON IPHONE NEW", "bg-emerald-300 text-teal-900"],
  ["NH PHỤ KIỆN", "bg-emerald-200 text-emerald-900"],
  ["NH GIA DỤNG", "bg-lime-600 text-white"],
  ["Macbook Neo", "bg-teal-500 text-white"],
  ["NH SỬA CHỮA", "bg-pink-400 text-yellow-100"],
  ["NH ICT", "bg-rose-300 text-rose-950"],
  ["ĐÃ TẠO ĐƠN", "bg-emerald-600 text-white"],
  ["HOÀN CỌC", "bg-rose-400 text-white"],
  ["18 SR LIKE NEW", "bg-emerald-400 text-white"],
  ["MÁY CŨ KHÔNG THU", "bg-stone-500 text-white"],
  ["KHÁCH TC- ĐM", "bg-orange-400 text-white"],
  ["KHÁCH CHẤT LƯỢNG", "bg-orange-400 text-white"],
  ["KHÁCH TIỀM NĂNG", "bg-orange-500 text-white"],
  ["KHÁCH CHỐT ĐƠN", "bg-orange-400 text-white"],
  ["KHÁCH ĐẶT HẸN", "bg-orange-300 text-white"],
];

/**
 * Keyed by conversation: switching starts again at the end, with the draft left there.
 * `goTo`: a message to show, e.g. a search result. A new object = go there again.
 */
export function ChatPanel({ conversation, goTo }: { conversation: ConversationDto; goTo: { messageKey: string } | null }) {
  const { q, messages } = useMessages(conversation.id);

  const [bottom, setBottom] = useState<HTMLDivElement | null>(null);
  const newestKey = messages.at(-1)?.messageKey;
  const newestReplyKey = messages.findLast((m) => m.direction === "outbound")?.messageKey;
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
  const missed = missedFrom === null ? 0 : messages.length - messages.findIndex((m) => m.messageKey === missedFrom);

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

  // Going to a quoted message: loads older pages until it is there.
  const [target, setTarget] = useState<string | null>(null);
  const [flash, setFlash] = useState<string | null>(null);
  const { isPending, hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage } = q;
  useEffect(() => {
    if (goTo) setTarget(goTo.messageKey);
  }, [goTo]);
  useEffect(() => {
    if (!target || isPending) return;
    const element = document.getElementById(target);
    if (element) {
      atEnd.current = false;
      // At once into a conversation just opened: a long way to glide, and its first scroll events are still to come.
      element.scrollIntoView({ block: "center", behavior: target === goTo?.messageKey ? "instant" : "smooth" });
      setFlash(target);
      setTarget(null);
    } else if (!hasNextPage || isFetchNextPageError) setTarget(null);
    else if (!isFetchingNextPage) void fetchNextPage();
  }, [target, goTo, messages, isPending, hasNextPage, isFetchingNextPage, isFetchNextPageError, fetchNextPage]);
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
            <span className="truncate text-[15px] font-semibold">{conversation.externalCustomerId}</span>
            <RefreshCw className="size-3.5 text-[#3b6fcf]" />
            <Pencil className="size-3.5 text-[#3b6fcf]" />
          </div>
          <div className="truncate text-xs text-slate-500">{channelLabel(conversation.channelId)}</div>
          <div className="mt-0.5 flex gap-2 text-[#3b6fcf]">
            <Link className="size-3" />
          </div>
        </div>
        <div className="flex items-center gap-1 text-[#3b6fcf]">
          {[Search, RotateCw, CircleMinus, Sparkles, Mail, Reply, Ellipsis].map((Icon, i) => (
            <button key={i} disabled title="Ngoài phạm vi POC" className="rounded p-2 hover:bg-blue-50">
              <Icon className="size-5" />
            </button>
          ))}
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
            {q.isLoading && <p className="py-8 text-center text-xs text-slate-500">Đang tải tin nhắn…</p>}
            {q.error && <p className="py-8 text-center text-xs text-red-600">Lỗi: {(q.error as Error).message}</p>}

            {messages.map((m, i) => {
              const prev = messages[i - 1];
              const next = messages[i + 1];
              const newDay = !prev || new Date(prev.sentAt).toDateString() !== new Date(m.sentAt).toDateString();
              const firstOfGroup = newDay || !sameGroup(prev, m);
              const lastOfGroup = !next || !sameGroup(m, next);
              return (
                <Fragment key={m.messageKey}>
                  {newDay && (
                    <div className="my-3 flex justify-center">
                      <span className="rounded-full bg-slate-400/60 px-3 py-0.5 text-[11px] text-white">{dayLabel(m.sentAt)}</span>
                    </div>
                  )}
                  <Bubble
                    message={m}
                    conversation={conversation}
                    first={firstOfGroup}
                    last={lastOfGroup}
                    showDelivery={m.messageKey === newestReplyKey || m.messageKey === lastSeenKey}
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
            onClick={() => bottom?.scrollIntoView({ block: "end", behavior: "smooth" })}
            className="absolute bottom-3 left-1/2 flex -translate-x-1/2 items-center gap-1.5 rounded-full bg-[#0068ff] px-4 py-2 text-sm font-medium text-white shadow-lg hover:bg-[#0057d6]"
          >
            <ArrowDown className="size-4" />
            {missed > 1 ? `Có ${missed} tin mới` : "Có tin mới"}
          </button>
        )}
      </div>

      <div className="shrink-0 bg-slate-100">
        <div className="flex items-center justify-end gap-4 px-3 py-1.5 text-slate-700">
          <span className="rounded border border-slate-300 bg-white px-1.5 py-0.5 text-[11px] leading-none text-slate-500">Alt + phím</span>
          <Tag className="size-4" />
          <Settings className="size-4" />
        </div>
        {/* Each row fills the whole width, except the last one: the empty item takes its free space. */}
        <div className="flex cursor-not-allowed flex-wrap bg-white" title="Gắn thẻ: ngoài phạm vi POC">
          {TAGS.map(([name, color]) => (
            <span key={name} className={cn("grow px-1.5 py-0.5 text-center text-xs font-medium whitespace-nowrap opacity-45", color)}>
              {name}
            </span>
          ))}
          <span className="grow-[9999]" />
        </div>
      </div>

      <Composer conversation={conversation} quoting={quoting} onQuoteDone={stopQuoting} />
    </section>
  );
}

function sameGroup(a: MessageDto, b: MessageDto) {
  return a.direction === b.direction && Math.abs(new Date(b.sentAt).getTime() - new Date(a.sentAt).getTime()) < GROUP_GAP_MS;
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
  const unsupported = m.attachments?.filter((a) => a.type === "unsupported") ?? [];
  const hasImages = images.length > 0;
  // The card says it already.
  const onlyTheLink = links.some((a) => a.link?.url === m.content.trim());
  const { text, found: stores } = splitStores(onlyTheLink ? "" : m.content);
  const info = delivery
    ? `gửi: ${delivery.status} · lần thử ${delivery.attempts}${delivery.error ? ` · ${delivery.error}` : ""}`
    : m.state;
  const avatar = (
    <div className="w-8 shrink-0">
      {last && <Avatar id={inbound ? conversation.externalCustomerId : "Nhân viên"} size={32} badge={false} />}
    </div>
  );
  return (
    <div
      id={m.messageKey}
      className={cn("group rounded-lg transition-colors duration-500", first ? "mt-3" : "mt-1.5", flash && "bg-[#0068ff]/15")}
    >
      <div className={cn("flex items-end gap-2", inbound ? "justify-start" : "justify-end")}>
        {inbound ? avatar : <MessageMeta message={m} onQuote={onQuote} />}
        <div
          title={`${clockTime(m.sentAt)} · ${info} · trace ${m.traceId}`}
          className={cn("flex max-w-[65%] shrink-0 flex-col gap-1", inbound ? "items-start" : "items-end", failed && "opacity-70")}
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
                inbound ? "border-slate-200 bg-white" : "border-[#c5dcfb] bg-[#e5efff]",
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
                <p className={cn("whitespace-pre-wrap break-words", hasImages && "px-3 py-2")}>
                  <LinkedText text={text} />
                </p>
              )}
            </div>
          )}
          {stickers.map((a) => (
            <MessageSticker key={a.id} attachment={inbound ? a : { ...a, localUrl: stickerUrl(a.id) }} />
          ))}
          {stores.map((s) => (
            <MessageStore key={s.map} store={s} sentAt={m.sentAt} />
          ))}
          {locations.map((a) => a.coordinates && <MessageLocation key={a.id} at={a.coordinates} sentAt={m.sentAt} />)}
          {videos.map((a) => (
            <MessageVideo key={a.id} attachment={a} sentAt={m.sentAt} />
          ))}
          {voices.map((a) => (
            <MessageVoice key={a.id} attachment={a} sentAt={m.sentAt} />
          ))}
          {links.map((a) => a.link && <MessageLink key={a.id} attachment={a} link={a.link} sentAt={m.sentAt} />)}
          {unsupported.map((a) => (
            <MessageUnsupported key={a.id} sentAt={m.sentAt} />
          ))}
          {files.length > 0 && <MessageFiles files={files} inbound={inbound} sentAt={m.sentAt} />}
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
          <button onClick={() => retryReply(qc, conversation, m)} className="font-medium hover:underline">
            Gửi lại
          </button>
          <button onClick={() => confirmSent(qc, conversation, m)} className="font-medium hover:underline">
            Đánh dấu đã gửi
          </button>
          <DismissButton message={m} onClick={() => dismissReply(qc, conversation, m)} />
        </div>
      ) : failed ? (
        <div title={delivery?.error ?? undefined} className="mt-1 mr-10 flex items-center justify-end gap-2 text-xs text-red-600">
          <span className="flex items-center gap-1">
            <CircleAlert className="size-3" />
            Gửi lỗi
          </span>
          <button onClick={() => retryReply(qc, conversation, m)} className="font-medium hover:underline">
            Thử lại
          </button>
          <DismissButton message={m} onClick={() => dismissReply(qc, conversation, m)} />
        </div>
      ) : (
        showDelivery && delivery && <DeliveryLine delivery={delivery} />
      )}
    </div>
  );
}

/** The conversation is marked in the list until the reply is sent or the agent says it needs nothing more. */
function DismissButton({ message: m, onClick }: { message: MessageDto; onClick: () => void }) {
  if (m.delivery?.dismissed) return <span className="text-slate-500">Đã bỏ qua</span>;
  return (
    <button onClick={onClick} title={m.id == null ? "Xóa tin này, không gửi nữa" : "Không nhắc tin này nữa"} className="text-slate-600 hover:underline">
      Bỏ qua
    </button>
  );
}

/** http(s) only: the text comes from customers. */
function LinkedText({ text }: { text: string }) {
  // A closing mark right after an address belongs to the sentence. Odd parts are the addresses.
  return text.split(/(https?:\/\/[^\s<>"]*[^\s<>".,;:!?)\]}'])/i).map((part, i) =>
    i % 2 === 0 ? (
      part
    ) : (
      <a key={i} href={part} target="_blank" rel="noreferrer" className="text-[#0068ff] hover:underline">
        {part}
      </a>
    ),
  );
}

/** Beside the bubble, on hover. Its place is always reserved, so nothing moves. */
function MessageMeta({ message: m, onQuote }: { message: MessageDto; onQuote: () => void }) {
  const inbound = m.direction === "inbound";
  return (
    <div
      className={cn(
        "flex min-w-0 items-center gap-2 self-center text-slate-600 opacity-0 transition-opacity group-hover:opacity-100",
        inbound && "flex-row-reverse",
      )}
    >
      <div className="min-w-0 text-[11px] leading-4">
        {!inbound && <div className="truncate text-xs font-medium">Nhân viên</div>}
        <div className="flex items-center gap-1">
          {/* Wraps between the two beside a wide bubble. */}
          <span>
            {relativeTime(m.sentAt)} - <span className="whitespace-nowrap">{shortDateTime(m.sentAt)}</span>
          </span>
          {/* Only once the message is in the database. */}
          {inbound && m.state !== "pending" && <Check className="size-3 shrink-0" aria-label="Đã lưu" />}
        </div>
      </div>
      <button
        onClick={onQuote}
        disabled={!canQuote(m)}
        title={canQuote(m) ? "Trả lời tin này" : "Chỉ trả lời được tin đã gửi xong"}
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
      title={d.status === "sent" && !d.seenAt ? "Zalo chỉ báo khi khách nhận hoặc xem trên điện thoại. Khách có thể đã xem trên máy tính." : undefined}
      className={cn("mt-1 mr-10 flex items-center justify-end gap-1 text-xs", d.seenAt ? "text-[#0068ff]" : "text-slate-600")}
    >
      <Icon className="size-3.5" />
      {text}
    </div>
  );
}

/** `null` = cannot be sent. The API also checks the content. */
function attachmentType(file: File): PickedFile["type"] | null {
  if (IMAGE_TYPES.includes(file.type)) return file.size <= MAX_IMAGE_BYTES ? "image" : null;
  const known = FILE_EXTENSIONS.some((e) => file.name.toLowerCase().endsWith(e));
  return known && file.size > 0 && file.size <= MAX_FILE_BYTES ? "file" : null;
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
  useEffect(() => saveDraft(key, { text, picked, quoting }), [key, text, picked, quoting]);
  useEffect(() => publishDrafts, []);
  const [notice, setNotice] = useState<string | null>(null);
  const [panel, setPanel] = useState<"stickers" | "stores" | null>(null);
  const closePanel = useCallback(() => setPanel(null), []);
  const input = useRef<HTMLTextAreaElement>(null);
  const imageInput = useRef<HTMLInputElement>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  // Not committed yet: no DB id to reply to.
  const provisional = conversation.id < 0;
  const empty = !text.trim() && picked.length === 0;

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
    const typed = files.map((file) => ({ file, type: attachmentType(file) }));
    const usable = typed.filter((f): f is { file: File; type: PickedFile["type"] } => f.type !== null);
    const added = usable.slice(0, MAX_ATTACHMENTS - picked.length);
    setNotice(
      usable.length < files.length
        ? "Chỉ gửi được ảnh JPEG, PNG, GIF, WebP (tối đa 10 MB) và file PDF, DOC, DOCX, CSV (tối đa 5 MB)."
        : added.length < usable.length
          ? `Mỗi tin gửi được tối đa ${MAX_ATTACHMENTS} ảnh và file.`
          : null,
    );
    const all = [...picked, ...added.map((f) => ({ ...f, url: URL.createObjectURL(f.file) }))];
    // Images first, as the bubble shows them: the text then goes with the first one.
    setPicked([...all.filter((f) => f.type === "image"), ...all.filter((f) => f.type === "file")]);
  };
  const remove = (item: PickedFile) => {
    URL.revokeObjectURL(item.url);
    setPicked(picked.filter((i) => i !== item));
  };
  const send = () => {
    if (empty || provisional) return;
    if (quoting && !text.trim()) {
      setNotice("Zalo chỉ cho trích dẫn kèm tin chữ. Hãy nhập nội dung, hoặc bỏ trích dẫn.");
      return;
    }
    setText("");
    setPicked([]);
    setNotice(null);
    const content = text.trim();
    if (quoting) {
      // A quote takes a text only, so the pictures and files follow as a message of their own.
      void sendReply(qc, conversation, { content, quote: quoteOf(quoting) });
      if (picked.length > 0) void sendReply(qc, conversation, { files: picked });
      onQuoteDone();
    } else void sendReply(qc, conversation, { content, files: picked });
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
    if (joined.length > MAX_REPLY_CHARS) setNotice(`Tin dài quá ${MAX_REPLY_CHARS} ký tự, chưa chèn được địa chỉ.`);
    else setText(joined);
    input.current?.focus();
  };

  return (
    <div className="relative shrink-0 bg-white">
      {panel === "stickers" && <StickerPicker onPick={sendSticker} onClose={closePanel} />}
      {panel === "stores" && <StorePicker onPick={insertStore} onClose={closePanel} />}
      {quoting && (
        <div className="mx-3 mt-2.5 flex items-center gap-2 rounded-r border-l-[3px] border-[#0068ff] bg-slate-100 py-1.5 pr-2 pl-2.5">
          <Reply className="size-4 shrink-0 text-[#0068ff]" />
          <div className="min-w-0 flex-1">
            <QuotedText quoted={quoteOf(quoting).message!} conversation={conversation} />
          </div>
          <button onClick={onQuoteDone} title="Bỏ trích dẫn (Esc)" className="shrink-0 rounded p-1 text-slate-500 hover:bg-slate-200">
            <X className="size-4" />
          </button>
        </div>
      )}
      {picked.length > 0 && (
        <div className="flex flex-wrap gap-2 px-3 pt-3">
          {picked.map((item) => (
            <div key={item.url} className="relative">
              {item.type === "image" ? (
                // eslint-disable-next-line @next/next/no-img-element -- local file
                <img src={item.url} alt={item.file.name} className="size-16 rounded border border-slate-200 object-cover" />
              ) : (
                <div title={item.file.name} className="flex h-16 w-56 items-center gap-2.5 rounded-xl border border-slate-200 bg-white px-2">
                  <FileBadge name={item.file.name} />
                  <div className="min-w-0 text-xs">
                    <div className="truncate font-medium">{item.file.name}</div>
                    <div className="text-slate-500">{fileSize(item.file.size)}</div>
                  </div>
                </div>
              )}
              <button
                onClick={() => remove(item)}
                title={item.type === "image" ? "Bỏ ảnh" : "Bỏ file"}
                className="absolute -top-1.5 -right-1.5 rounded-full bg-slate-700 p-0.5 text-white hover:bg-slate-900"
              >
                <X className="size-3" />
              </button>
            </div>
          ))}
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
            onChange={(e) => setText(e.target.value)}
            onPaste={(e) => {
              const files = [...e.clipboardData.files];
              if (files.length === 0) return;
              e.preventDefault();
              addFiles(files);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                send();
              } else if (e.key === "Escape" && !e.nativeEvent.isComposing) onQuoteDone();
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
          <OutOfScope icon={MessageSquareText} title="Tin nhắn mẫu" />
          <button onClick={() => imageInput.current?.click()} disabled={provisional} title="Gửi ảnh (hoặc dán ảnh vào ô nhập)" className={TOOL}>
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

function OutOfScope({ icon: Icon, title }: { icon: LucideIcon; title: string }) {
  return (
    <button disabled title={`${title}: ngoài phạm vi POC`} className="cursor-not-allowed">
      <Icon className="size-5" />
    </button>
  );
}
