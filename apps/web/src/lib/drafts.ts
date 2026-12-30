"use client";

import { useSyncExternalStore } from "react";
import type { MessageDto } from "./api";
import type { PickedFile } from "./files";

/** Sent right after the reply: the child messages of a quick message. */
export type Following = { content: string; files: PickedFile[]; textFirst: boolean };

/**
 * What the agent has not sent yet, by convKey. Kept between conversations, and across a reload in this browser
 * (localStorage, one entry per person signed in) once openDrafts was called. Pictures and files picked on this
 * computer are not kept across a reload: a browser cannot store them there. Those of a quick message are.
 */
export type Draft = { text: string; picked: PickedFile[]; following: Following[]; quoting: MessageDto | null; textFirst: boolean };

/** A draft left this long is dropped: the conversation has moved on. */
const KEEP_MS = 7 * 24 * 60 * 60 * 1000;
/** Saved this long after the last key press, and when the page goes away. */
const WRITE_AFTER_MS = 400;

type Stored = Record<string, { at: number; draft: Draft }>;

const drafts = new Map<string, Draft>();
const changedAt = new Map<string, number>();
/** Changed since the last write: only these are written, so another tab's drafts stay. */
const touched = new Set<string>();
const NONE: ReadonlyMap<string, Draft> = new Map();
let published = NONE;
const listeners = new Set<() => void>();
let owner: number | null = null;
let timer: ReturnType<typeof setTimeout> | undefined;
let listening = false;

const storageKey = (staffId: number) => `mtm.drafts.v1.${staffId}`;

export const draftOf = (key: string): Draft => drafts.get(key) ?? { text: "", picked: [], following: [], quoting: null, textFirst: false };

const hasContent = (d: Draft) => !!d.text.trim() || d.picked.length > 0 || d.following.length > 0 || !!d.quoting;

/** What can go into localStorage: not a file picked on this computer (`file`, an object URL that ends with the page). */
export function storable(d: Draft): Draft {
  const kept = (files: PickedFile[]) => files.filter((f) => !f.file);
  return { ...d, picked: kept(d.picked), following: d.following.map((f) => ({ ...f, files: kept(f.files) })) };
}

const isDraft = (d: unknown): d is Draft => {
  const x = d as Draft | null;
  return !!x && typeof x.text === "string" && Array.isArray(x.picked) && Array.isArray(x.following) && typeof x.textFirst === "boolean";
};

/** Those still in date, whatever another version or a hand left there. */
export function readStored(raw: string | null, now: number): Stored {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw ?? "{}");
  } catch {
    return {};
  }
  if (!parsed || typeof parsed !== "object") return {};
  const kept: Stored = {};
  for (const [key, s] of Object.entries(parsed as Record<string, { at?: unknown; draft?: unknown }>)) {
    if (typeof s?.at === "number" && now - s.at < KEEP_MS && isDraft(s.draft)) kept[key] = { at: s.at, draft: s.draft };
  }
  return kept;
}

function write() {
  clearTimeout(timer);
  timer = undefined;
  if (owner === null || touched.size === 0) return;
  const now = Date.now();
  try {
    const stored = readStored(localStorage.getItem(storageKey(owner)), now);
    for (const key of touched) {
      const d = drafts.get(key);
      const kept = d && storable(d);
      if (kept && hasContent(kept)) stored[key] = { at: changedAt.get(key) ?? now, draft: kept };
      else delete stored[key];
    }
    if (Object.keys(stored).length === 0) localStorage.removeItem(storageKey(owner));
    else localStorage.setItem(storageKey(owner), JSON.stringify(stored));
    touched.clear();
  } catch {
    // Storage full or turned off: the drafts stay in memory, as before.
  }
}

/**
 * The person signed in is known: their drafts of an earlier visit come back. Called while the inbox renders,
 * before a conversation opens; again for the same person, it does nothing.
 */
export function openDrafts(staffId: number) {
  if (owner === staffId || typeof window === "undefined") return;
  if (owner !== null) {
    // Someone else signed in on this page: what was typed before is not theirs.
    write();
    // Files picked on this computer are object URLs, held until released (as files.ts `release`).
    for (const d of drafts.values()) {
      for (const f of [...d.picked, ...d.following.flatMap((x) => x.files)]) if (f.file) URL.revokeObjectURL(f.url);
    }
    drafts.clear();
    changedAt.clear();
  }
  owner = staffId;
  for (const [key, s] of Object.entries(readStored(localStorage.getItem(storageKey(staffId)), Date.now()))) {
    if (drafts.has(key)) continue; // typed in this page already: newer
    drafts.set(key, s.draft);
    changedAt.set(key, s.at);
  }
  // Read by the list as it renders next; no one to tell yet.
  published = new Map(drafts);
  if (!listening) window.addEventListener("pagehide", write);
  listening = true;
}

/** Called on every key press, so the list is not told (see publishDrafts) and the write waits a little. */
export function saveDraft(key: string, draft: Draft) {
  const before = drafts.get(key);
  if (hasContent(draft)) drafts.set(key, draft);
  else if (before) drafts.delete(key);
  else return; // nothing there, nothing typed
  changedAt.set(key, Date.now());
  touched.add(key);
  if (owner === null) return;
  clearTimeout(timer);
  timer = setTimeout(write, WRITE_AFTER_MS);
}

/** When the agent leaves a conversation: the list shows its draft from then on. */
export function publishDrafts() {
  published = new Map(drafts);
  listeners.forEach((l) => l());
}

const subscribe = (l: () => void) => {
  listeners.add(l);
  return () => listeners.delete(l);
};

export const useDrafts = () =>
  useSyncExternalStore(
    subscribe,
    () => published,
    () => NONE,
  );
