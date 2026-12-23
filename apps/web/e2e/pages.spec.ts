// Chọn các pages cần quản lý: reached from the account menu (Chọn lại page), at least one page, back where the
// person was with the pages chosen.
import { expect, test } from "@playwright/test";
import {
  accounts,
  AGENT,
  apiAs,
  CHANNEL,
  customerSays,
  DIRECTOR,
  newCustomer,
  PASSWORD,
  runId,
  signIn,
  staff,
  worksOnEveryPage,
} from "./helpers";

test.beforeAll(async () => {
  await accounts();
});

// The next files expect every page.
test.afterAll(async () => {
  await accounts();
  await worksOnEveryPage(DIRECTOR.username);
});

test("choosing the pages again from the account menu", async ({ page }) => {
  await signIn(page, DIRECTOR.username);
  await page.getByRole("button", { name: new RegExp(DIRECTOR.username) }).click();
  await page.getByText("Chọn lại page").click();
  await expect(page).toHaveURL((url) => url.pathname === "/pages");
  await expect(page.getByRole("heading", { name: "Chọn các pages cần quản lý" })).toBeVisible();

  const all = page.getByLabel("Chọn tất cả");
  const go = page.getByRole("button", { name: "Truy cập" });
  // Every page was chosen: none is not allowed.
  await expect(all).toBeChecked();
  await all.uncheck();
  await expect(go).toBeDisabled();

  // Only the test page; the platform column counts it.
  await expect(page.getByRole("navigation", { name: "Nền tảng" }).getByRole("button", { name: /Zalo OA/ })).toBeVisible();
  await page.getByRole("listitem").filter({ hasText: CHANNEL }).getByRole("checkbox").check();
  await expect(page.getByText(/Đã chọn 1\//)).toBeVisible();
  await go.click();
  await expect(page).toHaveURL((url) => url.pathname === "/");

  // The inbox has that page only.
  const select = page.locator("header select").first();
  await expect(select.locator("option")).toHaveCount(2);

  // And it is kept: the chooser shows it chosen next time.
  await page.goto("/pages");
  await expect(page.getByRole("listitem").filter({ hasText: CHANNEL }).getByRole("checkbox")).toBeChecked();
  await expect(all).not.toBeChecked();
});

test("someone who has chosen no page yet is sent to choose, once, then reaches the inbox", async ({ page }) => {
  // A new account each run: one that has chosen cannot go back to none.
  const fresh = staff(`e2e-new-${runId()}`, "E2E Mới");
  await page.goto("/login");
  await page.getByLabel("Tên đăng nhập").fill(fresh.username);
  await page.getByLabel("Mật khẩu", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Đăng nhập" }).click();
  await expect(page).toHaveURL((url) => url.pathname === "/pages");
  await expect(page.getByRole("button", { name: "Truy cập" })).toBeDisabled();
  // It stays there (it once sent itself to /pages?next=/pages, again and again).
  await page.waitForTimeout(1500);
  expect(new URL(page.url()).search).toBe("");
  await page.getByLabel("Chọn tất cả").check();
  await page.getByRole("button", { name: "Truy cập" }).click();
  await expect(page).toHaveURL((url) => url.pathname === "/");
  await expect(page.getByPlaceholder(/Tìm/).first()).toBeVisible();
});


test("Phân quyền page: the director gives the agent one page, and the agent works on that one only", async ({ page }) => {
  await signIn(page, DIRECTOR.username);
  await page.goto("/settings/staff");
  await page.getByRole("button", { name: `Pages quản lý của ${AGENT.displayName}` }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByLabel("Chỉ các page được chọn").check();
  for (const other of ["oa-test-002", "oa-test-003"]) await dialog.getByLabel(other, { exact: true }).uncheck();
  await expect(dialog.getByLabel(CHANNEL, { exact: true })).toBeChecked();
  await dialog.getByRole("button", { name: "Lưu" }).click();
  await expect(dialog).toBeHidden();

  // A new session of the agent (none cached): only that page, and another one is refused, not only hidden.
  const agent = await apiAs(AGENT.username);
  const list = (await (await agent.get("/pages")).json()) as { pages: { id: string }[] };
  expect(list.pages.map((p) => p.id)).toEqual([CHANNEL]);
  expect((await agent.get("/conversations?channels=oa-test-002&limit=1")).status()).toBe(403);
  expect((await agent.get(`/conversations?channels=${CHANNEL}&limit=1`)).status()).toBe(200);
  const chosen = await agent.put("/pages/selection", { data: { channels: ["oa-test-002"] } });
  expect(chosen.status()).toBe(400);
  await agent.dispose();

  // The staff list shows it.
  await expect(page.getByRole("button", { name: `Pages quản lý của ${AGENT.displayName}` })).toHaveAttribute(
    "title",
    `${CHANNEL}. Bấm để sửa.`,
  );
});

test("a page taken away while the agent has the inbox open: the app goes on with the pages left", async ({ page }) => {
  await accounts();
  const customer = newCustomer(runId(), "go-page");
  await customerSays(customer, "Còn hàng không ạ");
  await signIn(page, AGENT.username);
  const pagesInMenu = page.locator("header select").first().locator("option");
  await expect(pagesInMenu).toHaveCount(4); // Tất cả kênh + 3 pages

  // From 3 pages to 1, while the tab still sends the 3.
  const director = await apiAs(DIRECTOR.username);
  const access = await director.put(`/staff/${AGENT.username}`, { data: { pageAccess: { all: false, channels: [CHANNEL] } } });
  expect(access.status(), await access.text()).toBe(204);
  await director.dispose();
  await page.waitForTimeout(6_000); // the session cache (SESSION_CACHE_FOR)

  // The next request is refused: the app reads its pages again instead of showing errors.
  await page.getByRole("button", { name: new RegExp(customer.id) }).first().click();
  await expect(pagesInMenu).toHaveCount(2);
  await expect(page.getByRole("button", { name: new RegExp(customer.id) }).first()).toBeVisible();
});
