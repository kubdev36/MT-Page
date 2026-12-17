import { type ConversationDto, mediaUrl, messagePreview, type MessageDto, type QuotedMessage, type QuoteDto, stickerUrl } from "@/lib/api";
import { cn } from "@/lib/utils";

/** Zalo must know the message: a customer's once it is stored, ours once it is sent. */
export const canQuote = (m: MessageDto) => m.id !== null && (m.direction === "inbound" || !!m.delivery?.providerMessageId);

export function quoteOf(m: MessageDto): QuoteDto {
  const id = m.direction === "inbound" ? m.externalMessageId : (m.delivery?.providerMessageId ?? "");
  const { messageKey, direction, content, attachments = [] } = m;
  return { id, message: { id: m.id!, messageKey, direction, content, attachments } };
}

/** A message that is not stored yet comes without what it quotes: take it from the messages on screen. */
export function findQuoted(quote: QuoteDto, loaded: MessageDto[]): QuotedMessage | undefined {
  if (quote.message) return quote.message;
  const found = loaded.find((m) => canQuote(m) && quoteOf(m).id === quote.id);
  return found && quoteOf(found).message!;
}

export function QuotedText({ quoted, conversation }: { quoted?: QuotedMessage; conversation: ConversationDto }) {
  if (!quoted) return <span className="text-[13px] text-slate-500 italic">Không tìm thấy tin được trích dẫn</span>;
  const inbound = quoted.direction === "inbound";
  const first = quoted.attachments[0];
  const picture =
    first?.type === "image" ? mediaUrl(first.id) : first?.type === "sticker" ? (inbound ? mediaUrl(first.id) : stickerUrl(first.id)) : null;
  return (
    <span className="flex min-w-0 items-center gap-2">
      {picture && (
        // eslint-disable-next-line @next/next/no-img-element -- already served by our API, nothing to optimise
        <img
          src={picture}
          alt=""
          onError={(e) => (e.currentTarget.style.display = "none")}
          className={cn("size-9 shrink-0 rounded", first.type === "image" ? "object-cover" : "object-contain")}
        />
      )}
      <span className="min-w-0 text-left text-[13px] leading-[18px]">
        <span className="block truncate font-medium text-slate-800">{inbound ? conversation.externalCustomerId : "Nhân viên"}</span>
        <span className="line-clamp-2 break-words text-slate-500">{messagePreview(quoted)}</span>
      </span>
    </span>
  );
}

/** On top of the bubble. A click goes to the quoted message. */
export function MessageQuote({
  quoted,
  conversation,
  onOpen,
  className,
}: {
  quoted?: QuotedMessage;
  conversation: ConversationDto;
  onOpen: (messageKey: string) => void;
  className?: string;
}) {
  return (
    <button
      onClick={() => quoted && onOpen(quoted.messageKey)}
      disabled={!quoted}
      title={quoted && "Xem tin gốc"}
      className={cn(
        "block max-w-full rounded-r border-l-[3px] border-[#0068ff] bg-slate-500/10 py-1 pr-2.5 pl-2 enabled:hover:bg-slate-500/20",
        className,
      )}
    >
      <QuotedText quoted={quoted} conversation={conversation} />
    </button>
  );
}
