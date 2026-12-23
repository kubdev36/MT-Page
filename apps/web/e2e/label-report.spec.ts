// Báo cáo > Nhãn hội thoại: a label put on, taken off and put on again counts once in "Nhãn hội thoại" and three
// times in "Lịch sử gắn gỡ nhãn" (2 added, 1 removed); an agent without the right is told so. The label is made
// through the API for the run and deleted after.
import { type APIRequestContext, expect, type Page, test } from "@playwright/test";
import { accounts, AGENT, apiAs, CHANNEL, customerSays, DIRECTOR, groupOfChannel, newCustomer, openConversation, runId, signIn } from "./helpers";

const run = runId();
const name = `E2E báo cáo ${run}`;
let api: APIRequestContext;
let group: { id: number; made: boolean };
let labelId: number;

test.beforeAll(async () => {
  await accounts();
  api = await apiAs(DIRECTOR.username);
  group = await groupOfChannel(api, "label-groups", run);
  const res = await api.post(`/label-groups/${group.id}/labels`, {
    data: { name, shortcut: null, background: "#bbf7d0", color: "#14532d", enabled: true },
  });
  expect(res.ok(), await res.text()).toBeTruthy();
  labelId = ((await res.json()) as { id: number }).id;
});

test.afterAll(async () => {
  await api.post("/labels/delete", { data: { ids: [labelId] } });
  if (group.made) await api.delete(`/label-groups/${group.id}`);
  await api.dispose();
});

/** The report of the test page, today. */
async function openReport(page: Page) {
  await page.goto("/reports/labels");
  await page.getByRole("button", { name: "Theo từng page" }).click();
  await page.getByRole("combobox").selectOption(CHANNEL);
  await page.getByRole("button", { name: "Lọc" }).click();
}

test("a label counts once where it is, and each add and remove in the history", async ({ page }) => {
  const customer = newCustomer(run, "bao-cao");
  await customerSays(customer, "Em muốn hỏi giá");
  await signIn(page, DIRECTOR.username);
  await openConversation(page, customer.id);
  const label = page.getByRole("button", { name, exact: true });
  for (const pressed of ["true", "false", "true"]) {
    await label.click();
    await expect(label).toHaveAttribute("aria-pressed", pressed);
  }

  await openReport(page);
  const row = page.getByRole("row").filter({ hasText: name });
  // Tổng, then today's column (the last one: the range ends today).
  await expect(row.locator("td").nth(1)).toHaveText("1");
  await expect(row.locator("td").last()).toHaveText("1");

  await page.getByRole("button", { name: "Lịch sử gắn gỡ nhãn" }).click();
  await expect(row.locator("td").nth(1).locator("b")).toHaveText("3");
  await expect(row.locator("td").nth(1).getByTitle("Số lần gắn")).toHaveText("2");
  await expect(row.locator("td").nth(1).getByTitle("Số lần gỡ")).toHaveText("1");

  // "Tùy chỉnh hiển thị": every day hidden, Chi tiết nhãn and Tổng stay.
  await page.getByTitle("Tùy chỉnh hiển thị").click();
  await page.getByRole("checkbox", { name: "Chọn tất cả" }).uncheck();
  await page.getByRole("button", { name: "Lưu" }).click();
  await expect(page.getByRole("columnheader")).toHaveText(["Chi tiết nhãn", "Tổng"]);

  // "Chọn tags": only that label.
  await page.getByRole("button", { name: "Chọn tags" }).click();
  await page.getByRole("checkbox", { name }).check();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("row")).toHaveCount(2);
});

test("an agent without the right is told so", async ({ page }) => {
  await signIn(page, AGENT.username);
  await page.goto("/reports/labels");
  await expect(page.getByText("Nhóm quyền của bạn không được xem báo cáo nhãn hội thoại.")).toBeVisible();
});
