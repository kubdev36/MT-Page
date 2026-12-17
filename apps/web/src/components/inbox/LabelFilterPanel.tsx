import { Search, X } from "lucide-react";
import { useEffect, useState } from "react";
import { type LabelFilter, useLabels } from "@/lib/labels";
import { fold } from "@/lib/search";
import { LabelChip } from "../LabelChip";

/** Applies at once. Several labels = conversations with any of them. */
export function LabelFilterPanel({
  filter,
  onFilter,
  onClose,
}: {
  filter: LabelFilter;
  onFilter: (f: LabelFilter) => void;
  onClose: () => void;
}) {
  const { groups } = useLabels();
  const [q, setQ] = useState("");
  const needle = fold(q.trim());
  const chosen = Array.isArray(filter) ? filter : [];
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const toggle = (id: number) => {
    const next = chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id];
    onFilter(next.length > 0 ? next : null);
  };
  const shown = groups
    .map((g) => ({ ...g, labels: g.labels.filter((l) => fold(l.name).includes(needle)) }))
    .filter((g) => g.labels.length > 0);

  return (
    <>
      <div className="fixed inset-0" onClick={onClose} />
      <div className="absolute top-14 left-full ml-1 flex max-h-[70vh] w-80 flex-col rounded-md border border-slate-200 bg-white text-sm text-zinc-800 shadow-xl">
        <div className="flex items-center justify-between border-b border-slate-200 px-3 py-2">
          <span className="font-semibold">Lọc theo nhãn</span>
          <button onClick={onClose} title="Đóng" className="text-slate-500 hover:text-slate-800">
            <X className="size-4" />
          </button>
        </div>
        <label className="m-2 flex h-8 items-center gap-1.5 rounded border border-slate-300 px-2 focus-within:border-[#3b6fcf]">
          <Search className="size-4 text-slate-400" />
          <input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm theo tên nhãn" className="w-full outline-none" />
        </label>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          <label className="flex cursor-pointer items-center gap-2 rounded px-1 py-1.5 hover:bg-slate-50">
            <input type="checkbox" checked={filter === "none"} onChange={() => onFilter(filter === "none" ? null : "none")} />
            Chưa gắn nhãn
          </label>
          {shown.map((g) => (
            <div key={g.id}>
              <div className="mt-1 px-1 text-xs font-medium text-slate-500">{g.name}</div>
              {g.labels.map((l) => (
                <label key={l.id} className="flex cursor-pointer items-center gap-2 rounded px-1 py-1 hover:bg-slate-50">
                  <input type="checkbox" checked={chosen.includes(l.id)} onChange={() => toggle(l.id)} />
                  <LabelChip label={l} />
                  {!l.enabled && <span className="text-xs text-slate-400">đã tắt</span>}
                </label>
              ))}
            </div>
          ))}
          {shown.length === 0 && <p className="px-1 py-2 text-xs text-slate-500">{needle ? "Không có nhãn này" : "Chưa có nhãn nào"}</p>}
        </div>
        <div className="flex items-center justify-between border-t border-slate-200 px-3 py-2 text-xs text-slate-500">
          Chọn nhiều nhãn: có một trong các nhãn
          <button onClick={() => onFilter(null)} disabled={filter === null} className="font-medium text-[#3b6fcf] hover:underline disabled:opacity-40">
            Bỏ lọc
          </button>
        </div>
      </div>
    </>
  );
}
