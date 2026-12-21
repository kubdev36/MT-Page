// "Lọc hội thoại theo nhãn" on what is loaded; the API does the same for the paged lists (read::LabelMatch).
// Without React, so the unit tests run it in Node.
import type { ConversationDto } from "./api.ts";

/** Chosen labels, or "none" (Chưa gán nhãn). `null` = all. */
export type LabelFilter = number[] | "none" | null;

/** "Có 1 trong số các nhãn chọn", "Có đủ các nhãn đã chọn", "Chỉ chứa các nhãn đã chọn". */
export type LabelMatch = "any" | "all" | "only";

export const LABEL_MATCHES: [LabelMatch, string][] = [
  ["any", "Có 1 trong số các nhãn chọn"],
  ["all", "Có đủ các nhãn đã chọn"],
  ["only", "Chỉ chứa các nhãn đã chọn"],
];

/** `existing`: ids of labels not deleted; a conversation may still hold ids of deleted ones, which do not count. */
export function matchesLabels(
  c: Pick<ConversationDto, "labelIds">,
  filter: LabelFilter,
  existing: { has(id: number): boolean },
  match: LabelMatch = "any",
) {
  if (filter === null) return true;
  if (filter === "none") return !c.labelIds.some((id) => existing.has(id));
  const one = c.labelIds.some((id) => filter.includes(id));
  if (match === "all") return filter.every((id) => c.labelIds.includes(id));
  if (match === "only") return one && c.labelIds.every((id) => filter.includes(id) || !existing.has(id));
  return one;
}
