// Ghim hội thoại, Tắt thông báo, Chưa trả lời and Tìm tin nhắn: a pin keeps the conversation first, a mute takes it
// out of the unread count, a reply takes it out of "Chưa trả lời", a search result shows the message in the chat.
import { type APIRequestContext, expect, type Page, test } from "@playwright/test";
import { accounts, apiAs, CHANNEL, composer, conversationItem, customerSays, DIRECTOR, newCustomer, openConversation, runId, signIn } from "./helpers";

test.beforeAll(() => accounts());

const action = (page: Page, name: string) => page.getByRole("button", { name, exact: true });

/** The stored id of a customer's conversation, as the list API gives it. */
async function conversationId(api: APIRequestContext, external: string) {
  let id = 0;
  await expect
    .poll(async () => {
      const res = await api.get(`/conversations?channels=${CHANNEL}`);
      const { items } = (await res.json()) as { items: { id: number; externalConversationId: string }[] };
      id = items.find((c) => c.externalConversationId === external)?.id ?? 0;
      return id;
    })
    .toBeGreaterThan(0);
  return id;
}

const unreadCount = async (api: APIRequestContext) =>
  ((await (await api.get(`/conversations/unread-count?channels=${CHANNEL}`)).json()) as { count: number }).count;

test("a pin keeps the conversation first and a mute takes it out of the unread count, for that person only", async ({ page }) => {
  const run = runId();
  const pinned = newCustomer(run, "ghim");
  const newer = newCustomer(run, "moi-hon");
  await customerSays(pinned, "Shop ơi em hỏi chút");
  const api = await apiAs(DIRECTOR.username);
  const id = await conversationId(api, pinned.conversation);
  try {
    await signIn(page, DIRECTOR.username);
    await openConversation(page, pinned.id);

    await action(page, "Ghim hội thoại").click();
    await expect(action(page, "Bỏ ghim")).toBeVisible();
    await expect(conversationItem(page, pinned.id).getByLabel("Đã ghim")).toBeVisible();
    // A newer conversation comes in below it.
    await customerSays(newer, "Còn hàng không shop?");
    await expect(conversationItem(page, newer.id)).toBeVisible();
    const list = page.getByRole("button", { name: new RegExp(`${run}-`) });
    await expect(list.first()).toContainText(pinned.id);
    // After a reload too: the pins are the server's.
    await page.reload();
    await expect(conversationItem(page, pinned.id).getByLabel("Đã ghim")).toBeVisible();
    await expect(list.first()).toContainText(pinned.id);

    await openConversation(page, pinned.id);
    await action(page, "Tắt thông báo").click();
    await expect(action(page, "Bật thông báo")).toBeVisible();
    await expect(conversationItem(page, pinned.id).getByLabel("Đã tắt thông báo")).toBeVisible();

    // Away from it, the customer writes: unread, but not counted for this person.
    await openConversation(page, newer.id);
    const before = await unreadCount(api);
    await customerSays(pinned, "Shop trả lời em với");
    await expect(conversationItem(page, pinned.id)).toContainText("Shop trả lời em với");
    expect(await unreadCount(api)).toBe(before);
    // Turned back on, it counts again.
    const unmuted = await api.delete(`/conversations/${id}/mute`);
    expect(unmuted.status()).toBe(204);
    await expect.poll(() => unreadCount(api)).toBe(before + 1);

    await openConversation(page, pinned.id);
    await action(page, "Bỏ ghim").click();
    await expect(action(page, "Ghim hội thoại")).toBeVisible();
    await expect(conversationItem(page, pinned.id).getByLabel("Đã ghim")).toHaveCount(0);
  } finally {
    await api.delete(`/conversations/${id}/pin`);
    await api.delete(`/conversations/${id}/mute`);
    await api.dispose();
  }
});

test("'Chưa trả lời' keeps the conversations whose last message is the customer's", async ({ page }) => {
  const run = runId();
  const waiting = newCustomer(run, "cho-tra-loi");
  const answered = newCustomer(run, "da-tra-loi");
  await customerSays(answered, "Shop có giao tận nơi không?");
  await customerSays(waiting, "Giá bao nhiêu vậy shop?");
  await signIn(page, DIRECTOR.username);

  await openConversation(page, answered.id);
  await composer(page).fill("Dạ có ạ");
  await composer(page).press("Enter");
  await expect(composer(page)).toHaveValue("");

  await page.getByTitle("Chưa trả lời").click();
  await expect(page.getByText("Đang lọc:").locator("..")).toContainText("Chưa trả lời");
  await expect(conversationItem(page, waiting.id)).toBeVisible();
  await expect(conversationItem(page, answered.id)).toHaveCount(0);

  // The customer writes again: waiting once more.
  await customerSays(answered, "Phí ship bao nhiêu ạ?");
  await expect(conversationItem(page, answered.id)).toBeVisible();

  await page.getByRole("button", { name: "Bỏ lọc" }).click();
  await expect(page.getByText("Đang lọc:")).toHaveCount(0);
});

test("'Tìm tin nhắn' finds a message of the open conversation without accents and shows it in the chat", async ({ page }) => {
  const run = runId();
  const customer = newCustomer(run, "tim-tin");
  const wanted = `Em muốn đổi ốp lưng màu xanh ${run}`;
  await customerSays(customer, wanted);
  await customerSays(customer, "Còn màu đỏ không?");
  await customerSays(customer, "Thôi để em suy nghĩ");
  await signIn(page, DIRECTOR.username);
  await openConversation(page, customer.id);

  await action(page, "Tìm tin nhắn").click();
  const box = page.getByLabel("Tìm tin nhắn trong hội thoại");
  await box.fill(`op lung mau xanh ${run}`);
  const results = page.getByRole("list", { name: "Kết quả tìm tin nhắn" });
  await expect(results.getByRole("button")).toHaveCount(1);
  await expect(results).toContainText(wanted);
  await results.getByRole("button").click();
  // Lit up for a moment (an animation on the message, see ChatPanel).
  const found = page.locator("div.group", { hasText: wanted }).first();
  await expect.poll(() => found.evaluate((e) => e.getAnimations().length)).toBeGreaterThan(0);

  await box.fill(`không-có-${run}`);
  await expect(page.getByText("Không tìm thấy tin nhắn nào")).toBeVisible();
  await box.press("Escape");
  await expect(box).toHaveCount(0);
});
