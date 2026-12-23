// Quick messages (ADR-026): "/" and the shortcut in the reply box offers the message; picked, its names are filled in
// and the agent can still change it before sending. The message is made through the API for the run, deleted after.
import { type APIRequestContext, expect, test } from "@playwright/test";
import {
  accounts,
  apiAs,
  composer,
  customerSays,
  DIRECTOR,
  groupOfChannel,
  newCustomer,
  openConversation,
  runId,
  signIn,
} from "./helpers";

const run = runId();
const shortcut = `e2e${run}`;
const title = `Chào khách ${run}`;
let api: APIRequestContext;
let group: { id: number; made: boolean };
let messageId: number;

test.beforeAll(async () => {
  await accounts();
  api = await apiAs(DIRECTOR.username);
  group = await groupOfChannel(api, "quick-message-groups", run);
  const res = await api.post(`/quick-message-groups/${group.id}/messages`, {
    data: {
      shortcut,
      title,
      background: "#dbeafe",
      color: "#1e3a8a",
      category: null,
      content: "Chào {FULL_NAME}, em là {STAFF_NAME}",
      enabled: true,
      textFirst: false,
      attachmentIds: [],
      children: [],
    },
  });
  expect(res.ok(), await res.text()).toBeTruthy();
  messageId = ((await res.json()) as { id: number }).id;
});

test.afterAll(async () => {
  await api.post("/quick-messages/delete", { data: { ids: [messageId] } });
  if (group.made) await api.delete(`/quick-message-groups/${group.id}`);
  await api.dispose();
});

test("a quick message is found by its shortcut, filled in, and sent", async ({ page }) => {
  const customer = newCustomer(run, "tin-nhanh");
  await customerSays(customer, "Shop ơi");
  await signIn(page, DIRECTOR.username);
  await openConversation(page, customer.id);

  await composer(page).pressSequentially(`/${shortcut}`);
  await expect(page.getByRole("button", { name: new RegExp(title) })).toBeVisible();
  await composer(page).press("Enter");
  const filled = `Chào ${customer.id}, em là ${DIRECTOR.displayName}`;
  // Only put in the box: not sent yet.
  await expect(composer(page)).toHaveValue(filled);
  await expect(page.locator("[id^='oa-test-001:']").filter({ hasText: filled })).toHaveCount(0);

  await composer(page).press("End");
  await composer(page).pressSequentially(" ạ");
  await composer(page).press("Enter");
  await expect(page.locator("[id^='oa-test-001:']").filter({ hasText: `${filled} ạ` })).toBeVisible();
  await expect(composer(page)).toHaveValue("");
});
