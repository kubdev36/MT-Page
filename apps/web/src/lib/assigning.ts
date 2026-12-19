// Chia hội thoại (ADR-028), the rules the screens apply, without React: to whom a conversation may be given, which
// pages a configuration may take, how a member row changes. Who sees which conversation is canSee in timeline.ts.
// The unit tests run these in Node; the API checks all of it again.

import type { AssignmentConfig, AssignmentMe, AssignmentMember, AssignMode, ConversationAssignment, Person } from "./api.ts";
import { fold } from "./search.ts";

/** "Phạm Thị Huyền" for an id, or a placeholder for someone deleted. */
export function personName(people: Map<number, Person>, id: number | null | undefined) {
  if (id == null) return null;
  return people.get(id)?.displayName ?? `Nhân viên #${id}`;
}

/** A day "YYYY-MM-DD" in Vietnam time, `back` days before today (or before `now`). */
export function vietnamDay(back = 0, now = Date.now()) {
  const d = new Date(now + 7 * 3600_000 - back * 86400_000);
  return d.toISOString().slice(0, 10);
}

/** "75%", or "–" with nothing given. */
export function percent(part: number, whole: number) {
  return whole > 0 ? `${Math.round((part * 100) / whole)}%` : "–";
}

/**
 * Whom the conversation can go to, for the search typed: not someone locked, not its owner, and with only the right
 * to transfer, only the ones the configuration lists.
 */
export function assignChoices(people: Person[], state: Pick<ConversationAssignment, "conversation" | "can" | "to">, query: string) {
  const needle = fold(query.trim());
  return people.filter(
    (p) =>
      !p.locked &&
      p.id !== state.conversation.assigneeId &&
      (state.can === "any" || state.to.includes(p.id)) &&
      fold(`${p.displayName} ${p.username}`).includes(needle),
  );
}

/** The teams it can go to: in "Chia theo nhóm", for someone who may give it to anyone. */
export function teamChoices(
  teams: AssignmentMe["teams"],
  state: Pick<ConversationAssignment, "conversation" | "can">,
  mode: AssignMode | undefined,
  query: string,
) {
  if (state.can !== "any" || mode !== "team") return [];
  const needle = fold(query.trim());
  return teams.filter((t) => t.id !== state.conversation.teamId && fold(t.name).includes(needle));
}

/** The choice of the assignment tab as the API takes it: "none" (back to waiting), "team:<id>", or a staff id. */
export function assignTarget(picked: string): { staffId?: number; teamId?: number } {
  if (picked === "none") return {};
  if (picked.startsWith("team:")) return { teamId: Number(picked.slice(5)) };
  return { staffId: Number(picked) };
}

/** A page is in one configuration of a mode only: the pages the others of `mode` hold, with the name of the one. */
export function takenPages(configs: AssignmentConfig[], mode: AssignMode, current: AssignmentConfig) {
  return new Map(configs.filter((c) => c.mode === mode && c !== current).flatMap((c) => c.channels.map((ch) => [ch, c.name] as const)));
}

/** Members first, in list order, then the others by the order given. */
export function ordered(config: AssignmentConfig, people: Person[]) {
  const byId = new Map(people.map((p) => [p.id, p]));
  const listed = config.members.map((m) => m.staffId).filter((id) => byId.has(id));
  const rest = people.filter((p) => !listed.includes(p.id)).map((p) => p.id);
  return [...listed, ...rest].map((id) => byId.get(id)!);
}

/** The member row of someone, or a blank one. */
export function memberOf(config: AssignmentConfig, id: number): AssignmentMember {
  return config.members.find((m) => m.staffId === id) ?? { staffId: id, member: false, leader: false, ratio: 1, paused: false };
}

/** Rows in the order of `order`; rows that are neither ticked nor leader are dropped. */
export function withMember(
  config: AssignmentConfig,
  order: number[],
  id: number,
  change: (m: AssignmentMember) => AssignmentMember,
): AssignmentConfig {
  const rows = new Map(config.members.map((m) => [m.staffId, m]));
  rows.set(id, change(memberOf(config, id)));
  return {
    ...config,
    members: order.map((x) => rows.get(x)).filter((m): m is AssignmentMember => !!m && (m.member || m.leader)),
  };
}
