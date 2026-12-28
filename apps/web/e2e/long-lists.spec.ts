// Long lists stay light: the conversation list keeps only the rows in view in the page, and a long chat loads its
// pictures only when the agent scrolls near them.
import { randomUUID } from "node:crypto";
import { type APIRequestContext, expect, request, test } from "@playwright/test";
import { accounts, AGENT, API, CHANNEL, openConversation, runId, signIn } from "./helpers";

const PLATFORM = process.env.MTM_PLATFORM ?? "http://127.0.0.1:3002";
const CONVERSATIONS = 600;
const PICTURES = 200;

test.beforeAll(accounts);

/** A customer writes, sent again while the webhook answers 503 (retryable, as the platforms do). */
async function says(api: APIRequestContext, id: string, content: string, picture?: string) {
  const data = {
    platform: "mock",
    channelId: CHANNEL,
    messageId: `${id}-conv-${randomUUID().slice(0, 8)}`,
    senderId: id,
    conversationId: `${id}-conv`,
    content,
    attachments: picture ? [{ type: "image", url: picture }] : [],
    sentAt: new Date().toISOString(),
  };
  for (let attempt = 1; ; attempt++) {
    const res = await api.post("/webhooks/mock", { data });
    if (res.status() === 503 && attempt < 5) continue;
    expect(res.status(), await res.text()).toBe(200);
    return;
  }
}

/** Many messages, 20 at a time. */
async function inBatches(count: number, send: (api: APIRequestContext, i: number) => Promise<void>) {
  const api = await request.newContext({ baseURL: API });
  for (let i = 0; i < count; i += 20) {
    await Promise.all(Array.from({ length: Math.min(20, count - i) }, (_, k) => send(api, i + k)));
  }
  await api.dispose();
}

test("thousands of conversations: only the rows in view are in the page, the one looked at stays put", async ({ page }) => {
  test.setTimeout(240_000);
  const run = runId();
  // Numbered with 3 digits; c000 first, the oldest.
  const customer = (i: number) => `${run}-c${String(i).padStart(3, "0")}`;
  await inBatches(1, (api) => says(api, customer(0), "Xin chao"));
  await inBatches(CONVERSATIONS - 1, (api, i) => says(api, customer(i + 1), "Xin chao"));

  await signIn(page, AGENT.username);
  const list = page.locator("aside").filter({ has: page.getByPlaceholder("Tìm khách, nội dung chat") }).locator(".overflow-y-auto");
  const ours = page.locator("aside").getByRole("button", { name: new RegExp(`${run}-c\\d{3}`) });
  await expect(ours.first()).toBeVisible();

  // Down to the oldest of the run: every page of the list loaded on the way.
  const oldest = page.locator("aside").getByRole("button", { name: new RegExp(customer(0)) });
  await expect(async () => {
    await list.evaluate((el) => el.scrollTo({ top: el.scrollHeight }));
    await expect(oldest).toBeVisible({ timeout: 1_000 });
  }).toPass({ timeout: 120_000 });
  const inPage = await ours.count();
  console.log(`rows of the run in the page after loading ${CONVERSATIONS}: ${inPage}`);
  expect(inPage).toBeLessThan(60);

  // In the middle of the list, a conversation comes to the top: the row under the pointer does not move.
  await list.evaluate((el) => el.scrollTo({ top: el.scrollHeight / 2 }));
  // A row well inside the list's box: the virtualizer also keeps a few above and below it, out of sight.
  const name = await list.evaluate((el, pattern) => {
    const view = el.getBoundingClientRect();
    const row = [...el.querySelectorAll("button")].find((b) => {
      const r = b.getBoundingClientRect();
      return r.top > view.top + 100 && r.bottom < view.bottom - 100 && new RegExp(pattern).test(b.textContent ?? "");
    });
    return row?.textContent?.match(new RegExp(pattern))?.[0] ?? "";
  }, `${run}-c\\d{3}`);
  expect(name).not.toBe("");
  const row = page.locator("aside").getByRole("button", { name: new RegExp(name) });
  const before = (await row.boundingBox())!.y;
  const height = await list.evaluate((el) => el.scrollHeight);
  await inBatches(1, (api) => says(api, `${run}-new`, "Tin moi"));
  await expect.poll(() => list.evaluate((el) => el.scrollHeight)).toBeGreaterThan(height);
  await page.waitForTimeout(300);
  expect(Math.abs((await row.boundingBox())!.y - before)).toBeLessThanOrEqual(2);

  // A row far down opens its conversation.
  await openConversation(page, name);
});

test("a long chat with pictures loads each only near the view", async ({ page }) => {
  test.setTimeout(180_000);
  const run = runId();
  const customer = `${run}-pics`;
  await inBatches(PICTURES, (api, i) => says(api, customer, "", `${PLATFORM}/images/${run}-${i}.png`));

  const pictures = new Set<string>();
  page.on("request", (r) => {
    const url = new URL(r.url());
    if (url.pathname.startsWith("/api/media/") && r.resourceType() === "image") pictures.add(url.pathname);
  });
  await signIn(page, AGENT.username);
  await openConversation(page, customer);
  const shown = page.getByAltText("Ảnh trong hội thoại");
  const older = page.getByRole("button", { name: "Xem tin nhắn cũ hơn" });
  /** Pictures in the chat and pictures asked for, once the page is quiet. */
  const settle = async (count: number) => {
    await expect(shown).toHaveCount(count);
    await page.waitForTimeout(2_000);
    return pictures.size;
  };

  // Opened: the newest page, 50 messages, at its end.
  const opened = await settle(50);
  // One older page: the agent at its top, where the new one joins.
  await older.click();
  const onePage = await settle(100);
  // Up to the first message, page by page.
  await expect(async () => {
    if ((await older.isVisible()) && (await older.isEnabled())) await older.click();
    expect(await shown.count()).toBe(PICTURES);
  }).toPass({ timeout: 60_000 });
  const all = await settle(PICTURES);
  console.log(`pictures asked for: opened (50 in the chat) ${opened}, one page more (100) ${onePage}, all pages (${PICTURES}) ${all}`);
  // Those in view and around it, not every one in the chat.
  expect(opened).toBeLessThan(35);
  expect(onePage).toBeLessThan(75);
  expect(all).toBeLessThan(PICTURES);
});
