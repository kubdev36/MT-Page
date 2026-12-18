"use client";

import { useQuery } from "@tanstack/react-query";
import { useMemo, useSyncExternalStore } from "react";
import { api, type ConversationDto, type Label, type LabelGroup } from "./api";
import { qk } from "./realtime";

type LabelState = Pick<ConversationDto, "labelIds" | "labelsVersion">;
type States = ReadonlyMap<number, LabelState>;

/**
 * The latest labels of conversations that changed, by conversation id. One conversation can be in several query results
 * (list, search, filter, the open one): this is newer than any of them, so none has to be updated.
 */
const NONE: States = new Map();
let states: States = NONE;
const listeners = new Set<() => void>();

/** Take the labels from an event or an answer, unless a later change is known. */
export function noteLabels({ id, labelIds, labelsVersion }: ConversationDto) {
  if (labelsVersion <= (states.get(id)?.labelsVersion ?? 0)) return;
  states = new Map(states).set(id, { labelIds, labelsVersion });
  listeners.forEach((l) => l());
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export function withLabels(known: States, c: ConversationDto): ConversationDto {
  const latest = known.get(c.id);
  return latest && latest.labelsVersion > c.labelsVersion
    ? { ...c, ...latest }
    : c;
}

/** Conversations with any of these labels, or without one. `null` = all. */
export type LabelFilter = number[] | "none" | null;

export function matchesLabels(
  c: ConversationDto,
  filter: LabelFilter,
  existing: ReadonlyMap<number, Label>,
) {
  if (filter === null) return true;
  return filter === "none"
    ? !c.labelIds.some((id) => existing.has(id))
    : c.labelIds.some((id) => filter.includes(id));
}

const NO_GROUPS: LabelGroup[] = [];

/** Every label, with those switched off, and `states` for withLabels. */
export function useLabels() {
  const { data, error, isPending } = useQuery({
    queryKey: qk.labelGroups,
    queryFn: api.labelGroups,
    staleTime: Infinity,
  });
  const groups = data?.items ?? NO_GROUPS;
  const latest = useSyncExternalStore(
    subscribe,
    () => states,
    () => NONE,
  );
  // In display order. Ids of deleted labels are not in here.
  const ids: ReadonlyMap<number, Label> = useMemo(
    () => new Map(groups.flatMap((g) => g.labels).map((l) => [l.id, l])),
    [groups],
  );
  return useMemo(
    () => ({
      groups,
      error,
      isPending,
      states: latest,
      ids,
      /** In the order of the settings, without deleted ones. */
      named: (wanted: number[]): Label[] =>
        wanted.length === 0
          ? []
          : [...ids.values()].filter((l) => wanted.includes(l.id)),
      /** The filter without deleted labels. Until the labels are loaded nothing can be said. */
      existing: (filter: LabelFilter): LabelFilter => {
        if (!Array.isArray(filter) || isPending) return filter;
        const left = filter.filter((id) => ids.has(id));
        return left.length > 0 ? left : null;
      },
    }),
    [groups, error, isPending, latest, ids],
  );
}

/** One key goes with Alt; a longer code is typed in the box Ctrl + Alt opens, then Enter. */
export const shortcutText = (shortcut: string) =>
  shortcut.length === 1 ? `Alt + ${shortcut}` : `Ctrl + Alt, ${shortcut}`;
