// Losing the connection: the top bar says so, and once back what came meanwhile shows without a reload, fetched again
// over REST because the realtime events of that time are gone. The socket is cut here, between the page and the API:
// the browser's offline mode leaves an open WebSocket to localhost alone.
import { expect, test, type WebSocketRoute } from "@playwright/test";
import { accounts, conversationItem, customerSays, DIRECTOR, newCustomer, runId, signIn } from "./helpers";

test.beforeAll(() => accounts());

test("a message that comes while the socket is down shows once it is back", async ({ page }) => {
  const run = runId();
  const customer = newCustomer(run, "mat-mang");
  let down = false;
  const open: WebSocketRoute[] = [];
  await page.routeWebSocket(/\/ws(\?|$)/, (ws) => {
    // Down: each try to connect again fails at once.
    if (down) return void ws.close();
    ws.connectToServer();
    open.push(ws);
  });
  await signIn(page, DIRECTOR.username);
  await expect(page.getByText("Realtime", { exact: true })).toBeVisible();

  down = true;
  for (const ws of open.splice(0)) await ws.close();
  await expect(page.getByText("Mất kết nối…")).toBeVisible();
  await customerSays(customer, `Tin nhắn lúc mất kết nối ${run}`);
  // Nothing reaches the page while down.
  await expect(conversationItem(page, customer.id)).toHaveCount(0);

  down = false;
  await expect(page.getByText("Realtime", { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(conversationItem(page, customer.id)).toContainText(`Tin nhắn lúc mất kết nối ${run}`);
});
