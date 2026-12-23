// Lịch hẹn: one made from the customer panel puts a ⏰ on its conversation and is listed in "Lịch hẹn"; it moves between the tabs when its time
// changes and when it is finished; one due is counted at the top of the conversation list until finished.
import { type APIRequestContext, expect, test } from "@playwright/test";
import { accounts, apiAs, CHANNEL, conversationItem, customerSays, DIRECTOR, newCustomer, openConversation, runId, signIn } from "./helpers";

const run = runId();
let api: APIRequestContext;
let me: number;

test.beforeAll(async () => {
  await accounts();
  api = await apiAs(DIRECTOR.username);
  const people: { items: { id: number; username: string }[] } = await (await api.get("/assignment/people")).json();
  me = people.items.find((p) => p.username === DIRECTOR.username)!.id;
});

test.afterAll(async () => {
  await api.dispose();
});

/** Its id once the message is stored (the webhook only queues it). */
async function conversationOf(customerId: string): Promise<number> {
  let id = 0;
  await expect
    .poll(async () => {
      const res = await api.get(`/conversations/search?channels=${CHANNEL}&q=${encodeURIComponent(customerId)}`);
      const { items } = (await res.json()) as { items?: { conversation: { id: number } }[] };
      id = items?.[0]?.conversation.id ?? 0;
      return id;
    })
    .toBeGreaterThan(0);
  return id;
}

test("made from the customer panel, it moves between the tabs", async ({ page }) => {
  const customer = newCustomer(run, "hen");
  const content = `Gọi lại báo giá ${run}`;
  await customerSays(customer, "Mai shop gọi lại em nhé");
  await signIn(page, DIRECTOR.username);
  await openConversation(page, customer.id);

  await page.getByRole("button", { name: "Tạo lịch hẹn" }).click();
  const form = page.getByRole("dialog", { name: "Thêm lịch hẹn", exact: true });
  await form.getByPlaceholder("Nhập nội dung lịch hẹn").fill(content);
  await form.getByRole("button", { name: "30 phút nữa" }).click();
  await expect(form.getByRole("button", { name: "30 phút nữa" })).toHaveAttribute("aria-pressed", "true");
  await expect(form.getByRole("button", { name: "15 phút nữa" })).toHaveAttribute("aria-pressed", "false");
  // The calendar shows the time chosen, and "Chọn" keeps it.
  const time = form.getByTitle("Thời gian");
  const shown = await time.innerText();
  await time.click();
  await page.getByRole("group", { name: "Lịch" }).getByRole("button", { name: "Chọn" }).click();
  await expect(time).toHaveText(shown);
  // The one writing it is told by default.
  await expect(form.getByTitle("Chọn người nhận thông báo")).toContainText(DIRECTOR.displayName);
  await form.getByRole("button", { name: "Tạo nhắc hẹn" }).click();
  await expect(form).toBeHidden();

  // The ⏰ on its conversation in the list.
  const row = conversationItem(page, customer.id);
  await expect(row).toContainText(content);
  await expect(row.getByLabel("Có lịch hẹn")).toBeVisible();

  await page.getByTitle("Lịch hẹn", { exact: true }).click();
  const list = page.getByRole("dialog", { name: "Danh sách lịch hẹn", exact: true });
  const item = list.getByRole("listitem").filter({ hasText: content });
  await expect(item).toContainText(customer.id);
  // In 30 minutes: not "Sắp diễn ra" (within 15) yet.
  await list.getByRole("tab", { name: /Sắp diễn ra/ }).click();
  await expect(item).toHaveCount(0);

  await list.getByRole("tab", { name: /Tất cả/ }).click();
  await item.getByRole("button", { name: "Sửa" }).click();
  const edit = page.getByRole("dialog", { name: "Sửa lịch hẹn", exact: true });
  await edit.getByRole("button", { name: "15 phút nữa" }).click();
  await edit.getByRole("button", { name: "Lưu thay đổi" }).click();
  await expect(edit).toBeHidden();
  await list.getByRole("tab", { name: /Sắp diễn ra/ }).click();
  await expect(item).toBeVisible();

  await item.getByRole("button", { name: "Hoàn thành" }).click();
  await expect(item).toHaveCount(0);
  await expect(row).not.toContainText(content);
  await list.getByRole("tab", { name: /Hoàn thành/ }).click();
  await expect(item).toHaveAttribute("data-status", "done");
  await expect(item).toHaveAttribute("title", new RegExp(`Hoàn thành bởi ${DIRECTOR.displayName}`));
});

test("one not finished is counted at the top of the list until finished", async ({ page }) => {
  const customer = newCustomer(run, "den-gio");
  const content = `Nhắc khách chuyển khoản ${run}`;
  // A connection left idle through the first test may have been closed by the API: start a new one.
  await api.dispose();
  api = await apiAs(DIRECTOR.username);
  await customerSays(customer, "Tối em chuyển khoản");
  const conversation = await conversationOf(customer.id);
  await signIn(page, DIRECTOR.username);

  // Now: due at once (the API allows a minute back).
  const made = await api.post(`/conversations/${conversation}/appointments?channels=${CHANNEL}`, {
    data: { content, remindAt: new Date().toISOString(), recipientIds: [me], repeat: "none", repeatUntil: null },
  });
  expect(made.status(), await made.text()).toBe(201);

  // "Lịch nhắc hẹn": the worker's event, or the next poll.
  const notice = page.getByRole("button", { name: /Lịch nhắc hẹn/ });
  await expect(notice).toContainText(/Bạn có \d+ lịch nhắc hẹn/, { timeout: 70_000 });
  await notice.click();

  // It opens the list; the overdue one opens its conversation.
  const list = page.getByRole("dialog", { name: "Danh sách lịch hẹn", exact: true });
  await expect(list.getByRole("tab", { name: /Tất cả/ })).toHaveAttribute("aria-selected", "true");
  await list.getByRole("tab", { name: /Quá hạn/ }).click();
  const item = list.getByRole("listitem").filter({ hasText: content });
  await item.getByRole("button", { name: "Mở hội thoại" }).click();
  await expect(list).toBeHidden();
  await expect(page.locator("header").getByText(customer.id, { exact: true })).toBeVisible();
  const row = conversationItem(page, customer.id);
  await expect(row).toContainText(content);

  // Finished: no longer due, and its ⏰ goes.
  await page.getByTitle("Lịch hẹn", { exact: true }).click();
  await list.getByRole("tab", { name: /Quá hạn/ }).click();
  await item.getByRole("button", { name: "Hoàn thành" }).click();
  await expect(item).toHaveCount(0);
  await list.getByRole("button", { name: "Đóng" }).click();
  await expect(row).not.toContainText(content);
});
