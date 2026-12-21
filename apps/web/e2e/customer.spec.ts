// Thông tin khách hàng: the phone a customer writes is taken at once; a newer one replaces it and the older is kept
// in the list; a staff member saves the details, everyone sees the new name; search finds the customer by phone.
import { expect, type Page, test } from "@playwright/test";
import { accounts, conversationItem, customerSays, DIRECTOR, newCustomer, openConversation, runId, signIn } from "./helpers";

test.beforeAll(() => accounts());

/** A phone no other run writes: its last 6 digits come from the run. */
const phoneOf = (run: string, prefix: string) => `${prefix}${parseInt(run.slice(0, 6), 16) % 1_000_000}`.padEnd(10, "0");

const details = (page: Page) => page.getByRole("region", { name: "Thông tin khách hàng" });

test("the phone a customer writes is taken, a staff member saves the details, and search finds them", async ({ page, browser }) => {
  const run = runId();
  const customer = newCustomer(run, "khach-sdt");
  const first = phoneOf(run, "0909");
  const second = phoneOf(run, "0912");
  const spaced = (p: string) => `${p.slice(0, 4)} ${p.slice(4, 7)} ${p.slice(7)}`;

  await customerSays(customer, `Số em ${spaced(first)} nha shop`);
  await signIn(page, DIRECTOR.username);
  await openConversation(page, customer.id);
  await expect(page.getByTestId("customer-phone")).toHaveText(first);
  await expect(details(page)).toContainText("Tự nhận từ tin nhắn");
  await expect(page.locator("header").filter({ hasText: customer.id })).toContainText(first);

  // A newer number, while the conversation is open.
  await customerSays(customer, `À nhầm, số mới ${second}`);
  await expect(page.getByTestId("customer-phone")).toHaveText(second);
  const others = page.getByRole("list", { name: "Số khác khách đã gửi" });
  await expect(others).toContainText(first);

  // One click makes the older one the main phone: typed by staff now.
  await others.getByRole("listitem").filter({ hasText: first }).getByRole("button", { name: "Đặt làm số chính" }).click();
  await expect(page.getByTestId("customer-phone")).toHaveText(first);
  await expect(details(page)).not.toContainText("Tự nhận từ tin nhắn");

  // Another staff member's screen follows.
  const other = await browser.newPage();
  await signIn(other, DIRECTOR.username);
  await expect(other.getByRole("button", { name: new RegExp(customer.id) }).first()).toBeVisible();

  // The panel: the pencil of a field opens the form there.
  await details(page).getByTitle("Sửa email").click();
  const form = page.getByRole("form", { name: "Sửa thông tin khách hàng" });
  await expect(form.getByLabel("Email")).toBeFocused();
  await form.getByLabel("Số điện thoại").fill("123");
  await form.getByRole("button", { name: "Lưu" }).click();
  await expect(form).toContainText("Số điện thoại không đúng");
  await form.getByLabel("Số điện thoại").fill(first);
  await form.getByLabel("Email").fill("Lan@Example.com");
  await form.getByLabel("Địa chỉ").fill("12 Lê Lợi, Q.1");
  await form.getByRole("button", { name: "Lưu" }).click();
  await expect(form).toHaveCount(0);
  await expect(details(page)).toContainText("lan@example.com");
  await expect(details(page)).toContainText("12 Lê Lợi, Q.1");

  // The name, in the chat header; the details stay as they are.
  const name = `Chị Lan ${run}`;
  await page.locator("header").filter({ hasText: customer.id }).getByTitle("Sửa tên khách hàng").click();
  // While edited, the header no longer shows the customer id.
  const nameBox = page.getByRole("textbox", { name: "Tên khách hàng" });
  await nameBox.fill(name);
  await nameBox.press("Enter");
  await expect(page.locator("header").getByText(name, { exact: true })).toBeVisible();
  await expect(details(page)).toContainText("12 Lê Lợi, Q.1");
  await expect(page.getByTestId("customer-phone")).toHaveText(first);
  await expect(other.getByRole("button", { name: new RegExp(name) }).first()).toBeVisible();
  await other.close();

  // A message with yet another number does not replace the one typed by staff, but is listed.
  const third = phoneOf(run, "0933");
  await customerSays(customer, `gọi ${third} cũng được`);
  await expect(others).toContainText(third);
  await expect(page.getByTestId("customer-phone")).toHaveText(first);

  // Search by phone, with spaces, as a staff member would type it from a call.
  await page.reload();
  const box = page.getByPlaceholder("Tìm khách, nội dung chat");
  await box.fill(spaced(first));
  await expect(page.getByRole("button", { name: new RegExp(name) }).first()).toBeVisible();
});

test("'Có SĐT' keeps the conversations whose customer has a phone, marked by an icon, and takes in a new one", async ({ page }) => {
  const run = runId();
  const has = newCustomer(run, "co-sdt");
  const later = newCustomer(run, "chua-sdt");
  await customerSays(has, `Số em ${phoneOf(run, "0987")}`);
  await customerSays(later, "Còn ốp lưng không shop?");
  await signIn(page, DIRECTOR.username);
  await expect(conversationItem(page, later.id)).toBeVisible();
  await expect(conversationItem(page, has.id).getByLabel("Có số điện thoại")).toBeVisible();
  await expect(conversationItem(page, later.id).getByLabel("Có số điện thoại")).toHaveCount(0);

  await page.getByTitle("Hội thoại có số điện thoại").click();
  await expect(page.getByText("Đang lọc:").locator("..")).toContainText("Hội thoại có số điện thoại");
  await expect(conversationItem(page, has.id)).toBeVisible();
  await expect(conversationItem(page, later.id)).toHaveCount(0);

  // The customer writes a number: in the list at once, with the icon.
  await customerSays(later, `à số em là ${phoneOf(run, "0978")}`);
  await expect(conversationItem(page, later.id).getByLabel("Có số điện thoại")).toBeVisible();

  await page.getByRole("button", { name: "Bỏ lọc" }).click();
  await expect(page.getByText("Đang lọc:")).toHaveCount(0);
  await expect(conversationItem(page, has.id)).toBeVisible();
});
