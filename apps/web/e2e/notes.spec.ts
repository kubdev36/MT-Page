// Internal notes: saved with Enter, kept after a reload, never sent to the customer, and deleted after a confirmation.
import { expect, test } from "@playwright/test";
import { accounts, customerSays, DIRECTOR, newCustomer, openConversation, runId, signIn } from "./helpers";

test.beforeAll(() => accounts());

test("a note is saved, stays after a reload, is not sent, and can be deleted", async ({ page }) => {
  const run = runId();
  const customer = newCustomer(run, "ghi-chu");
  const text = `Khách hẹn chiều mai qua lấy máy ${run}`;
  await customerSays(customer, "Mai em qua nha");
  await signIn(page, DIRECTOR.username);
  await openConversation(page, customer.id);

  const input = page.getByLabel("Ghi chú", { exact: true });
  await input.fill(text);
  await input.press("Enter");
  const note = page.getByRole("listitem").filter({ hasText: text });
  await expect(note).toBeVisible();
  await expect(input).toHaveValue("");
  await expect(note).toContainText(DIRECTOR.displayName);
  // Internal: not a message of the chat.
  await expect(page.locator("[id^='oa-test-001:']").filter({ hasText: text })).toHaveCount(0);

  await page.reload();
  await openConversation(page, customer.id);
  await expect(note).toBeVisible();

  await note.hover();
  await note.getByTitle("Xóa ghi chú").click();
  await expect(note).toContainText("Xóa ghi chú này?");
  await note.getByRole("button", { name: "Xóa", exact: true }).click();
  await expect(note).toHaveCount(0);
  await page.reload();
  await openConversation(page, customer.id);
  await expect(page.getByText(text)).toHaveCount(0);
});
