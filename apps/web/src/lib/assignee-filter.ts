// "Lọc hội thoại được phân công": the filter as the API takes it, staff ids, "me", "team:<id>" and "none" (waiting)
// separated by commas; a conversation is kept if one of them holds, "" keeps all.

export type AssigneeChoice = { unassigned: boolean; staff: number[]; teams: number[] };

/** `me`: the signed-in person's id, for "me". */
export function readAssignees(filter: string, me?: number): AssigneeChoice {
  const out: AssigneeChoice = { unassigned: false, staff: [], teams: [] };
  for (const raw of filter.split(",")) {
    const part = raw.trim();
    if (part === "none") out.unassigned = true;
    else if (part === "me") {
      if (me !== undefined) out.staff.push(me);
    } else if (part.startsWith("team:")) out.teams.push(Number(part.slice(5)));
    else if (part !== "") out.staff.push(Number(part));
  }
  out.staff = [...new Set(out.staff.filter(Number.isFinite))];
  out.teams = [...new Set(out.teams.filter(Number.isFinite))];
  return out;
}

export function writeAssignees(c: AssigneeChoice): string {
  return [...(c.unassigned ? ["none"] : []), ...c.staff.map(String), ...c.teams.map((t) => `team:${t}`)].join(",");
}

/** How many are chosen, for "Lọc (n)". */
export const chosenCount = (c: AssigneeChoice) => (c.unassigned ? 1 : 0) + c.staff.length + c.teams.length;

/** Whether the filter keeps a conversation, as the server would. */
export function matchesAssignees(c: { assigneeId?: number | null; teamId?: number | null }, filter: string, me?: number) {
  if (filter.trim() === "") return true;
  const f = readAssignees(filter, me);
  return (
    (f.unassigned && c.assigneeId == null && c.teamId == null) ||
    (c.assigneeId != null && f.staff.includes(c.assigneeId)) ||
    (c.teamId != null && f.teams.includes(c.teamId))
  );
}
