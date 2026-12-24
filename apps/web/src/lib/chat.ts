// What the chat panel decides, without React: how messages are grouped, which line tells the delivery, what a "/"
// typed means, and what a press on "Gửi" sends. The components only show it; the unit tests run it in Node.

import type { AttachmentDto, DeliveryDto, MessageDto, QuotedMessage, QuoteDto } from "./api.ts";
import type { Following } from "./drafts.ts";
import type { PickedFile } from "./files.ts";
import { clockTime } from "./format.ts";

/** Same limit as the API (domain::MAX_REPLY_CHARS). */
export const MAX_REPLY_CHARS = 2000;
/** Bubbles of one sender closer than this make one group: one avatar, less space. */
export const GROUP_GAP_MS = 5 * 60_000;

export function sameGroup(a: MessageDto, b: MessageDto) {
  return (
    a.direction === b.direction &&
    a.staffId === b.staffId &&
    Math.abs(new Date(b.sentAt).getTime() - new Date(a.sentAt).getTime()) < GROUP_GAP_MS
  );
}

/** Each message (oldest first) with whether a day starts above it, and whether it opens or closes its group. */
export function layoutMessages(messages: MessageDto[]) {
  return messages.map((message, i) => {
    const prev = messages[i - 1];
    const next = messages[i + 1];
    const newDay = !prev || new Date(prev.sentAt).toDateString() !== new Date(message.sentAt).toDateString();
    return {
      message,
      newDay,
      first: newDay || !sameGroup(prev, message),
      last: !next || !sameGroup(message, next),
    };
  });
}

/** The delivery line shows under the newest reply, and under the last one the customer has seen. */
export function deliveryMarks(messages: MessageDto[]) {
  return {
    newestReplyKey: messages.findLast((m) => m.direction === "outbound")?.messageKey,
    lastSeenKey: messages.findLast((m) => m.delivery?.seenAt)?.messageKey,
  };
}

/** Messages that came after `missedFrom` (included), while the agent was reading older ones. */
export function missedCount(messages: MessageDto[], missedFrom: string | null) {
  if (missedFrom === null) return 0;
  const at = messages.findIndex((m) => m.messageKey === missedFrom);
  return at < 0 ? 0 : messages.length - at;
}

/** The line under a reply: the furthest it went. */
export function deliveryLine(d: DeliveryDto): { stage: "sending" | "sent" | "received" | "seen"; text: string } {
  if (d.status !== "sent") return { stage: "sending", text: "Đang gửi…" };
  if (d.seenAt) return { stage: "seen", text: `Đã xem ${clockTime(d.seenAt)}` };
  if (d.receivedAt) return { stage: "received", text: `Đã nhận ${clockTime(d.receivedAt)}` };
  return { stage: "sent", text: `Đã gửi ${clockTime(d.deliveredAt)}` };
}

/** The attachments of a message by kind, in the order the bubble shows them. */
export function attachmentsByKind(m: MessageDto) {
  const of = (type: AttachmentDto["type"]) => m.attachments?.filter((a) => a.type === type) ?? [];
  const links = of("link");
  return {
    images: of("image"),
    files: of("file"),
    stickers: of("sticker"),
    locations: of("location"),
    videos: of("video"),
    voices: of("audio"),
    links,
    unsupported: of("unsupported"),
    /** The message is just the link of its card: the card says it already. */
    onlyTheLink: links.some((a) => a.link?.url === m.content.trim()),
  };
}

// ------------------------------------------------------------------------------------------------------------
// Quotes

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

// ------------------------------------------------------------------------------------------------------------
// The composer

/** "/" then a shortcut, at the start or after a space, just before the caret. */
export function slashToken(text: string, caret: number): { start: number; query: string } | null {
  const m = /(^|\s)\/([^\s/]{0,20})$/.exec(text.slice(0, caret));
  return m ? { start: m.index + m[1].length, query: m[2] } : null;
}

/** One reply to post, as sendReply takes it. */
export type Outgoing = { content?: string; files?: PickedFile[]; quote?: QuoteDto };

export type Compose = {
  text: string;
  picked: PickedFile[];
  following: Following[];
  quoting: MessageDto | null;
  textFirst: boolean;
};

/**
 * What a press on "Gửi" posts, in order (the replies of a conversation go out one after another):
 * - the text with its pictures and files, or the text first and then the files when "Ưu tiên gửi: chữ trước";
 * - with a quote, the text alone carries it (Zalo quotes text only) and the files follow as a message of their own;
 * - then each child message of the quick message put in, the same way.
 * Nothing to send gives null; a quote with files but no text gives the reason it cannot go.
 */
export function planSend({ text, picked, following, quoting, textFirst }: Compose): Outgoing[] | { error: string } | null {
  if (!text.trim() && picked.length === 0 && following.length === 0) return null;
  if (quoting && !text.trim()) return { error: "Chỉ gửi được trích dẫn kèm tin chữ. Hãy nhập nội dung, hoặc bỏ trích dẫn." };
  const content = text.trim();
  const reply = (content: string, files: PickedFile[], textFirst: boolean): Outgoing[] => {
    if (textFirst && content && files.length > 0) return [{ content }, { files }];
    if (content || files.length > 0) return [{ content, files }];
    return [];
  };
  const first: Outgoing[] = quoting
    ? [{ content, quote: quoteOf(quoting) }, ...(picked.length > 0 ? [{ files: picked }] : [])]
    : reply(content, picked, textFirst);
  // Trimmed like the reply itself: a child of spaces only is not sent.
  return [...first, ...following.flatMap((f) => reply(f.content.trim(), f.files, f.textFirst))];
}

/** `content` in place of text[from, to), and where the caret goes after it; null when the text would be too long. */
export function insertText(text: string, from: number, to: number, content: string): { text: string; caret: number } | null {
  const next = text.slice(0, from) + content + text.slice(to);
  return next.length > MAX_REPLY_CHARS ? null : { text: next, caret: from + content.length };
}

/** A store's address on a line of its own under what is typed; null when the text would be too long. */
export function appendLine(text: string, line: string): string | null {
  const joined = text.trim() ? `${text.trimEnd()}\n${line}` : line;
  return joined.length > MAX_REPLY_CHARS ? null : joined;
}

/**
 * The agent is done changing child message `editing`, and maybe opens `next`. A child left with no text and no file
 * is dropped, which moves the ones after it up by one.
 */
export function finishEditing(
  following: Following[],
  editing: number | null,
  next: number | null,
): { following: Following[]; editing: number | null } {
  const f = editing !== null ? following[editing] : undefined;
  const dropped = f !== undefined && !f.content.trim() && f.files.length === 0;
  return {
    following: dropped ? following.filter((_, k) => k !== editing) : following,
    editing: next === null ? null : dropped && editing! < next ? next - 1 : next,
  };
}
