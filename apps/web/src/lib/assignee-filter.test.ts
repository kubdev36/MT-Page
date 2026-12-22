import assert from "node:assert/strict";
import { test } from "node:test";
import { chosenCount, matchesAssignees, readAssignees, writeAssignees } from "./assignee-filter.ts";

test("the filter is read from and written to the comma list of the API", () => {
  assert.deepEqual(readAssignees(""), { unassigned: false, staff: [], teams: [] });
  const c = readAssignees("none, 5,me,team:2,5", 7);
  assert.deepEqual(c, { unassigned: true, staff: [5, 7], teams: [2] });
  assert.equal(writeAssignees(c), "none,5,7,team:2");
  assert.equal(chosenCount(c), 4);
  assert.equal(writeAssignees({ unassigned: false, staff: [], teams: [] }), "");
});

test("a conversation is kept when one of the choices holds", () => {
  const waiting = { assigneeId: null, teamId: null };
  const five = { assigneeId: 5, teamId: null };
  const team = { assigneeId: null, teamId: 2 };
  assert.equal(matchesAssignees(five, ""), true);
  assert.equal(matchesAssignees(waiting, "none,5"), true);
  assert.equal(matchesAssignees(five, "none,5"), true);
  assert.equal(matchesAssignees(team, "none,5"), false);
  assert.equal(matchesAssignees(team, "team:2"), true);
  assert.equal(matchesAssignees(five, "me", 5), true);
  assert.equal(matchesAssignees(five, "me"), false);
});
