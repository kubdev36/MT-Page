// Chia hội thoại on the screens (assigning.ts): to whom a conversation may go, which pages a configuration may take,
// how a member row changes.
import assert from "node:assert/strict";
import { test } from "node:test";
import type { AssignmentConfig, AssignmentStat, ConversationAssignment, Person } from "./api.ts";
import {
  assignChoices,
  assignTarget,
  memberOf,
  ordered,
  percent,
  personName,
  takenPages,
  teamChoices,
  vietnamDay,
  watchRows,
  withMember,
} from "./assigning.ts";
import { conv } from "./testing.ts";

const person = (id: number, displayName: string, over: Partial<Person> = {}): Person => ({
  id,
  username: `nv${id}`,
  displayName,
  groupName: "Nhân viên trực page",
  locked: false,
  online: true,
  receiving: true,
  ...over,
});
const people = [person(1, "Nguyễn Văn An"), person(2, "Trần Thị Bình"), person(3, "Lê Hoàng Cường", { locked: true }), person(4, "Phạm Thu Dung")];
const state = (over: Partial<ConversationAssignment> = {}): ConversationAssignment => ({
  conversation: conv(1, { assigneeId: 1, teamId: null }),
  can: "any",
  to: [],
  history: [],
  ...over,
});
const config = (over: Partial<AssignmentConfig> = {}): AssignmentConfig => ({
  id: 1,
  mode: "staff",
  name: "Thời trang",
  channels: [],
  transferEnabled: false,
  transferStaff: [],
  members: [],
  teams: [],
  ...over,
});

test("it can go to anyone but its owner and the locked", () => {
  assert.deepEqual(
    assignChoices(people, state(), "").map((p) => p.id),
    [2, 4],
  );
});

test("with only the right to transfer, to the ones the configuration lists", () => {
  assert.deepEqual(
    assignChoices(people, state({ can: "transfer", to: [4, 3] }), "").map((p) => p.id),
    [4],
  );
});

test("the search ignores accents and case, and finds by username too", () => {
  assert.deepEqual(
    assignChoices(people, state(), "  tran thi ").map((p) => p.id),
    [2],
  );
  assert.deepEqual(
    assignChoices(people, state(), "PHẠM").map((p) => p.id),
    [4],
  );
  assert.deepEqual(
    assignChoices(people, state(), "nv4").map((p) => p.id),
    [4],
  );
  assert.deepEqual(assignChoices(people, state(), "không ai"), []);
});

test("teams are offered in 'Chia theo nhóm' only, to someone who may give it to anyone, not its own team", () => {
  const teams = [
    { id: 1, name: "Nhóm Sài Gòn" },
    { id: 2, name: "Nhóm Hà Nội" },
  ];
  const inTeam1 = state({ conversation: conv(1, { teamId: 1 }) });
  assert.deepEqual(
    teamChoices(teams, inTeam1, "team", "").map((t) => t.id),
    [2],
  );
  assert.deepEqual(
    teamChoices(teams, state(), "team", "ha noi").map((t) => t.id),
    [2],
  );
  assert.deepEqual(teamChoices(teams, state(), "staff", ""), []);
  assert.deepEqual(teamChoices(teams, state({ can: "transfer" }), "team", ""), []);
});

test("the choice goes to the API as no one, a team or a person", () => {
  assert.deepEqual(assignTarget("none"), {});
  assert.deepEqual(assignTarget("team:12"), { teamId: 12 });
  assert.deepEqual(assignTarget("34"), { staffId: 34 });
});

test("a page held by another configuration of the mode cannot be picked; other modes do not count", () => {
  const fashion = config({ name: "Thời trang", channels: ["oa-1", "oa-2"] });
  const beauty = config({ id: 2, name: "Mỹ phẩm", channels: ["oa-3"] });
  const manual = config({ id: 3, mode: "manual", name: "Thủ công", channels: ["oa-4"] });
  const all = [fashion, beauty, manual];
  assert.deepEqual([...takenPages(all, "staff", fashion)], [["oa-3", "Mỹ phẩm"]]);
  assert.deepEqual([...takenPages(all, "staff", beauty)], [
    ["oa-1", "Thời trang"],
    ["oa-2", "Thời trang"],
  ]);
  assert.deepEqual([...takenPages(all, "manual", manual)], []);
});

