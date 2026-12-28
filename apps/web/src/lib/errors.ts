// What a failure says to the agent: what happened and what to do, not "500 internal" or "Failed to fetch".
// With its extension: the unit tests load this file in Node, which does not guess one.
import { HttpError } from "./api.ts";

export const BUSY = "Máy chủ đang bận. Hãy thử lại sau ít phút.";
export const SIGNED_OUT = "Phiên đăng nhập đã hết. Hãy đăng nhập lại.";
export const NOT_ALLOWED = "Bạn không có quyền làm việc này.";
export const GONE = "Không còn thấy mục này: có thể đã bị xóa, hoặc không còn thuộc page của bạn. Hãy tải lại.";

/**
 * The sentence to show for `e`. The server's own sentence first (it is written for the person, in Vietnamese), else
 * one by status; `fallback` for anything else (a 409 or 422 without a sentence, a bug in the page).
 */
export function explain(e: unknown, fallback = "Chưa làm được. Hãy thử lại."): string {
  if (!(e instanceof HttpError)) return fallback;
  // No answer: fetchWithin already wrote what to do.
  if (e.status === 0) return e.message;
  if (e.said) return e.said;
  if (e.status === 401) return SIGNED_OUT;
  if (e.status === 403) return NOT_ALLOWED;
  if (e.status === 404 || e.status === 410) return GONE;
  if (e.status >= 500) return BUSY;
  return fallback;
}
