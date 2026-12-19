import { Check, CheckCheck, CircleAlert, Clock, Reply } from "lucide-react";
import { useQueryClient } from "@tanstack/react-query";
import { cn } from "@/lib/utils";
import { type ConversationDto, type DeliveryDto, type MessageDto, type QuotedMessage, stickerUrl } from "@/lib/api";
import { usePeople } from "@/lib/assignment";
import { attachmentsByKind, canQuote, deliveryLine } from "@/lib/chat";
import { clockTime, relativeTime, shortDateTime } from "@/lib/format";
import { confirmSent, dismissReply, retryReply } from "@/lib/replies";
import { splitStores } from "@/lib/stores";
import { Avatar } from "./Avatar";
import { LinkedText } from "./LinkedText";
import { MessageFiles } from "./MessageFiles";
import { MessageImages, MessageSticker } from "./MessageImages";
import { MessageLink } from "./MessageLink";
import { MessageLocation, MessageStore } from "./MessageLocation";
import { MessageQuote } from "./MessageQuote";
import { MessageUnsupported } from "./MessageUnsupported";
import { MessageVideo } from "./MessageVideo";
import { MessageVoice } from "./MessageVoice";
import { StaffAvatar } from "./StaffAvatar";

/** One message: its text and attachments, who sent it, and for a reply what became of it. */
export function MessageBubble({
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
  /** Opens / closes a group of messages of one sender (see layoutMessages). */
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
  const { images, files, stickers, locations, videos, voices, links, unsupported, onlyTheLink } = attachmentsByKind(m);
  const hasImages = images.length > 0;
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
          <StaffAvatar person={m.staffId != null ? people.byId.get(m.staffId) : undefined} id={m.staffId} size={32} hint="Người gửi" />
        ))}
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
        <div title={delivery.error ?? undefined} className="mt-1 mr-10 flex items-center justify-end gap-2 text-xs text-amber-700">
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
    <button
      onClick={onClick}
      title={m.id == null ? "Xóa tin này, không gửi nữa" : "Không nhắc tin này nữa"}
      className="text-slate-600 hover:underline"
    >
      Bỏ qua
    </button>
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

const STAGE_ICONS = { sending: Clock, sent: Check, received: CheckCheck, seen: CheckCheck };

/** Under the newest reply, and under the last one the customer has seen. */
function DeliveryLine({ delivery: d }: { delivery: DeliveryDto }) {
  const { stage, text } = deliveryLine(d);
  const Icon = STAGE_ICONS[stage];
  return (
    <div
      title={
        d.status === "sent" && !d.seenAt
          ? "Zalo chỉ báo khi khách nhận hoặc xem trên điện thoại. Khách có thể đã xem trên máy tính."
          : undefined
      }
      className={cn("mt-1 mr-10 flex items-center justify-end gap-1 text-xs", d.seenAt ? "text-[#0068ff]" : "text-slate-600")}
    >
      <Icon className="size-3.5" />
      {text}
    </div>
  );
}
