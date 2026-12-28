// Unread is one count for the whole shop: when one screen opens a conversation, the others see it read at once
// (conversation.read), so nobody opens it again thinking nobody has.
import { expect, test } from "@playwright/test";
import { accounts, conversationItem, customerSays, DIRECTOR, newCustomer, openConversation, runId, signIn } from "./helpers";

test.beforeAll(() => accounts());

test("read on one screen, read on the others, without reloading", async ({ page, browser }) => {
  const run = runId();
  const customer = newCustomer(run, "doc");
  await signIn(page, DIRECTOR.username);

  // Another screen of the shop, in a browser of its own.
  const otherContext = await browser.newContext();
  const other = await otherContext.newPage();
  await signIn(other, DIRECTOR.username);

  await customerSays(customer, `Shop ơi ${run}`);
  for (const screen of [page, other]) {
    await expect(conversationItem(screen, customer.id).getByTitle("1 tin chưa đọc", { exact: true })).toBeVisible();
  }

  await openConversation(page, customer.id);
  await expect(conversationItem(page, customer.id).getByTitle("Đã đọc", { exact: true })).toBeVisible();
  // Over the socket: no reload on the other screen.
  await expect(conversationItem(other, customer.id).getByTitle("Đã đọc", { exact: true })).toBeVisible();
  await expect(conversationItem(other, customer.id).getByTitle("1 tin chưa đọc", { exact: true })).toHaveCount(0);
  await otherContext.close();
});
