// The chat (ADR-009, ADR-020): a customer's message shows at once, the agent answers, the reply goes through the
// mock platform and comes back as sent, received, seen; a refused reply can be dismissed; quotes; drafts.
import { expect, type Page, test } from "@playwright/test";
import {
  accounts,
  composer,
  conversationItem,
  customerSays,
  DIRECTOR,
  newCustomer,
  openConversation,
  runId,
  signIn,
} from "./helpers";

test.beforeAll(() => accounts());

let run: string;
test.beforeEach(async ({ page }) => {
  run = runId();
  await signIn(page, DIRECTOR.username);
});

/** The bubble of a message, found by its text. */
const bubble = (page: Page, text: string) => page.locator("[id^='oa-test-001:']").filter({ hasText: text }).last();

test("a customer's message shows in the list at once and opens", async ({ page }) => {
  const customer = newCustomer(run, "an");
  await customerSays(customer, `Cho em hỏi giá iPhone ${run}`);
  // Realtime: no reload.
  await expect(conversationItem(page, customer.id)).toContainText(`Cho em hỏi giá iPhone ${run}`);
  await openConversation(page, customer.id);
  await expect(bubble(page, `Cho em hỏi giá iPhone ${run}`)).toBeVisible();
  // Once stored, the message is marked so.
  await expect(bubble(page, `Cho em hỏi giá iPhone ${run}`).getByLabel("Đã lưu")).toBeAttached();
});

test("the agent's reply is sent, then received and seen by the customer", async ({ page }) => {
  const customer = newCustomer(run, "binh");
  await customerSays(customer, "Còn hàng không shop?");
  await openConversation(page, customer.id);
  const text = `Dạ còn ạ ${run}`;
  await composer(page).fill(text);
  await composer(page).press("Enter");
  await expect(composer(page)).toHaveValue("");
  const reply = bubble(page, text);
  await expect(reply).toBeVisible();
  // The mock platform tells "received" after 1 s and "seen" after 4 s (start-all.ps1).
  await expect(reply.getByText(/Đã (gửi|nhận|xem) \d/)).toBeVisible();
  await expect(reply.getByText(/Đã xem \d/)).toBeVisible({ timeout: 20_000 });
  // The list shows the page answered.
  await expect(conversationItem(page, customer.id)).toContainText(text);
});

test("Shift+Enter adds a line instead of sending", async ({ page }) => {
  const customer = newCustomer(run, "cuong");
  await customerSays(customer, "Alo");
  await openConversation(page, customer.id);
  await composer(page).fill("Dòng một");
  await composer(page).press("Shift+Enter");
  await composer(page).pressSequentially("Dòng hai");
  await expect(composer(page)).toHaveValue("Dòng một\nDòng hai");
  await composer(page).press("Enter");
  await expect(bubble(page, "Dòng hai")).toContainText("Dòng một");
});

test("a reply the platform refuses shows 'Gửi lỗi', and can be dismissed", async ({ page }) => {
  const customer = newCustomer(run, "dung");
  await customerSays(customer, "Shop ơi");
  await openConversation(page, customer.id);
  // The mock platform refuses any reply containing #reject (400).
  const text = `Tin này bị từ chối #reject ${run}`;
  await composer(page).fill(text);
  await composer(page).press("Enter");
  const reply = bubble(page, text);
  await expect(reply.getByText("Gửi lỗi")).toBeVisible({ timeout: 30_000 });
  await expect(reply.getByRole("button", { name: "Thử lại" })).toBeVisible();
  await reply.getByRole("button", { name: "Bỏ qua" }).click();
  await expect(reply.getByText("Đã bỏ qua")).toBeVisible();
});

test("quoting a customer's message: the reply carries the quote", async ({ page }) => {
  const customer = newCustomer(run, "ha");
  const asked = `Máy này bảo hành bao lâu ${run}`;
  await customerSays(customer, asked);
  await openConversation(page, customer.id);
  const question = bubble(page, asked);
  await expect(question.getByLabel("Đã lưu")).toBeAttached();
  await question.hover();
  await question.getByRole("button", { name: "Trả lời tin này" }).click();
  // The quote shows above the input until sent.
  await expect(page.getByTitle("Bỏ trích dẫn (Esc)")).toBeVisible();
  const answer = `Dạ 12 tháng ạ ${run}`;
  await composer(page).fill(answer);
  await composer(page).press("Enter");
  await expect(page.getByTitle("Bỏ trích dẫn (Esc)")).toBeHidden();
  const reply = bubble(page, answer);
  await expect(reply).toContainText(asked);
  await expect(reply.getByText(/Đã (gửi|nhận|xem) \d/)).toBeVisible({ timeout: 20_000 });
});

test("a draft stays when the agent goes to another conversation and back", async ({ page }) => {
  const first = newCustomer(run, "lan");
  const second = newCustomer(run, "nam");
  await customerSays(first, "Tin của Lan");
  await customerSays(second, "Tin của Nam");
  await openConversation(page, first.id);
  await composer(page).fill("Chưa gửi, để đó");
  await openConversation(page, second.id);
  await expect(composer(page)).toHaveValue("");
  await openConversation(page, first.id);
  await expect(composer(page)).toHaveValue("Chưa gửi, để đó");
});

test("a draft stays after a reload, and goes once sent", async ({ page }) => {
  const customer = newCustomer(run, "hoa");
  await customerSays(customer, "Tin của Hoa");
  await openConversation(page, customer.id);
  await composer(page).fill(`Viết dở ${run}`);
  await page.reload();
  await openConversation(page, customer.id);
  await expect(composer(page)).toHaveValue(`Viết dở ${run}`);

  await composer(page).press("Enter");
  await expect(bubble(page, `Viết dở ${run}`)).toBeVisible();
  await page.reload();
  await openConversation(page, customer.id);
  await expect(composer(page)).toHaveValue("");
});
