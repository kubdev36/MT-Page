// What the browser tests need besides the browser: accounts, customers writing in, sign-in.
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import path from "node:path";
import { type APIRequestContext, expect, type Page, request } from "@playwright/test";

export const API = process.env.MTM_API ?? "http://127.0.0.1:3001";
export const CHANNEL = "oa-test-001";
export const PASSWORD = "e2e-password-1";

const backend = path.resolve(__dirname, "../../../backend");
const bin = process.env.MTM_BIN ?? path.join(backend, "target", "release");
const cli = path.join(bin, process.platform === "win32" ? "mtm-api.exe" : "mtm-api");

/** A short id for this run, so every test makes its own customers. */
export const runId = () => randomUUID().slice(0, 8);

/** An account with PASSWORD, made if missing (mtm-api staff add), with the role given. */
export function staff(username: string, displayName: string, role: "director" | "agent" = "agent") {
  const run = (...args: string[]) =>
    execFileSync(cli, ["staff", ...args], { cwd: backend, env: { ...process.env, MTM_STAFF_PASSWORD: PASSWORD }, stdio: "pipe" });
  run("add", username, displayName, "--if-missing");
  run("role", username, role);
  return { username, displayName };
}

export const DIRECTOR = { username: "e2e-director", displayName: "E2E Giám đốc" };
export const AGENT = { username: "e2e-agent", displayName: "E2E Nhân viên" };

/** The two accounts of the tests, each working on every connected page. Run once per file. */
export async function accounts() {
  staff(DIRECTOR.username, DIRECTOR.displayName, "director");
  staff(AGENT.username, AGENT.displayName, "agent");
  // Phân quyền page: back to every page, whatever a test left.
  const director = await apiAs(DIRECTOR.username);
  const access = await director.put(`/staff/${AGENT.username}`, { data: { pageAccess: { all: true } } });
  expect(access.status(), await access.text()).toBe(204);
  await director.dispose();
  await worksOnEveryPage(DIRECTOR.username);
  await worksOnEveryPage(AGENT.username);
}

/** Chọn các pages cần quản lý, done for the person: all the connected pages. */
export async function worksOnEveryPage(username: string) {
  const api = await apiAs(username);
  const list = await api.get("/pages");
  expect(list.ok(), `pages: ${list.status()}`).toBeTruthy();
  const { pages } = (await list.json()) as { pages: { id: string }[] };
  const chosen = await api.put("/pages/selection", { data: { channels: pages.map((p) => p.id) } });
  expect(chosen.status(), await chosen.text()).toBe(204);
  await api.dispose();
}

/** The API as someone signed in (cookie kept by the context). */
export async function apiAs(username: string): Promise<APIRequestContext> {
  const ctx = await request.newContext({ baseURL: API });
  const res = await ctx.post("/auth/login", { data: { username, password: PASSWORD } });
  expect(res.ok(), `login ${username}: ${res.status()}`).toBeTruthy();
  return ctx;
}

/**
 * Puts back the assignment settings read before a test changed them. Their configurations, teams and shifts are made
 * again, without their ids: the test's own save deleted them, and the API refuses ids it does not have.
 */
export async function restoreAssignment(api: APIRequestContext, saved: { settings: unknown; configs: unknown[] }) {
  const configs = (saved.configs as Record<string, unknown>[]).map((c) => ({
    ...c,
    id: undefined,
    teams: ((c.teams ?? []) as Record<string, unknown>[]).map((t) => ({ ...t, id: undefined })),
    shifts: ((c.shifts ?? []) as Record<string, unknown>[]).map((s) => ({ ...s, id: undefined })),
  }));
  const back = await api.put("/assignment", { data: { settings: saved.settings, configs } });
  expect(back.status(), await back.text()).toBe(200);
}

/**
 * The label or quick message group of the test channel (a channel uses one group): the one there is, else one made
 * for the run. `made`: delete it when done.
 */
export async function groupOfChannel(api: APIRequestContext, kind: "label-groups" | "quick-message-groups", run: string) {
  const list = await api.get(`/${kind}`);
  expect(list.ok(), `${kind}: ${list.status()}`).toBeTruthy();
  const { items } = (await list.json()) as { items: { id: number; channels: string[] }[] };
  const there = items.find((g) => g.channels.includes(CHANNEL));
  if (there) return { id: there.id, made: false };
  const made = await api.post(`/${kind}`, { data: { name: `E2E ${run}` } });
  expect(made.ok(), await made.text()).toBeTruthy();
  const { id } = (await made.json()) as { id: number };
  const attached = await api.put(`/${kind}/${id}`, { data: { name: `E2E ${run}`, channels: [CHANNEL] } });
  expect(attached.ok(), await attached.text()).toBeTruthy();
  return { id, made: true };
}

/** A customer writes on the page, as the platform's webhook tells it. Answers the conversation's external id. */
export async function customerSays(customer: { id: string; conversation: string }, content: string) {
  const ctx = await request.newContext({ baseURL: API });
  const res = await ctx.post("/webhooks/mock", {
    data: {
      platform: "mock",
      channelId: CHANNEL,
      messageId: `${customer.conversation}-${randomUUID().slice(0, 8)}`,
      senderId: customer.id,
      conversationId: customer.conversation,
      content,
      sentAt: new Date().toISOString(),
    },
  });
  expect(res.status(), await res.text()).toBe(200);
  await ctx.dispose();
}

/** A new customer of this run. */
export const newCustomer = (run: string, name: string) => ({ id: `${run}-${name}`, conversation: `${run}-${name}-conv` });

/** Signs in through the login page and waits for the inbox. */
export async function signIn(page: Page, username: string, password = PASSWORD) {
  await page.goto("/login");
  await page.getByLabel("Tên đăng nhập").fill(username);
  await page.getByLabel("Mật khẩu", { exact: true }).fill(password);
  await page.getByRole("button", { name: "Đăng nhập" }).click();
  await expect(page).toHaveURL((url) => url.pathname === "/");
}

/** The conversation of a customer in the list (its button shows the customer id). */
export const conversationItem = (page: Page, customerId: string) => page.getByRole("button", { name: new RegExp(customerId) }).first();

/** Opens a customer's conversation from the list. */
export async function openConversation(page: Page, customerId: string) {
  await conversationItem(page, customerId).click();
  await expect(page.locator("header").getByText(customerId, { exact: true })).toBeVisible();
}

/** The reply input of the open conversation. */
export const composer = (page: Page) => page.getByPlaceholder(/Trả lời từ Minh Tuấn Mobile/);
