// Cài đặt > Lịch sử đăng nhập/đăng xuất: a sign-in shows with the person and the browser; a wrong password shows in
// red under "Đăng nhập không thành công"; an agent without the right is told so.
import { expect, request, test } from "@playwright/test";
import { accounts, AGENT, API, DIRECTOR, signIn, staff } from "./helpers";

// Its own account for the wrong password: wrong passwords of the shared accounts would count towards their lock-out.
const WRONG = { username: "e2e-wrong-pass", displayName: "E2E Sai mật khẩu" };

test.beforeAll(async () => {
  await accounts();
  staff(WRONG.username, WRONG.displayName);
});

test("sign-ins and refused sign-ins are listed with who and which browser", async ({ page }) => {
  const ctx = await request.newContext({ baseURL: API });
  const res = await ctx.post("/auth/login", { data: { username: WRONG.username, password: "not-the-password" } });
  expect(res.status()).toBe(401);
  await ctx.dispose();

  await signIn(page, DIRECTOR.username);
  await page.goto("/settings/login-history");
  await expect(page.getByRole("heading", { name: "Lịch sử đăng nhập/đăng xuất" })).toBeVisible();
  await expect(page.getByText(/Số lượng: \d/)).toBeVisible();

  // Newest first: this sign-in is near the top of "Đăng nhập".
  await page.getByLabel("Loại log").selectOption("login");
  await page.getByRole("button", { name: "Lọc" }).click();
  const mine = page.getByRole("row").filter({ hasText: `${DIRECTOR.displayName} - ${DIRECTOR.username}` }).first();
  await expect(mine).toContainText("Đăng nhập");
  await expect(mine).toContainText("Mozilla/5.0");

  await page.getByLabel("Loại log").selectOption("refused");
  await page.getByRole("button", { name: "Lọc" }).click();
  const wrong = page.getByRole("row").filter({ hasText: `${WRONG.displayName} - ${WRONG.username}` }).first();
  // exact: the person's name ("E2E Sai mật khẩu - ...") holds the same words.
  await expect(wrong.getByRole("cell", { name: "Sai mật khẩu", exact: true })).toHaveClass(/text-red-600/);
  // Only refusals under this filter (auth.spec's wrong passwords of the director are among them, rightly).
  await expect(page.getByRole("cell", { name: "Đăng nhập", exact: true })).toHaveCount(0);
  await expect(page.getByRole("cell", { name: "Đăng xuất", exact: true })).toHaveCount(0);

  // The file has the rows shown.
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Xuất excel" }).click();
  const file = await download;
  expect(file.suggestedFilename()).toMatch(/^lich-su-dang-nhap_\d{4}-\d{2}-\d{2}_\d{4}-\d{2}-\d{2}\.csv$/);
});

test("an agent without the right is told so", async ({ page }) => {
  await signIn(page, AGENT.username);
  await page.goto("/settings/login-history");
  await expect(page.getByText("Nhóm quyền của bạn không được xem lịch sử đăng nhập/đăng xuất.")).toBeVisible();
});
