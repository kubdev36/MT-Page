import { useQuery } from "@tanstack/react-query";
import { Search, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api } from "@/lib/api";
import { LABEL_MATCHES, type LabelFilter, type LabelMatch, useLabels } from "@/lib/labels";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { LabelChip } from "../LabelChip";

/**
 * "Lọc hội thoại theo nhãn", as in Vpage: how the chosen labels match on the left, every label with how many
 * conversations have it on the right. Nothing changes until "Xác nhận"; closing otherwise keeps the filter as it was.
 */
export function LabelFilterPanel({
  filter,
  onFilter,
  match,
  onMatch,
  onClose,
}: {
  filter: LabelFilter;
  onFilter: (f: LabelFilter) => void;
  match: LabelMatch;
  onMatch: (m: LabelMatch) => void;
  onClose: () => void;
}) {
  const { groups } = useLabels();
  // Fresh each time it opens: labels go on and off all day.
  const counts = useQuery({ queryKey: qk.labelCounts, queryFn: api.labelCounts, staleTime: 0 });
  const countOf = useMemo(() => new Map((counts.data?.items ?? []).map((c) => [c.labelId, c.count])), [counts.data]);
  const [q, setQ] = useState("");
  // The choice being made, applied by "Xác nhận".
  const [draft, setDraft] = useState<LabelFilter>(filter);
  const [draftMatch, setDraftMatch] = useState<LabelMatch>(match);
  const confirm = () => {
    onFilter(draft);
    onMatch(draftMatch);
    onClose();
  };
  const clear = () => {
    onFilter(null);
    onMatch("any");
    onClose();
  };
  const needle = fold(q.trim());
  const none = draft === "none";
  const chosen = Array.isArray(draft) ? draft : [];
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  // A label in several groups is listed once.
  const all = useMemo(() => {
    const seen = new Map<number, (typeof groups)[number]["labels"][number]>();
    for (const g of groups) for (const l of g.labels) if (!seen.has(l.id)) seen.set(l.id, l);
    return [...seen.values()];
  }, [groups]);
  const shown = all.filter((l) => fold(l.name).includes(needle));
  const toggle = (id: number) => {
    const next = chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id];
    setDraft(next.length > 0 ? next : null);
  };

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/40 pt-[5vh]" onClick={onClose}>
      <div
        role="dialog"
        aria-label="Lọc hội thoại theo nhãn"
        onClick={(e) => e.stopPropagation()}
        className="flex max-h-[88vh] w-[900px] max-w-[95vw] flex-col overflow-hidden rounded-md bg-white text-sm text-zinc-800 shadow-2xl"
      >
        <div className="flex items-center justify-between bg-[#3b6fcf] px-5 py-3 text-white">
          <span className="text-[15px]">Lọc hội thoại theo nhãn</span>
          <button onClick={onClose} title="Đóng" aria-label="Đóng" className="text-white/80 hover:text-white">
            <X className="size-5" />
          </button>
        </div>
        <div className="flex min-h-0 flex-1">
          <div className="w-[300px] shrink-0 overflow-y-auto border-r border-slate-200 px-5 py-4">
            {LABEL_MATCHES.map(([m, text]) => (
              <label key={m} className={cn("flex cursor-pointer items-center gap-2.5 py-1.5", none && "opacity-50")}>
                <input type="radio" name="label-match" checked={draftMatch === m} disabled={none} onChange={() => setDraftMatch(m)} className="size-4 accent-[#1677ff]" />
                {text}
              </label>
            ))}
            <label className="flex cursor-pointer items-center gap-2.5 py-1.5">
              <input type="checkbox" checked={none} onChange={() => setDraft(none ? null : "none")} className="size-4 accent-[#1677ff]" />
              Chưa gắn nhãn
            </label>
            <hr className="my-3 border-slate-200" />
            <div className="mb-2">đã chọn: {chosen.length}</div>
            {chosen.length === 0 ? (
              <p className="text-slate-500 italic">Không có dữ liệu</p>
            ) : (
              <div className="flex flex-wrap gap-1.5">
                {chosen.map((id) => {
                  const l = all.find((x) => x.id === id);
                  return l ? (
                    <button key={id} title="Bỏ chọn" onClick={() => toggle(id)} className="flex items-center gap-1">
                      <LabelChip label={l} />
                      <X className="size-3.5 text-slate-500" />
                    </button>
                  ) : null;
                })}
                <button onClick={() => setDraft(null)} className="ml-auto text-xs font-medium text-[#3b6fcf] hover:underline">
                  Bỏ chọn tất cả
                </button>
              </div>
            )}
          </div>
          <div className="flex min-w-0 flex-1 flex-col px-5 py-4">
            <label className="flex h-10 shrink-0 items-center overflow-hidden rounded border border-slate-300 focus-within:border-[#1677ff]">
              <span className="flex h-full w-11 items-center justify-center border-r border-slate-300 bg-slate-50">
                <Search className="size-4 text-slate-500" />
              </span>
              <input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm nhãn" className="h-full flex-1 px-3 outline-none" />
            </label>
            <div className="mt-4 mb-2 font-medium">Danh sách nhãn ({all.length}):</div>
            <div className="min-h-0 flex-1 overflow-y-auto">
              <div className="flex flex-wrap gap-2.5">
                {shown.map((l) => {
                  const on = chosen.includes(l.id);
                  return (
                    <button
                      key={l.id}
                      role="checkbox"
                      aria-checked={on}
                      aria-label={l.name}
                      disabled={none}
                      onClick={() => toggle(l.id)}
                      title={l.enabled ? undefined : "Nhãn đã tắt"}
                      style={on ? { background: l.background, color: l.color, borderColor: l.background } : undefined}
                      className={cn(
                        "flex items-center gap-2 rounded border px-3.5 py-2 uppercase disabled:opacity-50",
                        on ? "" : "border-slate-200 bg-white hover:border-slate-400",
                        !l.enabled && "italic",
                      )}
                    >
                      {!on && <span className="size-2.5 shrink-0 rounded-full" style={{ background: l.background }} />}
                      {l.name}
                      <span className={cn("min-w-5 rounded-full px-1.5 text-xs tabular-nums", on ? "bg-white/30" : "bg-slate-200 text-slate-600")}>
                        {countOf.get(l.id) ?? 0}
                      </span>
                    </button>
                  );
                })}
              </div>
              {shown.length === 0 && <p className="py-2 text-slate-500">{needle ? "Không có nhãn này" : "Chưa có nhãn nào"}</p>}
            </div>
          </div>
        </div>
        <div className="flex justify-end gap-2 border-t border-slate-200 px-5 py-3">
          <button onClick={clear} disabled={filter === null && draft === null} className="rounded border border-slate-300 px-4 py-1.5 hover:bg-slate-50 disabled:opacity-50">
            Bỏ lọc
          </button>
          <button onClick={confirm} className="rounded bg-[#1677ff] px-4 py-1.5 font-medium text-white hover:bg-[#0f63d6]">
            Xác nhận
          </button>
        </div>
      </div>
    </div>
  );
}
