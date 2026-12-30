"use client";

import { useQuery } from "@tanstack/react-query";
import { usePathname } from "next/navigation";
import { useEffect } from "react";
import { api } from "@/lib/api";
import { choosePagesUrl, setPages } from "@/lib/pages";
import { qk } from "@/lib/realtime";

/** Screens that open before the pages are known: signing in, and choosing them. */
const OPEN = ["/login", "/pages"];
/**
 * Screens that need no page chosen: Danh sách pages, where a director connects the first page, and where Zalo sends
 * the browser back to (a redirect to the chooser would lose the code).
 */
const WITHOUT_CHOICE = (path: string) => path === "/settings/pages" || path.startsWith("/settings/pages/");

/**
 * Every other screen waits for the pages (lib/pages), and sends the person to "Chọn các pages cần quản lý"
 * while they have chosen none.
 */
export function PagesGate({ children }: { children: React.ReactNode }) {
  const path = usePathname();
  const open = OPEN.includes(path);
  // The same query as the screen to choose them (app/pages): its answer must not send that screen away.
  const pages = useQuery({ queryKey: qk.pages, queryFn: async () => (await api.pages()).pages, enabled: !open, staleTime: Infinity });
  // In render, not in queryFn: a module reloaded (Fast Refresh) or a cached answer still fills lib/pages.
  if (pages.data) setPages(pages.data);
  const none = !open && !WITHOUT_CHOICE(path) && pages.data !== undefined && !pages.data.some((p) => p.selected);
  useEffect(() => {
    if (none) window.location.replace(choosePagesUrl(window.location.pathname + window.location.search));
  }, [none]);

  if (open) return children;
  if (pages.isError)
    return (
      <main className="flex min-h-screen flex-col items-center justify-center gap-3 text-slate-600">
        Không tải được danh sách page.
        <button
          type="button"
          onClick={() => pages.refetch()}
          className="rounded-md bg-[#3b6fcf] px-4 py-1.5 font-medium text-white hover:bg-[#2f5db3]"
        >
          Thử lại
        </button>
      </main>
    );
  if (pages.data === undefined || none) return null;
  return children;
}
