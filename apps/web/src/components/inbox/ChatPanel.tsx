import {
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
  Sparkles,
  Sticker,
  Tag,
  X,
} from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import { Fragment, useEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";
import {
  type ConversationDto,
  convKey,
  type DeliveryDto,
  IMAGE_TYPES,
  MAX_IMAGE_BYTES,
  MAX_IMAGES,
  type MessageDto,
} from "@/lib/api";
import { useMessages } from "@/lib/queries";
import { confirmSent, type PickedImage, retryReply, sendReply } from "@/lib/replies";
import { Avatar } from "./Avatar";
import { MessageImages } from "./MessageImages";
import { channelLabel, clockTime, dayLabel, relativeTime, shortDateTime } from "@/lib/format";

/** Same limit as the API (domain::MAX_REPLY_CHARS). */
const MAX_REPLY_CHARS = 2000;
const GROUP_GAP_MS = 5 * 60_000;

const TAGS: [string, string][] = [
  ["KHÁCH MỚI", "bg-sky-200 text-sky-800"],
  ["KHÁCH TIỀM NĂNG", "bg-orange-500 text-white"],
  ["ĐÃ TẠO ĐƠN", "bg-emerald-200 text-emerald-800"],
  ["KHÁCH CHỐT ĐƠN", "bg-rose-200 text-rose-800"],
  ["HỎI GIÁ", "bg-amber-200 text-amber-800"],
  ["HẾT HÀNG", "bg-lime-200 text-lime-800"],
  ["BẢO HÀNH", "bg-violet-200 text-violet-800"],
  ["HOÀN CỌC", "bg-yellow-200 text-yellow-800"],
  ["KHÁCH ĐẶT HẸN", "bg-pink-200 text-pink-800"],
  ["KHÁCH SPAM", "bg-slate-300 text-slate-700"],
];

export function ChatPanel({ conversation }: { conversation: ConversationDto }) {
  const { q, messages } = useMessages(conversation.id);

  const [bottom, setBottom] = useState<HTMLDivElement | null>(null);
  const newestKey = messages.at(-1)?.messageKey;
  const newestReplyKey = messages.findLast((m) => m.direction === "outbound")?.messageKey;
  useEffect(() => {
    // Braces matter: newer browsers return a Promise from scrollIntoView, and an effect must not return one.
    bottom?.scrollIntoView({ block: "end" });
  }, [bottom, newestKey]);

  // Images get their height only once loaded. Stay at the end while they do, unless the agent scrolled up.
  const atEnd = useRef(true);
  const lastTop = useRef(0);
  const [content, setContent] = useState<HTMLDivElement | null>(null);
  useEffect(() => {
    if (!content || !bottom) return;
    const observer = new ResizeObserver(() => {
      if (atEnd.current) bottom.scrollIntoView({ block: "end" });
    });
    observer.observe(content);
    return () => observer.disconnect();
  }, [content, bottom]);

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

      <div
        onScroll={(e) => {
          const box = e.currentTarget;
          // A growing image also fires scroll events, away from the end: only moving up means the agent left it.
          if (box.scrollHeight - box.scrollTop - box.clientHeight < 80) atEnd.current = true;
          else if (box.scrollTop < lastTop.current) atEnd.current = false;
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
                  showDelivery={m.messageKey === newestReplyKey}
                />
              </Fragment>
            );
          })}
          <div ref={setBottom} />
        </div>
      </div>

      <div className="shrink-0 border-t border-slate-200 bg-white">
        <div className="flex items-center justify-end gap-3 px-3 py-1 text-slate-500">
          <span className="rounded border border-slate-300 px-1.5 text-[10px]">Alt + phím</span>
          <Tag className="size-3.5" />
          <Settings className="size-3.5" />
        </div>
        <div className="flex flex-wrap" title="Gắn thẻ: ngoài phạm vi POC">
          {TAGS.map(([name, color]) => (
            <span key={name} className={cn("cursor-not-allowed px-2 py-0.5 text-xs font-medium opacity-80", color)}>
              {name}
            </span>
          ))}
        </div>
      </div>

      {/* Keyed by conversation: switching conversations clears the draft. */}
      <Composer key={convKey(conversation)} conversation={conversation} />
      <div className="flex h-11 shrink-0 items-center border-t border-slate-200 bg-slate-50 px-3 text-slate-500">
        <SlidersHorizontal className="size-4" />
        <div className="flex-1" />
        <div className="flex gap-4">
          {[MessageSquareText, Paperclip, Sticker, CreditCard, MapPin, Mic].map((Icon, i) => (
            <button key={i} disabled title="Ngoài phạm vi POC">
              <Icon className="size-5" />
            </button>
          ))}
        </div>
      </div>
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
}: {
  message: MessageDto;
  conversation: ConversationDto;
  first: boolean;
  last: boolean;
  showDelivery: boolean;
}) {
  const qc = useQueryClient();
  const inbound = m.direction === "inbound";
  const delivery = m.delivery;
  const failed = delivery?.status === "failed";
  const hasImages = !!m.attachments?.length;
  const info = delivery
    ? `gửi: ${delivery.status} · lần thử ${delivery.attempts}${delivery.error ? ` · ${delivery.error}` : ""}`
    : m.state;
  const avatar = (
    <div className="w-8 shrink-0">
      {last && <Avatar id={inbound ? conversation.externalCustomerId : "Nhân viên"} size={32} badge={false} />}
    </div>
  );
  return (
    <div className={cn("group", first ? "mt-3" : "mt-1.5")}>
      <div className={cn("flex items-end gap-2", inbound ? "justify-start" : "justify-end")}>
        {inbound ? avatar : <MessageMeta message={m} />}
        <div
          title={`${clockTime(m.sentAt)} · ${info} · trace ${m.traceId}`}
          className={cn(
            "max-w-[65%] shrink-0 overflow-hidden rounded-md text-[15px] leading-[1.45] shadow-sm",
            !hasImages && "px-3 py-2",
            // As wide as the image: a long caption wraps under it.
            hasImages && m.content && "w-min min-w-48",
            inbound ? "bg-white text-zinc-900" : "bg-[#0090f0] text-white",
            failed && "opacity-70",
          )}
        >
          {hasImages && <MessageImages attachments={m.attachments!} />}
          {m.content && <p className={cn("whitespace-pre-wrap break-words", hasImages && "px-3 py-2")}>{m.content}</p>}
        </div>
        {inbound ? <MessageMeta message={m} /> : avatar}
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
        </div>
      ) : failed ? (
        <button
          onClick={() => retryReply(qc, conversation, m)}
          title={delivery?.error ?? undefined}
          className="mt-1 mr-10 ml-auto flex items-center gap-1 text-xs text-red-600 hover:underline"
        >
          <CircleAlert className="size-3" />
          Gửi lỗi · Thử lại
        </button>
      ) : (
        showDelivery && delivery && <DeliveryLine delivery={delivery} />
      )}
    </div>
  );
}

