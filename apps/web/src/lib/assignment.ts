"use client";

import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo } from "react";
import { api, type Person } from "./api";
import { qk } from "./realtime";

/** What the inbox needs to know about the person signed in (Chia hội thoại). */
export function useAssignmentMe() {
  return useQuery({ queryKey: qk.assignmentMe, queryFn: api.assignmentMe, staleTime: 30_000 }).data;
}

/** Everyone conversations can go to, by id, with who is online (refreshed every 30 s). */
export function usePeople() {
  const { data } = useQuery({
    queryKey: qk.people,
    queryFn: api.people,
    staleTime: 20_000,
    refetchInterval: 30_000,
  });
  return useMemo(() => {
    const list = data ?? [];
    return { list, byId: new Map<number, Person>(list.map((p) => [p.id, p])) };
  }, [data]);
}

/** How often the open inbox says it is there; the API counts it as there 60 s after the last time. */
const REPORT_EVERY_MS = 20_000;

/**
 * The open inbox says it is there, and whether it is being used: Vpage stops giving conversations to someone who
 * has not used the inbox for a while ("vắng mặt"). A hidden tab counts as not used.
 */
export function usePresence() {
  useEffect(() => {
    let used = true;
    const mark = () => {
      used = true;
    };
    const events = ["mousemove", "mousedown", "keydown", "wheel", "touchstart"] as const;
    events.forEach((e) => window.addEventListener(e, mark, { passive: true }));
    const report = () => {
      const active = used && !document.hidden;
      used = false;
      void api.presence(active).catch(() => {});
    };
    report();
    const timer = setInterval(report, REPORT_EVERY_MS);
    const onVisible = () => {
      if (!document.hidden) {
        used = true;
        report();
      }
    };
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      clearInterval(timer);
      events.forEach((e) => window.removeEventListener(e, mark));
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, []);
}

/** "Phạm Thị Huyền" for an id, or a placeholder for someone deleted. */
export function personName(people: Map<number, Person>, id: number | null | undefined) {
  if (id == null) return null;
  return people.get(id)?.displayName ?? `Nhân viên #${id}`;
}

/** A day "YYYY-MM-DD" in Vietnam time, `back` days before today. */
export function vietnamDay(back = 0) {
  const d = new Date(Date.now() + 7 * 3600_000 - back * 86400_000);
  return d.toISOString().slice(0, 10);
}

/** The ranges of Theo dõi nhân viên. */
export const STAT_RANGES = [
  { key: "today", label: "Hôm nay", from: () => vietnamDay(), to: () => vietnamDay() },
  { key: "yesterday", label: "Hôm qua", from: () => vietnamDay(1), to: () => vietnamDay(1) },
  { key: "7d", label: "7 ngày qua", from: () => vietnamDay(6), to: () => vietnamDay() },
  { key: "30d", label: "30 ngày qua", from: () => vietnamDay(29), to: () => vietnamDay() },
] as const;

/** "75%", or "–" with nothing given. */
export function percent(part: number, whole: number) {
  return whole > 0 ? `${Math.round((part * 100) / whole)}%` : "–";
}
