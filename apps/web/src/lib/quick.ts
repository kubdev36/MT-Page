"use client";

import { useQuery } from "@tanstack/react-query";
import {
  api,
  type QuickGroup,
  type QuickMessage,
  type QuickMessageInput,
} from "./api";
import { qk } from "./realtime";
import { fold } from "./search";

const NONE: QuickGroup[] = [];

export function useQuickGroups() {
  const { data, error, isPending } = useQuery({
    queryKey: qk.quickGroups,
    queryFn: api.quickGroups,
    staleTime: Infinity,
  });
  return { groups: data?.items ?? NONE, error, isPending };
}

/** Vpage "/STT": the number of each one without a shortcut, as its place among the enabled ones, from 1. */
export function quickNumbers(
  group: QuickGroup | undefined,
): ReadonlyMap<number, string> {
  if (!group?.autoNumbers) return NO_NUMBERS;
  return new Map(
    group.messages
      .filter((m) => m.enabled)
      .flatMap((m, i): [number, string][] =>
        m.shortcut ? [] : [[m.id, String(i + 1)]],
      ),
  );
}
const NO_NUMBERS: ReadonlyMap<number, string> = new Map();

/** What is typed after "/": its own shortcut, or its number. */
export const shortcutOf = (
  m: QuickMessage,
  numbers: ReadonlyMap<number, string>,
) => m.shortcut ?? numbers.get(m.id) ?? null;

/** Those an agent can use in this channel, in display order, with their numbers. */
export function useQuickMessages(channelId: string) {
  const { groups } = useQuickGroups();
  const group = groups.find((g) => g.channels.includes(channelId));
  return {
    messages: group?.messages.filter((m) => m.enabled) ?? NO_MESSAGES,
    numbers: quickNumbers(group),
    autoNumbers: group?.autoNumbers ?? true,
  };
}
const NO_MESSAGES: QuickMessage[] = [];

export type QuickSearchBy = "all" | "shortcut" | "title" | "content";

export const QUICK_SEARCH_BY: Record<QuickSearchBy, string> = {
  all: "Tất cả",
  shortcut: "Phím tắt",
  title: "Tiêu đề",
  content: "Nội dung",
};

/** Of one category (`null` = all). Shortcuts that start with the text first, then those that contain it where `by` says. */
export function findQuick(
  messages: QuickMessage[],
  text: string,
  by: QuickSearchBy = "all",
  category: string | null = null,
  numbers: ReadonlyMap<number, string> = NO_NUMBERS,
): QuickMessage[] {
  const pool =
    category === null
      ? messages
      : messages.filter((m) => m.category === category);
  const needle = fold(text.trim().replace(/^\//, ""));
  if (!needle) return pool;
  const fields = (m: QuickMessage) =>
    by === "shortcut"
      ? [shortcutOf(m, numbers) ?? ""]
      : by === "title"
        ? [m.title]
        : by === "content"
          ? [m.content, ...m.children.map((c) => c.content)]
          : [
              shortcutOf(m, numbers) ?? "",
              m.title,
              m.category ?? "",
              m.content,
              ...m.children.map((c) => c.content),
            ];
  const starts =
    by === "all" || by === "shortcut"
      ? pool.filter((m) => shortcutOf(m, numbers)?.startsWith(needle))
      : [];
  const contains = pool.filter(
    (m) =>
      !starts.includes(m) && fields(m).some((s) => fold(s).includes(needle)),
  );
  const exact = starts.filter((m) => shortcutOf(m, numbers) === needle);
  return [...exact, ...starts.filter((m) => !exact.includes(m)), ...contains];
}

/** The keywords a quick message may have, as Vpage writes them. */
export const QUICK_KEYWORDS = [
  "{STAFF_NAME}",
  "{FULL_NAME}",
  "{SPIN_1|SPIN_2}",
];

/** Its text for this customer: names filled in, and one of the words of each {a|b|c} picked at random. */
export const fillQuick = (
  text: string,
  names: { staff: string; customer: string },
) =>
  text
    .replaceAll("{STAFF_NAME}", names.staff)
    .replaceAll("{FULL_NAME}", names.customer)
    .replace(/\{([^{}]*\|[^{}]*)\}/g, (_, words: string) => {
      const all = words.split("|");
      return all[Math.floor(Math.random() * all.length)];
    });

/** Searched in the settings: by shortcut, title, category or text. */
export const matchesQuick = (m: QuickMessage, needle: string) =>
  !needle ||
  [
    m.shortcut ? `/${m.shortcut}` : "",
    m.title,
    m.category ?? "",
    m.content,
    ...m.children.map((c) => c.content),
  ].some((s) => fold(s).includes(needle));

/** What the API takes to store it again, changed. */
export const asInput = (
  m: QuickMessage,
  change: Partial<QuickMessageInput> = {},
): QuickMessageInput => ({
  shortcut: m.shortcut,
  title: m.title,
  background: m.background,
  color: m.color,
  category: m.category,
  position: m.position,
  content: m.content,
  attachmentIds: m.attachments.map((a) => a.id),
  children: m.children.map((c) => ({
    content: c.content,
    attachmentIds: c.attachments.map((a) => a.id),
  })),
  enabled: m.enabled,
  textFirst: m.textFirst,
  version: m.version,
  ...change,
});
