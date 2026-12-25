// Chia hội thoại (ADR-028), "Chia thủ công": the leader gives a conversation to an agent from the tab "Chia hội
// thoại"; the agent then sees that one, and not the others. The settings found are put back at the end.
import { type APIRequestContext, expect, test } from "@playwright/test";
import {
  accounts,
  AGENT,
  apiAs,
  CHANNEL,
  conversationItem,
  customerSays,
  DIRECTOR,
  newCustomer,
  openConversation,
  restoreAssignment,
  runId,
  signIn,
} from "./helpers";

let director: APIRequestContext;
let saved: { settings: Record<string, unknown>; configs: unknown[] };
let ids: Record<string, number>;

test.beforeAll(async () => {
  await accounts();
  director = await apiAs(DIRECTOR.username);
  const res = await director.get("/assignment");
  expect(res.ok()).toBeTruthy();
  saved = await res.json();
  const people: { items: { id: number; username: string }[] } = await (await director.get("/assignment/people")).json();
  ids = Object.fromEntries(people.items.map((p) => [p.username, p.id]));

  // Manual mode on the test page: the director leads, the agent receives.
  const settings = structuredClone(saved.settings) as { enabled: boolean; mode: string; manual: { returnEnabled: boolean } };
  settings.enabled = true;
  settings.mode = "manual";
  settings.manual.returnEnabled = false;
  const put = await director.put("/assignment", {
    data: {
      settings,
      configs: [
        {
          mode: "manual",
          name: "E2E",
          channels: [CHANNEL],
          transferEnabled: false,
          transferStaff: [],
          teams: [],
          members: [
            { staffId: ids[DIRECTOR.username], member: true, leader: true, ratio: 1, paused: false },
            { staffId: ids[AGENT.username], member: false, leader: false, ratio: 1, paused: false },
          ],
        },
      ],
    },
  });
  expect(put.status(), await put.text()).toBe(200);
});

test.afterAll(async () => {
  await restoreAssignment(director, saved);
  await director.dispose();
});

test("the leader gives a conversation to the agent, who then sees only that one", async ({ page, browser }) => {
  const run = runId();
  const given = newCustomer(run, "duoc-chia");
  const other = newCustomer(run, "khong-chia");
  await customerSays(given, `Cần tư vấn ${run}`);
  await customerSays(other, `Hỏi chút ${run}`);

  // The leader (director) gives it from the tab "Chia hội thoại".
  await signIn(page, DIRECTOR.username);
  await openConversation(page, given.id);
  await page.getByRole("button", { name: "Chia hội thoại", exact: true }).click();
  await expect(page.getByText("Chưa được chia (đang ở danh sách chờ)")).toBeVisible();
  await page.getByRole("listitem").filter({ hasText: AGENT.displayName }).getByTitle("Thao tác").click();
  await page.getByRole("button", { name: "Chia hội thoại này cho người này" }).click();
  await expect(page.getByText(`Đã chia hội thoại cho ${AGENT.displayName}.`)).toBeVisible();
  await page.getByRole("button", { name: /^Lịch sử chia/ }).click();
  await expect(page.getByText(`Cho ${AGENT.displayName}`, { exact: true })).toBeVisible();

  // "Lọc hội thoại được phân công": the agent's and the waiting ones together, then the agent's alone.
  const openFilter = async () => {
    await page.getByTitle("Tìm theo nhân viên được phân công").click();
    return page.getByRole("dialog", { name: "Lọc hội thoại được phân công" });
  };
  let dialog = await openFilter();
  await dialog.getByRole("checkbox", { name: "Hội thoại chưa được phân công" }).check();
  await dialog.getByRole("checkbox", { name: AGENT.displayName }).check();
  await expect(dialog).toContainText(`Hội thoại đã được phân cho: ${AGENT.displayName}`);
  await dialog.getByRole("button", { name: "Lọc (2)" }).click();
  await expect(conversationItem(page, given.id)).toBeVisible();
  await expect(conversationItem(page, other.id)).toBeVisible();
  dialog = await openFilter();
  await dialog.getByRole("checkbox", { name: "Hội thoại chưa được phân công" }).uncheck();
  await dialog.getByRole("button", { name: "Lọc (1)" }).click();
  await expect(conversationItem(page, given.id)).toBeVisible();
  await expect(page.getByRole("button", { name: new RegExp(other.id) })).toHaveCount(0);
  await page.getByRole("button", { name: "Bỏ lọc" }).click();

  // The agent, in a browser of their own.
  const agentContext = await browser.newContext();
  const agentPage = await agentContext.newPage();
  // Who sees what is kept a few seconds by the API.
  await agentPage.waitForTimeout(4_000);
  await signIn(agentPage, AGENT.username);
  await expect(conversationItem(agentPage, given.id)).toBeVisible();
  await expect(agentPage.getByRole("button", { name: new RegExp(other.id) })).toHaveCount(0);
  await openConversation(agentPage, given.id);
  await expect(agentPage.locator("[id^='oa-test-001:']").filter({ hasText: `Cần tư vấn ${run}` })).toBeVisible();
  await agentContext.close();
});

test("an agent cannot open the assignment settings", async ({ page }) => {
  await signIn(page, AGENT.username);
  await page.goto("/settings/assignment");
  await expect(page.getByText("Nhóm quyền của bạn không được cài đặt chia hội thoại.")).toBeVisible();
  await expect(page.getByText("Bật tính năng chia hội thoại.")).toHaveCount(0);
});
