import type { AttachmentDto, MessageDto } from "./api";
import { splitStores } from "./stores";

/** For `split`: odd parts are the addresses. A closing mark right after an address belongs to the sentence. */
export const LINKS = /(https?:\/\/[^\s<>"]*[^\s<>".,;:!?)\]}'])/i;

export type SharedItem = {
  key: string;
  sentAt: string;
  /** "link" is one typed in a text; a shared page is an attachment. */
  item: { type: "attachment"; attachment: AttachmentDto } | { type: "link"; url: string };
};

const KINDS: AttachmentDto["type"][] = ["image", "video", "file", "link"];

/** Same choice as the backend's list_shared, except that the stores we send are not links worth finding again. */
export function sharedItems(m: MessageDto): SharedItem[] {
  const attachments = (m.attachments ?? []).filter((a) => KINDS.includes(a.type)).map((attachment) => ({ type: "attachment" as const, attachment }));
  const typed = splitStores(m.content).text.split(LINKS).filter((_, i) => i % 2 === 1);
  const links = [...new Set(typed)].map((url) => ({ type: "link" as const, url }));
  return [...attachments, ...links].map((item, i) => ({ key: `${m.messageKey}:${i}`, sentAt: m.sentAt, item }));
}
