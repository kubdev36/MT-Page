// Chia theo ca (Cài đặt > Chia hội thoại > Chia theo ca), like Vpage: the director makes a configuration with the
// agent in its list, a shift "Ca sáng" Thứ 2 - Thứ 6 with the agent in it, and a day off. The settings found are put
// back at the end.
import { type APIRequestContext, expect, test } from "@playwright/test";
import { accounts, AGENT, apiAs, CHANNEL, DIRECTOR, signIn } from "./helpers";

type Setup = {
  settings: Record<string, unknown>;
  configs: { mode: string; name: string; members: { staffId: number; daysOff?: string[] }[]; shifts?: unknown[] }[];
};

let director: APIRequestContext;
let saved: Setup;
let agentId: number;

test.beforeAll(async () => {
  accounts();
  director = await apiAs(DIRECTOR.username);
  saved = await (await director.get("/assignment")).json();
  const people: { items: { id: number; username: string }[] } = await (await director.get("/assignment/people")).json();
  agentId = people.items.find((p) => p.username === AGENT.username)!.id;
  // No configuration of Chia theo ca yet: the test makes its own.
  const put = await director.put("/assignment", {
    data: { settings: saved.settings, configs: saved.configs.filter((c) => c.mode !== "shift") },
  });
  expect(put.status(), await put.text()).toBe(200);
});

test.afterAll(async () => {
  const back = await director.put("/assignment", { data: { settings: saved.settings, configs: saved.configs } });
  expect(back.status(), await back.text()).toBe(200);
  await director.dispose();
});

test("the director sets up Chia theo ca: a list, a shift and a day off", async ({ page }) => {
  await signIn(page, DIRECTOR.username);
  await page.goto("/settings/assignment");
  await page.getByRole("button", { name: /^Chia theo ca/ }).click();
  await expect(page.getByText("Hệ thống chỉ chia hội thoại cho nhân viên đang trong ca làm việc")).toBeVisible();

  await page.getByRole("button", { name: "Thêm cấu hình" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox").fill("E2E ca");
  await dialog.getByRole("button", { name: "Lưu" }).click();

  // The page, and the agent in the list.
  await page.getByRole("button", { name: /Chọn page|pages đã chọn/ }).click();
  await page.getByRole("checkbox", { name: CHANNEL }).check();
  await page.keyboard.press("Escape");
  const agentRow = page.locator("tr", { hasText: `${AGENT.displayName} - ${AGENT.username}` }).first();
  await agentRow.getByRole("checkbox").check();

  // A shift: Thứ 2 - Thứ 6, 08:00 - 12:00, with the agent.
  await page.getByRole("button", { name: "Thêm ca" }).click();
  await dialog.getByRole("textbox").fill("Ca sáng");
  await dialog.getByRole("checkbox", { name: AGENT.displayName }).check();
  await dialog.getByRole("button", { name: "Lưu" }).click();
  const shiftRow = page.locator("tr[data-shift='Ca sáng']");
  await expect(shiftRow).toContainText("T2 - T6");
  await expect(shiftRow).toContainText("08:00 - 12:00");
  await expect(shiftRow).toContainText(AGENT.displayName);

  // A day off for the agent.
  const day = new Date(Date.now() + 30 * 86_400_000).toISOString().slice(0, 10);
  await page.locator(`tr[data-staff='${AGENT.username}']`).getByRole("button", { name: "Sửa ngày nghỉ" }).click();
  await dialog.getByLabel("Ngày nghỉ").fill(day);
  await dialog.getByRole("button", { name: "Thêm ngày nghỉ" }).click();
  await dialog.getByRole("button", { name: "Lưu" }).click();
  await expect(page.locator(`tr[data-staff='${AGENT.username}']`)).toContainText(`${day.slice(8, 10)}/${day.slice(5, 7)}`);

  await page.getByRole("button", { name: "Lưu", exact: true }).click();
  await expect(page.getByText("Đã lưu cài đặt chia hội thoại.")).toBeVisible();

  // Kept by the API.
  const now: Setup = await (await director.get("/assignment")).json();
  const mine = now.configs.find((c) => c.mode === "shift" && c.name === "E2E ca")!;
  expect(mine.shifts).toEqual([{ id: expect.any(Number), name: "Ca sáng", weekdays: [1, 2, 3, 4, 5], from: 480, to: 720, staff: [agentId] }]);
  expect(mine.members.find((m) => m.staffId === agentId)?.daysOff).toEqual([day]);
});
