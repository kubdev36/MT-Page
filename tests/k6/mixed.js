// Mixed load: inbound webhooks + agents working the inbox + WebSocket clients, all at once.
// Run through tests\k6\run-mixed.ps1, which also checks the run with `mtm-sim verify`.
//   k6 run -e RUN=k6-xxx tests/k6/mixed.js
//   env: API, RUN, RATE (msg/s, 50), DURATION (5m), CONVS (50), AGENTS (100), WS (20), CHANNELS,
//        MTM_USER, MTM_PASSWORD (the account of scripts/lib.ps1 Connect-Api; all agents share its session)
import http from "k6/http";
import ws from "k6/ws";
import exec from "k6/execution";
import { check, sleep } from "k6";
import { Counter, Trend } from "k6/metrics";

const API = __ENV.API || "http://127.0.0.1:3001";
const RUN = __ENV.RUN || `k6-${Date.now()}`;
const RATE = Number(__ENV.RATE || 50);
const DURATION = __ENV.DURATION || "5m";
const CONVS = Number(__ENV.CONVS || 50);
const AGENTS = Number(__ENV.AGENTS || 100);
const WS_CLIENTS = Number(__ENV.WS || 20);
const CHANNELS = __ENV.CHANNELS || "oa-test-001,oa-test-002,oa-test-003";
// EXTRAS=0: no search and no report, to compare with the inbox load alone.
const EXTRAS = (__ENV.EXTRAS || "1") !== "0";
const INBOUND_CHANNEL = CHANNELS.split(",")[0];
const SCOPE = `channels=${encodeURIComponent(CHANNELS)}`;
const JSON_HEADERS = { headers: { "Content-Type": "application/json" } };
// Agents log in over the first fifth of the run (at most 1 min), then all stay until the end.
const RAMP_S = Math.min(60, Math.floor(durationMs(DURATION) / 5000));

const wsEvents = new Counter("ws_events");
// Webhook received -> first shown to an agent. Measured by a few clients: parsing every event in all of them would
// make k6 itself the bottleneck.
const shown = new Trend("ws_shown_ms");
const MEASURING_CLIENTS = 5;
const replies = new Counter("replies_sent");
const transportRetries = new Counter("webhook_transport_retries");

// A scenario with 0 VUs is invalid in k6, so AGENTS=0 or WS=0 drops it (to isolate one load).
const scenarios = {
  inbound: { executor: "constant-arrival-rate", exec: "inbound", rate: RATE, timeUnit: "1s",
             duration: DURATION, preAllocatedVUs: 50, maxVUs: 300, gracefulStop: "30s" },
};
if (AGENTS > 0) {
  scenarios.agents = { executor: "ramping-vus", exec: "agent", startVUs: 0, gracefulRampDown: "10s",
                       stages: [{ duration: `${RAMP_S}s`, target: AGENTS },
                                { duration: `${durationMs(DURATION) / 1000 - RAMP_S}s`, target: AGENTS }] };
}
if (WS_CLIENTS > 0) {
  scenarios.ws = { executor: "constant-vus", exec: "wsClient", vus: WS_CLIENTS, duration: DURATION };
}

export const options = {
  scenarios,
  thresholds: {
    "http_req_duration{name:webhook}": ["p(95)<500"],
    "http_req_duration{name:list}": ["p(95)<300"],
    "http_req_duration{name:unread}": ["p(95)<300"],
    "http_req_duration{name:history}": ["p(95)<300"],
    "http_req_duration{name:read}": ["p(95)<300"],
    "http_req_duration{name:reply}": ["p(95)<500"],
    "http_req_duration{name:search}": ["p(95)<500"],
    "http_req_duration{name:report}": ["p(95)<1000"],
    "http_req_failed{name:webhook}": ["rate<0.01"],
    checks: ["rate>0.99"],
    ws_shown_ms: ["p(95)<500"],
  },
  summaryTrendStats: ["avg", "p(50)", "p(95)", "p(99)", "max"],
};

// Shared by every VU (init code runs once per VU, setup once per test).
export function setup() {
  const login = http.post(`${API}/auth/login`, JSON.stringify({ username: __ENV.MTM_USER || "tester", password: __ENV.MTM_PASSWORD || "tester-password-1" }), JSON_HEADERS);
  if (login.status !== 200) throw new Error(`login: ${login.status} ${login.body}`);
  return { base: Date.now(), session: login.cookies.mtm_session[0].value };
}

// k6 empties each VU's cookie jar after every iteration: put the session of setup() back each time.
function signIn(data) {
  http.cookieJar().set(API, "mtm_session", data.session);
}

