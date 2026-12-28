"use client";

import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { ChevronDown, ChevronLeft, ChevronRight, FileSpreadsheet } from "lucide-react";
import { useState } from "react";
import { DateRangePicker } from "@/components/reports/DateRangePicker";
import { api, HttpError, type LoginKind } from "@/lib/api";
import { explain } from "@/lib/errors";
import { vietnamDay } from "@/lib/assignment";
import { historyCsv, KINDS, kindOf, PAGE, personOf, refused, when } from "@/lib/login-history";
import { qk } from "@/lib/realtime";
import { cn } from "@/lib/utils";

/** Everything at once for "Xuất excel", as the API allows. */
const EXPORT_LIMIT = 20_000;

const retry = (n: number, e: unknown) => !(e instanceof HttpError && e.status >= 400 && e.status < 500) && n < 2;

/**
 * Cài đặt > Lịch sử đăng nhập/đăng xuất, like Vpage's: who signed in or out, when, from where, with which browser;
 * also the refused sign-ins. Kept 90 days.
 */
export function LoginHistory() {
  // Vpage opens on the current month.
  const [draft, setDraft] = useState<{ from: string; to: string; kind: LoginKind }>({
    from: `${vietnamDay().slice(0, 8)}01`,
    to: vietnamDay(),
    kind: "",
  });
  const [applied, setApplied] = useState(draft);
  const [page, setPage] = useState(0);
  const [exporting, setExporting] = useState(false);
  const [exportError, setExportError] = useState<string | null>(null);

  const list = useQuery({
    queryKey: qk.loginHistory(applied.from, applied.to, applied.kind, page),
    queryFn: () => api.loginHistory(applied.from, applied.to, applied.kind, page * PAGE, PAGE),
    placeholderData: keepPreviousData,
    retry,
  });
  const total = list.data?.total ?? 0;
  const pages = Math.max(1, Math.ceil(total / PAGE));
  const badRange = draft.from === "" || draft.to === "" || draft.from > draft.to;
  const refusedMessage = list.error instanceof HttpError && list.error.status >= 400 && list.error.status < 500 ? list.error.message : null;

  const filter = () => {
    setApplied(draft);
    setPage(0);
  };

  const exportCsv = async () => {
    setExporting(true);
    setExportError(null);
    try {
      const all = await api.loginHistory(applied.from, applied.to, applied.kind, 0, EXPORT_LIMIT);
      const url = URL.createObjectURL(new Blob([historyCsv(all.items)], { type: "text/csv;charset=utf-8" }));
      const a = document.createElement("a");
      a.href = url;
      a.download = `lich-su-dang-nhap_${applied.from}_${applied.to}.csv`;
      a.click();
      URL.revokeObjectURL(url);
    } catch (e) {
      setExportError(explain(e, "Chưa xuất được file. Hãy thử lại."));
    } finally {
      setExporting(false);
    }
  };

  return (
    <div className="flex min-h-full flex-col rounded-md bg-white text-sm">
      <div className="rounded-t-md bg-[#eef0f3]">
        <div className="flex flex-wrap items-center justify-end gap-3 px-5 pt-5">
          <label className="relative">
            <span className="sr-only">Loại log</span>
            <select
              value={draft.kind}
              onChange={(e) => setDraft({ ...draft, kind: e.target.value as LoginKind })}
              className="h-10 w-44 appearance-none rounded-md border border-slate-300 bg-white pl-3 pr-8 focus:border-[#1677ff] focus:outline-none"
            >
              {KINDS.map(([k, l]) => (
                <option key={k} value={k}>
                  {k === "" ? "Loại log: Tất cả" : l}
                </option>
              ))}
            </select>
            <ChevronDown className="pointer-events-none absolute right-2.5 top-3 size-4 text-slate-500" />
          </label>
          <DateRangePicker from={draft.from} to={draft.to} onChange={(from, to) => setDraft({ ...draft, from, to })} />
          <button
            onClick={filter}
            disabled={badRange}
            className="h-10 rounded-md bg-[#1ea59a] px-5 font-medium text-white hover:bg-[#178f85] disabled:opacity-50"
          >
            Lọc
          </button>
        </div>
        <div className="flex flex-wrap items-center gap-3 px-5 py-4">
          <button
            onClick={exportCsv}
            disabled={exporting || total === 0}
            className="flex h-10 items-center gap-2 rounded border border-slate-300 bg-white px-4 hover:bg-slate-50 disabled:opacity-50"
          >
            <FileSpreadsheet className="size-4 text-emerald-700" />
            {exporting ? "Đang xuất..." : "Xuất excel"}
          </button>
          {exportError && <span className="text-red-600">Không xuất được: {exportError}</span>}
          <span className="ml-auto">
            Số lượng: <span className="font-medium tabular-nums">{list.data ? total.toLocaleString("vi-VN") : "…"}</span>
          </span>
        </div>
      </div>

      {refusedMessage ? (
        <p className="m-5 rounded-md bg-amber-50 px-4 py-3 text-amber-800">{refusedMessage}</p>
      ) : list.isError ? (
        <p className="m-5 rounded-md bg-red-50 px-4 py-3 text-red-700">Không tải được lịch sử. Hãy thử lại.</p>
      ) : (
        <>
          <div className="overflow-x-auto">
            <table className="w-full min-w-[900px] table-fixed border-collapse">
              <colgroup>
                <col className="w-[13%]" />
                <col className="w-[27%]" />
                <col className="w-[15%]" />
                <col className="w-[12%]" />
                <col />
              </colgroup>
              <thead>
                <tr className="border-y border-slate-300 bg-slate-50">
                  {["Loại log", "Người thao tác", "Ngày tạo", "IP", "userAgent"].map((h) => (
                    <th key={h} className="border-r border-slate-200 px-3 py-2.5 text-center font-semibold last:border-r-0">
                      {h}
                    </th>
                  ))}
                </tr>
              </thead>
              <tbody className={cn(list.isPlaceholderData && "opacity-60")}>
                {list.isPending ? (
                  <tr>
                    <td colSpan={5} className="px-3 py-10 text-center text-slate-500">
                      Đang tải...
                    </td>
                  </tr>
                ) : list.data?.items.length === 0 ? (
                  <tr>
                    <td colSpan={5} className="px-3 py-10 text-center text-slate-500">
                      Không có lần đăng nhập, đăng xuất nào trong khoảng thời gian này.
                    </td>
                  </tr>
                ) : (
                  list.data?.items.map((e) => (
                    <tr key={e.id} className="border-b border-slate-200 hover:bg-slate-50">
                      <td className={cn("border-r border-slate-200 px-3 py-3", refused(e) && "text-red-600")}>{kindOf(e)}</td>
                      <td className="truncate border-r border-slate-200 px-3 py-3" title={personOf(e)}>
                        {personOf(e)}
                      </td>
                      <td className="border-r border-slate-200 px-3 py-3 tabular-nums">{when(e.at)}</td>
                      <td className="border-r border-slate-200 px-3 py-3 tabular-nums">{e.ip ?? "—"}</td>
                      <td className="truncate px-3 py-3" title={e.userAgent ?? undefined}>
                        {e.userAgent ?? "—"}
                      </td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
          {pages > 1 && (
            <div className="flex items-center justify-end gap-2 px-5 py-3">
              <button
                onClick={() => setPage(page - 1)}
                disabled={page === 0}
                aria-label="Trang trước"
                className="grid size-8 place-items-center rounded border border-slate-300 hover:bg-slate-50 disabled:opacity-40"
              >
                <ChevronLeft className="size-4" />
              </button>
              <span className="tabular-nums">
                Trang {page + 1} / {pages}
              </span>
              <button
                onClick={() => setPage(page + 1)}
                disabled={page + 1 >= pages}
                aria-label="Trang sau"
                className="grid size-8 place-items-center rounded border border-slate-300 hover:bg-slate-50 disabled:opacity-40"
              >
                <ChevronRight className="size-4" />
              </button>
            </div>
          )}
        </>
      )}
    </div>
  );
}
