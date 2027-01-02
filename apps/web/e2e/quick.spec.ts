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

// A 1x1 PNG: the API checks what an uploaded picture is by its bytes.
const PIXEL = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
  "base64",
);

test("a keyword put in after a picture was picked keeps the picture", async ({ page }) => {
  const made = `Ảnh và tên ${run}`;
  const { items } = (await (await api.get("/quick-message-groups")).json()) as {
    items: { id: number; name: string; messages: { id: number; title: string; content: string; attachments: unknown[] }[] }[];
  };
  const name = items.find((g) => g.id === group.id)!.name;

  await signIn(page, DIRECTOR.username);
  await page.goto("/settings/quick-messages");
  await page.getByRole("button", { name, exact: true }).click();
  await page.getByRole("button", { name: "Thêm mới" }).click();
  await page.getByRole("button", { name: "Tạo tin nhắn" }).click();
  const dialog = page.getByRole("dialog", { name: "Thêm tin nhắn nhanh" });
  await dialog.getByPlaceholder("Tiêu đề").fill(made);
  await dialog.getByPlaceholder("Nội dung tin nhắn 1").fill("Chào ");
  // The picture last, then the keyword without typing again: the case that dropped the picture.
  await dialog.locator("input[type=file][accept*='image']").setInputFiles({ name: "anh.png", mimeType: "image/png", buffer: PIXEL });
  await expect(dialog.getByRole("img", { name: "anh.png" })).toHaveCount(1);
  await dialog.getByRole("button", { name: "{FULL_NAME}" }).click();
  await expect(dialog.getByPlaceholder("Nội dung tin nhắn 1")).toHaveValue("Chào {FULL_NAME}");
  await expect(dialog.getByRole("img", { name: "anh.png" })).toHaveCount(1);
  await dialog.getByRole("button", { name: "Lưu" }).click();
  await expect(dialog).toBeHidden();

  const after = (await (await api.get("/quick-message-groups")).json()) as { items: typeof items };
  const saved = after.items.find((g) => g.id === group.id)!.messages.find((m) => m.title === made);
  expect(saved, "the message was saved").toBeTruthy();
  await api.post("/quick-messages/delete", { data: { ids: [saved!.id] } });
  expect(saved!.content).toBe("Chào {FULL_NAME}");
  expect(saved!.attachments).toHaveLength(1);
});
