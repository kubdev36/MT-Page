// Labels: a label of the channel is put on a conversation with a click, stays after a reload, and the list
// can be filtered by it. The label is made through the API for the run and deleted after.
import { type APIRequestContext, expect, test } from "@playwright/test";
import {
  accounts,
  apiAs,
  conversationItem,
  customerSays,
  DIRECTOR,
  groupOfChannel,
  newCustomer,
  openConversation,
  runId,
  signIn,
} from "./helpers";

const run = runId();
const name = `E2E nhãn ${run}`;
let api: APIRequestContext;
let group: { id: number; made: boolean };
let labelId: number;

test.beforeAll(async () => {
  await accounts();
  api = await apiAs(DIRECTOR.username);
  group = await groupOfChannel(api, "label-groups", run);
  const res = await api.post(`/label-groups/${group.id}/labels`, {
    data: { name, shortcut: null, background: "#fde68a", color: "#7c2d12", enabled: true },
  });
  expect(res.ok(), await res.text()).toBeTruthy();
  labelId = ((await res.json()) as { id: number }).id;
});

test.afterAll(async () => {
  await api.post("/labels/delete", { data: { ids: [labelId] } });
  if (group.made) await api.delete(`/label-groups/${group.id}`);
  await api.dispose();
});

test("a label goes on with a click, stays after a reload, and filters the list", async ({ page }) => {
  const tagged = newCustomer(run, "gan-nhan");
  const other = newCustomer(run, "khong-nhan");
  await customerSays(tagged, "Em muốn đặt cọc");
  await customerSays(other, "Em chỉ hỏi thôi");
  await signIn(page, DIRECTOR.username);

  await openConversation(page, tagged.id);
  const label = page.getByRole("button", { name, exact: true });
  await expect(label).toHaveAttribute("aria-pressed", "false");
  await label.click();
  await expect(label).toHaveAttribute("aria-pressed", "true");
  // The list shows it too.
  await expect(conversationItem(page, tagged.id)).toContainText(name);

  // Stored, not only on screen.
  await page.reload();
  await openConversation(page, tagged.id);
  await expect(page.getByRole("button", { name, exact: true })).toHaveAttribute("aria-pressed", "true");

  // Filtered by it: the one without it goes away.
  await expect(conversationItem(page, other.id)).toBeVisible();
  await page.getByRole("button", { name: "Lọc theo nhãn" }).click();
  const dialog = page.getByRole("dialog", { name: "Lọc hội thoại theo nhãn" });
  await dialog.getByRole("checkbox", { name }).click();
  // Nothing changes before "Xác nhận".
  await expect(conversationItem(page, other.id)).toBeVisible();
  await dialog.getByRole("button", { name: "Xác nhận" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText("Đang lọc:")).toBeVisible();
  await expect(conversationItem(page, tagged.id)).toBeVisible();
  await expect(conversationItem(page, other.id)).toHaveCount(0);

  // A second click takes it off.
  await page.getByRole("button", { name: "Bỏ lọc" }).click();
  await openConversation(page, tagged.id);
  await page.getByRole("button", { name, exact: true }).click();
  await expect(page.getByRole("button", { name, exact: true })).toHaveAttribute("aria-pressed", "false");
});