/** Beside the bubble, on hover. Its place is always reserved, so nothing moves. */
function MessageMeta({ message: m }: { message: MessageDto }) {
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
      <button disabled title="Trả lời trích dẫn: ngoài phạm vi POC" className="shrink-0 cursor-not-allowed">
        <Reply className="size-4" />
      </button>
    </div>
  );
}

/** Under the newest reply. The platform does not tell us when the customer has read it. */
function DeliveryLine({ delivery }: { delivery: DeliveryDto }) {
  const sent = delivery.status === "sent";
  return (
    <div className="mt-1 mr-10 flex items-center justify-end gap-1 text-xs text-slate-600">
      {sent ? <CheckCheck className="size-3.5" /> : <Clock className="size-3" />}
      {sent ? `Đã gửi ${clockTime(delivery.deliveredAt)}` : "Đang gửi…"}
    </div>
  );
}

/** Enter sends, Shift+Enter adds a line; Enter is ignored while an IME is composing Vietnamese. */
function Composer({ conversation }: { conversation: ConversationDto }) {
  const qc = useQueryClient();
  const [text, setText] = useState("");
  const [images, setImages] = useState<PickedImage[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const fileInput = useRef<HTMLInputElement>(null);
  // Not committed yet: no DB id to reply to.
  const provisional = conversation.id < 0;
  const empty = !text.trim() && images.length === 0;

  const addFiles = (files: File[]) => {
    const usable = files.filter((f) => IMAGE_TYPES.includes(f.type) && f.size <= MAX_IMAGE_BYTES);
    const added = usable.slice(0, MAX_IMAGES - images.length);
    setNotice(
      usable.length < files.length
        ? "Chỉ gửi được ảnh JPEG, PNG, GIF, WebP, tối đa 10 MB mỗi ảnh."
        : added.length < usable.length
          ? `Mỗi tin gửi được tối đa ${MAX_IMAGES} ảnh.`
          : null,
    );
    setImages([...images, ...added.map((file) => ({ file, url: URL.createObjectURL(file) }))]);
  };
  const remove = (image: PickedImage) => {
    URL.revokeObjectURL(image.url);
    setImages(images.filter((i) => i !== image));
  };
  const send = () => {
    if (empty || provisional) return;
    setText("");
    setImages([]);
    setNotice(null);
    void sendReply(qc, conversation, text.trim(), images);
  };

  return (
    <div className="shrink-0 bg-white px-3 py-3">
      {images.length > 0 && (
        <div className="mb-2 flex flex-wrap gap-2 pl-10">
          {images.map((image) => (
            <div key={image.url} className="relative">
              {/* eslint-disable-next-line @next/next/no-img-element -- local file */}
              <img src={image.url} alt={image.file.name} className="size-16 rounded border border-slate-200 object-cover" />
              <button
                onClick={() => remove(image)}
                title="Bỏ ảnh"
                className="absolute -top-1.5 -right-1.5 rounded-full bg-slate-700 p-0.5 text-white hover:bg-slate-900"
              >
                <X className="size-3" />
              </button>
            </div>
          ))}
        </div>
      )}
      {notice && <p className="mb-1 pl-10 text-xs text-red-600">{notice}</p>}
      <div className="flex items-end gap-3">
        <span className="mb-2 flex size-7 shrink-0 items-center justify-center rounded-full bg-[#0068ff] text-[8px] font-bold text-white">
          OA
        </span>
        <textarea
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
            }
          }}
          rows={2}
          maxLength={MAX_REPLY_CHARS}
          disabled={provisional}
          placeholder={provisional ? "Đang tạo hội thoại…" : `Trả lời từ ${channelLabel(conversation.channelId)} (Enter để gửi)`}
          className="max-h-40 min-h-12 flex-1 resize-none text-sm leading-6 outline-none placeholder:text-slate-400 disabled:bg-white"
        />
        <input
          ref={fileInput}
          type="file"
          accept={IMAGE_TYPES.join(",")}
          multiple
          hidden
          onChange={(e) => {
            addFiles([...(e.target.files ?? [])]);
            e.target.value = ""; // picking the same file again must fire onChange
          }}
        />
        <button
          onClick={() => fileInput.current?.click()}
          disabled={provisional}
          title="Gửi ảnh (hoặc dán ảnh vào ô nhập)"
          className="mb-2 text-[#0068ff] disabled:text-slate-300"
        >
          <ImageIcon className="size-5" />
        </button>
        <button
          onClick={send}
          disabled={provisional || empty}
          title="Gửi"
          className="mb-2 text-[#0068ff] disabled:text-slate-300"
        >
          <Send className="size-5" />
        </button>
      </div>
    </div>
  );
}