test("members come first in their order, then the others", () => {
  const c = config({ members: [memberOf(config(), 4), memberOf(config(), 2)] });
  assert.deepEqual(
    ordered(c, people).map((p) => p.id),
    [4, 2, 1, 3],
  );
  // Someone deleted since is left out.
  assert.deepEqual(
    ordered(config({ members: [memberOf(config(), 99)] }), people).map((p) => p.id),
    [1, 2, 3, 4],
  );
});

test("ticking someone adds their row with ratio 1; unticking a non-leader drops it", () => {
  const order = [1, 2, 4];
  const ticked = withMember(config(), order, 2, (m) => ({ ...m, member: true }));
  assert.deepEqual(ticked.members, [{ staffId: 2, member: true, leader: false, ratio: 1, paused: false }]);
  const ratio = withMember(ticked, order, 2, (m) => ({ ...m, ratio: 3 }));
  assert.equal(ratio.members[0].ratio, 3);
  const leader = withMember(ratio, order, 1, (m) => ({ ...m, leader: true }));
  assert.deepEqual(
    leader.members.map((m) => m.staffId),
    [1, 2],
  );
  // A leader who does not take conversations keeps a row; someone neither ticked nor leader loses it.
  const unticked = withMember(leader, order, 2, (m) => ({ ...m, member: false }));
  assert.deepEqual(
    unticked.members.map((m) => m.staffId),
    [1],
  );
});

test("names, percentages and days of the reports", () => {
  const byId = new Map(people.map((p) => [p.id, p]));
  assert.equal(personName(byId, 2), "Trần Thị Bình");
  assert.equal(personName(byId, 99), "Nhân viên #99");
  assert.equal(personName(byId, null), null);
  assert.equal(percent(1, 4), "25%");
  assert.equal(percent(2, 3), "67%");
  assert.equal(percent(0, 0), "–");
  // 23:30 UTC is already the next day in Vietnam (UTC+7).
  const lateUtc = Date.UTC(2026, 11, 18, 23, 30);
  assert.equal(vietnamDay(0, lateUtc), "2026-12-19");
  assert.equal(vietnamDay(1, lateUtc), "2026-12-18");
  assert.equal(vietnamDay(29, lateUtc), "2026-11-20");
});

const stat = (id: number, name: string, over: Partial<AssignmentStat> = {}): AssignmentStat => ({
  id,
  name,
  username: `nv${id}`,
  assigned: 0,
  newCustomers: 0,
  fromOthers: 0,
  handled: 0,
  movedOffline: 0,
  movedLate: 0,
  movedManual: 0,
  holding: 0,
  processing: 0,
  unhandled: 0,
  ...over,
});

test("the tab lists the figures and everyone it can go to, the owner too, most given first", () => {
  const s = state();
  const rows = watchRows({
    stats: {
      from: "",
      to: "",
      newCustomers: 3,
      oldCustomers: 5,
      staff: [stat(2, "Trần Thị Bình", { assigned: 4 }), stat(1, "Nguyễn Văn An", { assigned: 9 }), stat(9, "Đã nghỉ", { assigned: 1 })],
      teams: [],
    },
    teamMode: false,
    people,
    choices: assignChoices(people, s, ""),
    teamChoices: [],
    conversation: s.conversation,
    query: "",
    sort: "assigned",
  });
  assert.deepEqual(
    rows.map((r) => [r.key, r.stat?.assigned ?? null, r.assignable, r.owner]),
    [
      ["1", 9, false, true],
      ["2", 4, true, false],
      ["9", 1, false, false],
      ["4", null, true, false],
    ],
  );
});

test("the tab finds by name or username, sorts by name, and lists teams in team mode", () => {
  const s = state({ conversation: conv(1, { assigneeId: null, teamId: 7 }) });
  const base = { stats: undefined, people, choices: assignChoices(people, s, ""), conversation: s.conversation };
  const staff = watchRows({ ...base, teamMode: false, teamChoices: [], query: "", sort: "name" });
  assert.deepEqual(
    staff.map((r) => r.name),
    ["Nguyễn Văn An", "Phạm Thu Dung", "Trần Thị Bình"],
  );
  assert.deepEqual(
    watchRows({ ...base, teamMode: false, teamChoices: [], query: "nv4", sort: "name" }).map((r) => r.id),
    [4],
  );
  const teams = watchRows({
    ...base,
    teamMode: true,
    teamChoices: [{ id: 8, name: "CSKH VIP" }],
    query: "",
    sort: "holding",
  });
  assert.deepEqual(
    teams.map((r) => [r.key, r.assignable]),
    [["team:8", true]],
  );
});
