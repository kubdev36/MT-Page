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

  // The run's rows in the list's box, once the virtualizer has drawn them after a scroll: the one at the top edge
  // (maybe partly out of sight), and one well inside (the virtualizer also keeps a few out of sight).
  const inView = async () => {
    let seen = { edge: "", inside: "" };
    await expect(async () => {
      seen = await list.evaluate((el, pattern) => {
        const view = el.getBoundingClientRect();
        const ours = [...el.querySelectorAll("button")]
          .map((b) => ({ r: b.getBoundingClientRect(), name: b.textContent?.match(new RegExp(pattern))?.[0] ?? "" }))
          .filter((b) => b.name && b.r.bottom > view.top + 1 && b.r.top < view.bottom)
          .sort((x, y) => x.r.top - y.r.top);
        const inside = ours.find((b) => b.r.top > view.top + 100 && b.r.bottom < view.bottom - 100);
        return { edge: ours[0]?.name ?? "", inside: inside?.name ?? "" };
      }, `${run}-c\\d{3}`);
      expect(seen.edge).not.toBe("");
      expect(seen.inside).not.toBe("");
      expect(seen.inside).not.toBe(seen.edge);
    }).toPass({ timeout: 10_000 });
    return seen;
  };
  const rowOf = (name: string) => page.locator("aside").getByRole("button", { name: new RegExp(name) });
  /** Where a row is now; null when it is not in the page (the virtualizer took it out). Does not wait for it. */
  const yOf = async (name: string) =>
    (await rowOf(name).count()) ? ((await rowOf(name).boundingBox({ timeout: 1_000 }).catch(() => null))?.y ?? null) : null;
  const top = () => list.evaluate((el) => el.scrollTop);
  /** Still in the page, within 2 px of where it was. */
  const stillAt = async (name: string, y: number | null, what: string) => {
    const now = await yOf(name);
    expect(now, `${what}: still in view`).not.toBeNull();
    expect(Math.abs(now! - y!), `${what}: moved`).toBeLessThanOrEqual(2);
  };

  // In the middle of the list, a new conversation comes to the top: the row under the pointer does not move.
  await list.evaluate((el) => el.scrollTo({ top: el.scrollHeight / 2 }));
  const { inside: name } = await inView();
  const before = await yOf(name);
  const height = await list.evaluate((el) => el.scrollHeight);
  await inBatches(1, (api) => says(api, `${run}-new`, "Tin moi"));
  await expect.poll(() => list.evaluate((el) => el.scrollHeight)).toBeGreaterThan(height);
  await page.waitForTimeout(300);
  await stillAt(name, before, "the row looked at, after a new conversation came");

  // The row at the top of the view gets a message and goes to the top of the list: the others stay, the list does
  // not follow it up.
  // Scrolled so that 1 px of the row above it still shows: not looked at, so not kept in place either (it moves down
  // one with the message, and the rows under it went up one with it: what failed on CI now and then).
  await list.evaluate((el) => {
    const view = el.getBoundingClientRect();
    const first = [...el.querySelectorAll("button")]
      .map((b) => b.getBoundingClientRect())
      .filter((r) => r.height > 40 && r.bottom > view.top + 2)
      .sort((x, y) => x.top - y.top)[0];
    el.scrollTop += first.bottom - view.top - 1;
  });
  await page.waitForTimeout(300);
  const { edge, inside } = await inView();
  const was = await yOf(inside);
  const scrolled = await top();
  const edgeWas = await yOf(edge);
  await inBatches(1, (api) => says(api, edge, "Tin moi nua"));
  // Gone from where it was: at the top of the list, out of the view.
  await expect.poll(() => yOf(edge)).not.toBe(edgeWas);
  await page.waitForTimeout(300);
  await stillAt(inside, was, "the row looked at, after the one above it got a message");
  expect(Math.abs((await top()) - scrolled)).toBeLessThan(200);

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
