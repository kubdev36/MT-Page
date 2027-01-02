// What the customer panel sends, without React or the API client, so the unit tests run it in Node.

import type { CustomerChange, CustomerInput } from "./api.ts";

/** The fields of `form` that differ from `opened` (what the form showed when opened); the same once trimmed counts as not changed. */
export function changedFields(opened: CustomerInput, form: CustomerInput): CustomerChange {
  const norm = (v: string | null) => (v ?? "").trim();
  const change: CustomerChange = {};
  for (const key of Object.keys(form) as (keyof CustomerInput)[]) {
    if (norm(form[key]) !== norm(opened[key])) change[key] = form[key];
  }
  return change;
}
