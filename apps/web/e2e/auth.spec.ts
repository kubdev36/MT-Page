// Đăng nhập (ADR-027): wrong password refused, the inbox after signing in, back where the person wanted to go,
// signing out.
import { expect, test } from "@playwright/test";
import { accounts, DIRECTOR, PASSWORD, signIn } from "./helpers";

test.beforeAll(() => accounts());

test("a wrong password is refused and the field emptied", async ({ page }) => {
  await page.goto("/login");
  await page.getByLabel("Tên đăng nhập").fill(DIRECTOR.username);
  await page.getByLabel("Mật khẩu", { exact: true }).fill("not-the-password");
  await page.getByRole("button", { name: "Đăng nhập" }).click();
  await expect(page.getByRole("alert")).toBeVisible();
  await expect(page.getByLabel("Mật khẩu", { exact: true })).toHaveValue("");
  await expect(page).toHaveURL(/\/login/);
});

test("signed out, a page sends to the login, then back to it", async ({ page }) => {
  await page.goto("/settings/labels");
  await expect(page).toHaveURL(/\/login\?next=%2Fsettings%2Flabels/);
  await page.getByLabel("Tên đăng nhập").fill(DIRECTOR.username);
  await page.getByLabel("Mật khẩu", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Đăng nhập" }).click();
  await expect(page).toHaveURL(/\/settings\/labels$/);
});

test("signing in opens the inbox; signing out goes back to the login page", async ({ page }) => {
  await signIn(page, DIRECTOR.username);
  await expect(page.getByPlaceholder(/Tìm/).first()).toBeVisible();
  await page.getByRole("button", { name: new RegExp(DIRECTOR.username) }).click();
  await page.getByText("Đăng xuất").click();
  await expect(page).toHaveURL(/\/login/);
  // The session is gone: the inbox asks again.
  await page.goto("/");
  await expect(page).toHaveURL(/\/login/);
});
