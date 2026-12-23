// Báo cáo nhân viên: a reply to a customer counts for the person who wrote it, with a response time; the Chia hội
// thoại tab has its columns; "Tùy chỉnh hiển thị" hides them; an agent without the right is told so.
import { expect, type Page, test } from "@playwright/test";
import { accounts, AGENT, CHANNEL, composer, customerSays, DIRECTOR, newCustomer, openConversation, runId, signIn } from "./helpers";

const run = runId();

test.beforeAll(() => accounts());

/** The report of the test page only, this month. */
async function openReport(page: Page) {
  await page.goto("/reports/staff");
  await page.getByRole("button", { name: /pages đã chọn|Chưa chọn page/ }).click();
  await page.getByRole("checkbox", { name: "Tất cả" }).uncheck();
  await page.getByRole("checkbox", { name: CHANNEL }).check();
  await page.keyboard.press("Escape");
  await page.getByRole("button", { name: "Lọc" }).click();
}

test("a reply counts for who wrote it, with how long the customer waited", async ({ page }) => {
  const customer = newCustomer(run, "bao-cao-nv");
  await customerSays(customer, "Shop ơi còn hàng không");
  await signIn(page, DIRECTOR.username);
  await openConversation(page, customer.id);
  await composer(page).fill("Dạ còn ạ");
  await composer(page).press("Enter");
  await expect(composer(page)).toHaveValue("");

  await openReport(page);
  const total = page.getByRole("row").filter({ has: page.getByRole("cell", { name: "Tổng", exact: true }) });
  await expect(total).toBeVisible();
  const mine = page.getByRole("row").filter({ hasText: DIRECTOR.displayName });
  // Nhắn tin, then Thời gian phản hồi trung bình.
  await expect(mine.locator("td").nth(1)).toHaveText(/^\d+$/);
  await expect(mine.locator("td").nth(2)).toHaveText(/giây|phút|giờ|ngày/);
  await expect(page.getByRole("heading", { name: "Biểu đồ chăm sóc theo nhân viên" })).toBeVisible();
  await expect(page.getByRole("img", { name: "Tỉ lệ phản hồi của nhân viên" })).toBeVisible();

  // "Tùy chỉnh hiển thị": every column hidden, Nhân viên stays.
  await page.getByTitle("Tùy chỉnh hiển thị").click();
  await page.getByRole("checkbox", { name: "Bỏ chọn tất cả" }).uncheck();
  await page.getByRole("button", { name: "Lưu" }).click();
  await expect(page.getByRole("columnheader")).toHaveText(["Nhân viên"]);

  await page.getByRole("button", { name: "Chia hội thoại", exact: true }).click();
  await expect(page.getByRole("columnheader", { name: "Số hội thoại được chia [1]" })).toBeVisible();
  await expect(page.getByRole("columnheader", { name: "Tỉ lệ xử lí hội thoại [4] = [2] / [1]" })).toBeVisible();
});

test("an agent without the right is told so", async ({ page }) => {
  await signIn(page, AGENT.username);
  await page.goto("/reports/staff");
  await expect(page.getByText("Nhóm quyền của bạn không được xem báo cáo nhân viên.")).toBeVisible();
});
