"use client";

import { useQuery } from "@tanstack/react-query";
import { AlertCircle, Loader2, Plus, Search } from "lucide-react";
import { useState } from "react";
import { api, HttpError } from "@/lib/api";
import { PlatformBadge } from "@/components/PlatformBadge";
import { useMe } from "@/lib/me";
import { avatarColor, initials } from "@/lib/format";
import { nextPath } from "@/lib/next-path";
import { ofPlatform, type PageDto, type Platform, platformCounts } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";

/** Chọn các pages cần quản lý: which connected pages the inbox, the reports and the settings show. */
export default function ChoosePages() {
  const pages = useQuery({ queryKey: qk.pages, queryFn: async () => (await api.pages()).pages, staleTime: Infinity });
  return (
    <main className="flex min-h-screen items-center justify-center bg-slate-100 p-4">
      <div className="flex h-[min(640px,calc(100vh-2rem))] w-full max-w-[880px] flex-col overflow-hidden rounded-xl bg-white shadow-sm ring-1 ring-slate-200">
        <h1 className="border-b border-slate-200 px-6 py-4 text-lg font-semibold text-slate-900">Chọn các pages cần quản lý</h1>
        {pages.data ? (
          <Chooser pages={pages.data} />
        ) : pages.isError ? (
          <div className="flex flex-1 flex-col items-center justify-center gap-3 text-slate-600">
            Không tải được danh sách page.
            <button type="button" onClick={() => pages.refetch()} className={BLUE}>
              Thử lại
            </button>
          </div>
        ) : (
          <div className="flex flex-1 items-center justify-center text-slate-400">
            <Loader2 className="size-6 animate-spin" />
          </div>
        )}
      </div>
    </main>
  );
}

const BLUE =
  "rounded-md bg-[#3b6fcf] px-5 py-2 font-medium text-white hover:bg-[#2f5db3] disabled:cursor-not-allowed disabled:bg-slate-300";

