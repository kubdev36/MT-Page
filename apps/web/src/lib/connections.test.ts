import assert from "node:assert/strict";
import { test } from "node:test";
import {
  canDisconnect,
  canReconnect,
  type ConnectionDto,
  consentAnswer,
  inTab,
  needingCare,
  statusOf,
  type Tab,
} from "./connections.ts";

const page = (over: Partial<ConnectionDto> = {}): ConnectionDto => ({
  id: "zalo-1",
  platform: "zalo_oa",
  name: "Shop",
  avatarUrl: null,
  source: "connected",
  externalId: "1",
  status: "active",
  statusDetail: null,
  statusCheckedAt: null,
  credentialsExpiresAt: null,
  lastEventAt: null,
  renewed: true,
  ...over,
});

test("a page the platform refuses asks to be connected again", () => {
  const bad = page({ status: "token_invalid", statusDetail: "Invalid refresh token" });
  assert.deepEqual(statusOf(bad), { label: "Cần kết nối lại", tone: "bad" });
  assert.ok(canReconnect(bad) && canDisconnect(bad));
  assert.deepEqual(needingCare([page(), bad, page({ status: "disconnected" })]), [bad]);

  const ok = page();
  assert.deepEqual(statusOf(ok), { label: "Đang hoạt động", tone: "ok" });
  assert.ok(!canReconnect(ok) && canDisconnect(ok));

  const gone = page({ status: "disconnected", renewed: false });
  assert.equal(statusOf(gone).tone, "off");
  assert.ok(canReconnect(gone) && !canDisconnect(gone), "a disconnected page is connected again, not disconnected");
});

test("an expired token is said, and whether it is being renewed", () => {
  const now = Date.parse("2026-12-30T10:00:00Z");
  const expired = { credentialsExpiresAt: "2026-12-30T09:00:00Z" };
  assert.equal(statusOf(page(expired), now).label, "Đang gia hạn mã truy cập");
  assert.equal(statusOf(page({ ...expired, renewed: false }), now).label, "Mã truy cập hết hạn");
  assert.equal(statusOf(page({ credentialsExpiresAt: "2026-12-31T09:00:00Z" }), now).tone, "ok");
});

test("test pages of the configuration are not managed here", () => {
  const test = page({ source: "config", externalId: null, status: "token_invalid" });
  assert.equal(statusOf(test).label, "Page thử nghiệm");
  assert.ok(!canReconnect(test) && !canDisconnect(test));
  assert.deepEqual(needingCare([test]), []);
});

test("the consent page's answer", () => {
  assert.deepEqual(consentAnswer("?code=c1&oa_id=579&state=s1"), { kind: "code", state: "s1", code: "c1", oaId: "579" });
  assert.deepEqual(consentAnswer("?code=c1&state=s1"), { kind: "code", state: "s1", code: "c1", oaId: null });
  assert.deepEqual(consentAnswer("?error=access_denied&state=s1"), { kind: "refused" });
  assert.deepEqual(consentAnswer("?code=c1"), { kind: "broken" });
  assert.deepEqual(consentAnswer(""), { kind: "broken" });
});

test("tabs: what needs a director, what works, what was taken off", () => {
  const now = Date.parse("2026-12-30T10:00:00Z");
  const bad = page({ id: "a", status: "token_invalid" });
  const expired = page({ id: "b", credentialsExpiresAt: "2026-12-30T09:00:00Z" });
  const ok = page({ id: "c" });
  const gone = page({ id: "d", status: "disconnected" });
  const test = page({ id: "e", source: "config" });
  const all = [bad, expired, ok, gone, test];
  const ids = (tab: Tab) => inTab(all, tab, now).map((p) => p.id);
  assert.deepEqual(ids("all"), ["a", "b", "c", "d", "e"]);
  assert.deepEqual(ids("care"), ["a", "b"]);
  assert.deepEqual(ids("working"), ["c", "e"]);
  assert.deepEqual(ids("off"), ["d"]);
});
