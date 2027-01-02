// What the customer panel sends (customer-change.ts). `pnpm --filter mtm-web test`.
import assert from "node:assert/strict";
import { test } from "node:test";
import { changedFields } from "./customer-change.ts";

const opened = { name: "Chị Lan", phone: null, email: "lan@gmail.com", address: null };

test("only the fields changed since the form opened are sent", () => {
  assert.deepEqual(changedFields(opened, { ...opened, address: "12 Lê Lợi" }), { address: "12 Lê Lợi" });
  assert.deepEqual(changedFields(opened, opened), {});
});

test("emptied is sent as cleared; the same once trimmed is not a change", () => {
  assert.deepEqual(changedFields(opened, { ...opened, email: "" }), { email: "" });
  assert.deepEqual(changedFields(opened, { ...opened, email: " lan@gmail.com ", phone: "  " }), {});
});
