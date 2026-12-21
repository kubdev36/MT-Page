// Thông tin khách hàng: saved from the chat header (the name) and from the customer panel (phone, email, address).
import type { QueryClient } from "@tanstack/react-query";
import { api, type ConversationDto, type CustomerDto, type CustomerInput, HttpError } from "./api";
import { applyCustomer, qk } from "./realtime";

/** Same limit as the API (domain::contacts). */
export const MAX_CUSTOMER_NAME = 100;

export const inputOf = (c: CustomerDto | undefined): CustomerInput => ({
  name: c?.name ?? null,
  phone: c?.phone ?? null,
  email: c?.email ?? null,
  address: c?.address ?? null,
});

/**
 * The API takes every field at once: the ones not changed here are taken from the customer as last loaded (loaded
 * now if not yet). Shown at once here; the event does the same on every other screen.
 */
export async function saveCustomer(qc: QueryClient, conv: ConversationDto, change: Partial<CustomerInput>) {
  const current = await qc.ensureQueryData({ queryKey: qk.customer(conv.id), queryFn: () => api.customer(conv.id) });
  const saved = await api.updateCustomer(conv.id, { ...inputOf(current), ...change });
  qc.setQueryData(qk.customer(conv.id), saved);
  applyCustomer(qc, { ...conv, customerName: saved.name, customerPhone: saved.phone });
  return saved;
}

/** The API answers 400 with {"error": "..."}: shown without its status. */
export const saveProblem = (e: unknown) =>
  e instanceof HttpError && e.status === 400 ? e.message.replace(/^400 /, "") : "Chưa lưu được. Hãy thử lại.";
