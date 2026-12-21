// Search in the list: by customer and by what was written, also in an older message than the last one.
import { expect, test } from "@playwright/test";
import { accounts, conversationItem, customerSays, DIRECTOR, newCustomer, runId, signIn } from "./helpers";

test.beforeAll(() => accounts());

test("the list finds a conversation by an older message, and says when nothing matches", async ({ page }) => {
  const run = runId();
  const wanted = newCustomer(run, "tim-thay");
  const other = newCustomer(run, "khac");
  await customerSays(wanted, `Em cần thay màn hình ${run}xyz`);
  // Not the last message any more: only the server's search finds it.
  await customerSays(wanted, "Bao lâu thì xong ạ?");
  await customerSays(other, "Còn ốp lưng không?");
  await signIn(page, DIRECTOR.username);
  await expect(conversationItem(page, other.id)).toBeVisible();

  const box = page.getByPlaceholder("Tìm khách, nội dung chat");
  await box.fill(`màn hình ${run}xyz`);
  await expect(conversationItem(page, wanted.id)).toBeVisible();
  await expect(conversationItem(page, other.id)).toHaveCount(0);

  // By the customer.
  await box.fill(other.id);
  await expect(conversationItem(page, other.id)).toBeVisible();
  await expect(conversationItem(page, wanted.id)).toHaveCount(0);

  await box.fill(`không-có-${run}-đâu`);
  await expect(page.getByText("Không tìm thấy")).toBeVisible();

  await box.press("Escape");
  await expect(box).toHaveValue("");
  await expect(conversationItem(page, wanted.id)).toBeVisible();
  await expect(conversationItem(page, other.id)).toBeVisible();
});