// Message n goes to conversation n % CONVS; sentAt follows n, so "newest" is well defined.
export function inbound(data) {
  const n = exec.scenario.iterationInTest;
  const id = `${RUN}-${String(n).padStart(6, "0")}`;
  const conv = String(n % CONVS).padStart(3, "0");
  const body = JSON.stringify({
    platform: "mock",
    channelId: INBOUND_CHANNEL,
    messageId: id,
    senderId: `${RUN}-cust-${conv}`,
    conversationId: `${RUN}-conv-${conv}`,
    content: `Tin k6 ${n} của ${RUN}`,
    sentAt: new Date(data.base + n).toISOString(),
  });
  let res = http.post(`${API}/webhooks/mock`, body, { ...JSON_HEADERS, tags: { name: "webhook" } });
  // status 0 = the request never reached the API: the server closed an idle keep-alive connection
  // just as k6 reused it (EOF). A real platform retries; the same messageId makes the retry safe.
  if (res.status === 0) {
    transportRetries.add(1);
    res = http.post(`${API}/webhooks/mock`, body, { ...JSON_HEADERS, tags: { name: "webhook" } });
  }
  // run-mixed.ps1 builds the list `mtm-sim verify` checks from the ACCEPT lines.
  if (res.status === 200) console.log(`ACCEPT ${id}`);
  else console.warn(`REJECT ${id} ${res.status}`);
  check(res, { "webhook 200": (r) => r.status === 200 });
}

// One pass of an agent: list, unread badge, open a conversation, read it, sometimes reply.
export function agent(data) {
  signIn(data);
  const list = http.get(`${API}/conversations?${SCOPE}&limit=50`, { tags: { name: "list" } });
  check(list, { "list 200": (r) => r.status === 200 });
  const unread = http.get(`${API}/conversations/unread-count?${SCOPE}`, { tags: { name: "unread" } });
  check(unread, { "unread 200": (r) => r.status === 200 });
  // Include the work that competes with inbox reads. Deterministic sampling makes runs comparable.
  if (EXTRAS && exec.vu.iterationInScenario % 5 === 0) {
    const search = http.get(`${API}/conversations/search?${SCOPE}&q=${encodeURIComponent(RUN)}`, { tags: { name: "search" } });
    check(search, { "search 200": (r) => r.status === 200 });
  }
  if (EXTRAS && exec.vu.iterationInScenario % 20 === 0) {
    const report = http.get(`${API}/reports/staff?${SCOPE}`, { tags: { name: "report" } });
    check(report, { "report 200": (r) => r.status === 200 });
  }

  // Provisional conversations (negative id, not yet in PG) cannot be opened or answered.
  const items = list.status === 200 ? list.json("items").filter((c) => c.id > 0) : [];
  if (items.length > 0) {
    // Agents mostly work the top of the list, like a real inbox.
    const c = items[Math.floor(Math.random() ** 2 * items.length)];
    const hist = http.get(`${API}/conversations/${c.id}/messages?${SCOPE}&limit=50`, { tags: { name: "history" } });
    check(hist, { "history 200": (r) => r.status === 200 });
    const read = http.post(`${API}/conversations/${c.id}/read?${SCOPE}`, null, { tags: { name: "read" } });
    check(read, { "read 200": (r) => r.status === 200 });
    if (Math.random() < 0.2) {
      const reply = http.post(`${API}/conversations/${c.id}/messages?${SCOPE}`, JSON.stringify({
        clientMessageId: `${RUN}-a${exec.vu.idInTest}-${exec.vu.iterationInScenario}`,
        content: `Trả lời k6 từ nhân viên ${exec.vu.idInTest}`,
      }), { ...JSON_HEADERS, tags: { name: "reply" } });
      check(reply, { "reply stored": (r) => r.status === 201 || r.status === 200 });
      replies.add(1);
    }
  }
  sleep(1 + Math.random() * 2); // think time
}

// Holds one WebSocket until the end of the run and counts the events it receives.
export function wsClient(data) {
  const url = `${API.replace(/^http/, "ws")}/ws?${SCOPE}`;
  const remaining = durationMs(DURATION) - (Date.now() - data.base);
  const res = ws.connect(url, { headers: { Cookie: `mtm_session=${data.session}` } }, (socket) => {
    const measures = exec.scenario.iterationInTest < MEASURING_CLIENTS;
    socket.on("message", (text) => {
      wsEvents.add(1);
      if (!measures) return;
      const event = JSON.parse(text);
      if (event.type === "message.pending") shown.add(Date.now() - Date.parse(event.message.receivedAt));
    });
    socket.setTimeout(() => socket.close(), Math.max(1000, remaining));
  });
  check(res, { "ws 101": (r) => r && r.status === 101 });
}

function durationMs(d) {
  const m = /^(\d+)(s|m|h)$/.exec(d);
  if (!m) throw new Error(`DURATION must look like 30s, 5m or 1h, got ${d}`);
  return Number(m[1]) * { s: 1000, m: 60000, h: 3600000 }[m[2]];
}
