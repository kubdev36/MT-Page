// Chia hội thoại (ADR-028), the rules the screens apply, without React: to whom a conversation may be given, which
// pages a configuration may take, how a member row changes. Who sees which conversation is canSee in timeline.ts.
// The unit tests run these in Node; the API checks all of it again.

import type {
  AssignmentConfig,
  AssignmentMe,
  AssignmentMember,
  AssignMode,
  AssignmentStat,
  AssignmentStats,
  ConversationAssignment,
  Person,
} from "./api.ts";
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
      fold(`${p.displayName} ${p.username ?? ""}`).includes(needle),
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

/** How the list of the tab "Chia hội thoại" is ordered: the most first, then by name. */
export type WatchSort = "assigned" | "handled" | "holding" | "unhandled" | "name";

/** One line of the tab "Chia hội thoại": a person (or a team), their figures of the range, what can be done with it. */
export type WatchRow = {
  /** As assignTarget takes it: a staff id, or "team:<id>". */
  key: string;
  team: boolean;
  id: number;
  name: string;
  username: string | null;
  /** `null`: not in the figures (not in a configuration, or the person may not see them). */
  stat: AssignmentStat | null;
  /** The conversation can be given to them. */
  assignable: boolean;
  /** They hold the conversation now. */
  owner: boolean;
};

/**
 * The lines of the tab: everyone of the figures (in "Chia theo nhóm", the teams), and everyone the conversation can
 * go to, plus its owner; found by name or username, ordered by `sort`.
 */
export function watchRows(input: {
  stats: AssignmentStats | undefined;
  teamMode: boolean;
  people: Person[];
  choices: Person[];
  teamChoices: { id: number; name: string }[];
  conversation: { assigneeId?: number | null; teamId?: number | null };
  query: string;
  sort: WatchSort;
}): WatchRow[] {
  const { stats, teamMode, people, choices, teamChoices, conversation: c, query, sort } = input;
  const rows = new Map<number, WatchRow>();
  const add = (id: number, name: string, username: string | null, stat: AssignmentStat | null) => {
    if (rows.has(id)) return;
    rows.set(id, {
      key: teamMode ? `team:${id}` : String(id),
      team: teamMode,
      id,
      name,
      username,
      stat,
      assignable: teamMode ? teamChoices.some((t) => t.id === id) : choices.some((p) => p.id === id),
      owner: teamMode ? c.assigneeId == null && c.teamId === id : c.assigneeId === id,
    });
  };
  for (const s of (teamMode ? stats?.teams : stats?.staff) ?? []) add(s.id, s.name, s.username, s);
  if (teamMode) {
    for (const t of teamChoices) add(t.id, t.name, null, null);
  } else {
    const owner = people.find((p) => p.id === c.assigneeId);
    for (const p of owner ? [owner, ...choices] : choices) add(p.id, p.displayName, p.username ?? null, null);
  }
  const needle = fold(query.trim());
  const found = [...rows.values()].filter((r) => fold(`${r.name} ${r.username ?? ""}`).includes(needle));
  const byName = (a: WatchRow, b: WatchRow) => a.name.localeCompare(b.name, "vi");
  if (sort === "name") return found.sort(byName);
  return found.sort((a, b) => (b.stat?.[sort] ?? 0) - (a.stat?.[sort] ?? 0) || byName(a, b));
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