function Chooser({ pages }: { pages: PageDto[] }) {
  const [platform, setPlatform] = useState<Platform | null>(null);
  const [query, setQuery] = useState("");
  const [chosen, setChosen] = useState(() => new Set(pages.filter((p) => p.selected).map((p) => p.id)));
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const director = useMe()?.role === "director";

  const q = fold(query.trim());
  const shown = ofPlatform(pages, platform).filter((p) => !q || fold(p.name).includes(q) || fold(p.id).includes(q) || fold(p.externalId ?? "").includes(q));
  const allShown = shown.length > 0 && shown.every((p) => chosen.has(p.id));
  const flip = (ids: string[], on: boolean) =>
    setChosen((was) => {
      const next = new Set(was);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });

  const go = async () => {
    if (busy || chosen.size === 0) return;
    setBusy(true);
    setFailed(null);
    try {
      // In the order of the list, which is the order the screens show them in.
      await api.selectPages(pages.filter((p) => chosen.has(p.id)).map((p) => p.id));
      // A full load: everything cached was for the pages chosen before.
      window.location.assign(nextPath(window.location.search, window.location.origin));
    } catch (err) {
      const status = err instanceof HttpError ? err.status : 0;
      setFailed(
        status === 0 ? "Không kết nối được máy chủ. Hãy thử lại." : status >= 500 ? "Máy chủ đang bận. Hãy thử lại." : (err as Error).message,
      );
      setBusy(false);
    }
  };

  const side: [Platform | null, string, number][] = [[null, "Tất cả", pages.length], ...platformCounts(pages)];
  return (
    <>
      <div className="flex min-h-0 flex-1">
        <nav className="w-48 shrink-0 border-r border-slate-200 bg-slate-50 py-2" aria-label="Nền tảng">
          {side.map(([k, name, n]) => (
            <button
              key={k ?? "all"}
              type="button"
              onClick={() => setPlatform(k)}
              aria-current={platform === k}
              className={cn(
                "flex w-full items-center justify-between px-4 py-2.5 text-left hover:bg-slate-100",
                platform === k && "bg-white font-semibold text-[#3b6fcf] shadow-[inset_3px_0_0_#3b6fcf]",
              )}
            >
              <span className="flex items-center gap-2">
                {k && <PlatformBadge platform={k} className="static size-5" />}
                {name}
              </span>
              <span className="text-xs text-slate-500">{n}</span>
            </button>
          ))}
        </nav>

        <section className="flex min-w-0 flex-1 flex-col">
          <div className="flex items-center gap-3 border-b border-slate-200 px-4 py-3">
            <label className="flex cursor-pointer items-center gap-2 font-medium whitespace-nowrap">
              <input
                type="checkbox"
                className="size-4"
                checked={allShown}
                disabled={shown.length === 0}
                onChange={() => flip(shown.map((p) => p.id), !allShown)}
              />
              Chọn tất cả
            </label>
            <div className="relative ml-auto w-56">
              <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-slate-400" />
              <input
                type="search"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="Tìm page"
                aria-label="Tìm page"
                className="w-full rounded-md border border-slate-300 py-1.5 pr-2 pl-8 outline-none focus:border-[#3b6fcf]"
              />
            </div>
            {director ? (
              <a
                href="/settings/pages"
                className="flex items-center gap-1 rounded-md bg-emerald-600 px-3 py-1.5 font-medium whitespace-nowrap text-white hover:bg-emerald-700"
              >
                <Plus className="size-4" />
                Thêm kết nối
              </a>
            ) : (
              <button
                type="button"
                disabled
                title="Chỉ Giám đốc được kết nối page"
                className="flex items-center gap-1 rounded-md bg-emerald-600 px-3 py-1.5 font-medium whitespace-nowrap text-white disabled:cursor-not-allowed disabled:opacity-50"
              >
                <Plus className="size-4" />
                Thêm kết nối
              </button>
            )}
          </div>

          <ul className="min-h-0 flex-1 overflow-y-auto">
            {shown.map((p) => (
              <li key={p.id}>
                <label className="flex cursor-pointer items-center gap-3 border-b border-slate-100 px-4 py-2.5 hover:bg-slate-50">
                  <input
                    type="checkbox"
                    className="size-4"
                    checked={chosen.has(p.id)}
                    onChange={(e) => flip([p.id], e.target.checked)}
                  />
                  <PageAvatar page={p} />
                  <span className="min-w-0">
                    <span className="block truncate font-medium text-slate-900">{p.name}</span>
                    <span className="block truncate text-xs text-slate-500">{p.externalId ?? p.id}</span>
                  </span>
                  {p.status === "token_invalid" && (
                    <span
                      title="Zalo không nhận mã truy cập của page nữa: Giám đốc cần kết nối lại ở Cài đặt › Danh sách pages"
                      className="ml-auto shrink-0 rounded-full bg-red-50 px-2.5 py-0.5 text-xs font-medium text-red-700 ring-1 ring-red-200"
                    >
                      Cần kết nối lại
                    </span>
                  )}
                </label>
              </li>
            ))}
            {shown.length === 0 && (
              <li className="px-4 py-10 text-center text-slate-500">{q
                  ? "Không có page nào khớp."
                  : director
                    ? "Chưa có page nào được kết nối. Hãy kết nối page ở Cài đặt › Danh sách pages › Thêm kết nối."
                    : "Bạn chưa được giao page nào. Hãy nhờ giám đốc giao page ở Cài đặt › Nhân viên."}</li>
            )}
          </ul>
        </section>
      </div>

      <div className="flex items-center gap-3 border-t border-slate-200 px-6 py-3">
        {failed ? (
          <span role="alert" className="flex items-center gap-1.5 text-red-600">
            <AlertCircle className="size-4 shrink-0" />
            {failed}
          </span>
        ) : (
          <span className="text-slate-600">
            Đã chọn <b>{chosen.size}</b>/{pages.length} page
          </span>
        )}
        <button type="button" onClick={go} disabled={busy || chosen.size === 0} className={cn(BLUE, "ml-auto flex items-center gap-2")}>
          {busy && <Loader2 className="size-4 animate-spin" />}
          Truy cập
        </button>
      </div>
    </>
  );
}

function PageAvatar({ page }: { page: PageDto }) {
  return (
    <span className="relative shrink-0">
      {page.avatarUrl ? (
        // eslint-disable-next-line @next/next/no-img-element -- the platform's picture, any host
        <img src={page.avatarUrl} alt="" className="size-10 rounded-full object-cover" />
      ) : (
        <span className={cn("flex size-10 items-center justify-center rounded-full text-sm font-semibold text-white", avatarColor(page.id))}>
          {initials(page.name)}
        </span>
      )}
      <PlatformBadge platform={page.platform} className="absolute -right-1 -bottom-1 size-4.5 ring-2 ring-white" />
    </span>
  );
}
