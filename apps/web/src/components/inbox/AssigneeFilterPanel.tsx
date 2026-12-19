import { Search, X } from "lucide-react";
import { useEffect, useState } from "react";
import { useAssignmentMe, usePeople } from "@/lib/assignment";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";

/**
 * "Tìm theo nhân viên được phân công". The filter: "" = all, "me", "none" (waiting), a staff id, or "team:<id>".
 * Applies at once.
 */
export function AssigneeFilterPanel({
  filter,
  onFilter,
  onClose,
}: {
  filter: string;
  onFilter: (f: string) => void;
  onClose: () => void;
}) {
  const me = useAssignmentMe();
  const people = usePeople();
  const [q, setQ] = useState("");
  const needle = fold(q.trim());
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const shown = people.list.filter((p) => fold(`${p.displayName} ${p.username}`).includes(needle));
  const teams = (me?.teams ?? []).filter((t) => fold(t.name).includes(needle));
  const option = (f: string, label: React.ReactNode, key = f) => (
    <label key={key} className="flex cursor-pointer items-center gap-2 rounded px-1 py-1.5 hover:bg-slate-50">
      <input type="radio" name="assignee" checked={filter === f} onChange={() => onFilter(f)} onClick={() => filter === f && onFilter("")} />
      {label}
    </label>
  );

  return (
    <>
      <div className="fixed inset-0" onClick={onClose} />
      <div className="absolute top-14 left-full ml-1 flex max-h-[70vh] w-80 flex-col rounded-md border border-slate-200 bg-white text-sm text-zinc-800 shadow-xl">
        <div className="flex items-center justify-between border-b border-slate-200 px-3 py-2">
          <span className="font-semibold">Tìm theo nhân viên được phân công</span>
          <button onClick={onClose} title="Đóng" className="text-slate-500 hover:text-slate-800">
            <X className="size-4" />
          </button>
        </div>
        <label className="m-2 flex h-8 items-center gap-1.5 rounded border border-slate-300 px-2 focus-within:border-[#3b6fcf]">
          <Search className="size-4 text-slate-400" />
          <input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên nhân viên" className="w-full outline-none" />
        </label>
        <div className="min-h-0 flex-1 overflow-y-auto px-2 pb-2">
          {!needle && option("me", <span className="font-medium">Hội thoại của tôi</span>)}
          {!needle && option("none", <span className="font-medium">Chưa được chia (danh sách chờ)</span>)}
          {teams.length > 0 && <div className="mt-1 px-1 text-xs font-medium text-slate-500">Nhóm</div>}
          {teams.map((t) => option(`team:${t.id}`, t.name))}
          {shown.length > 0 && <div className="mt-1 px-1 text-xs font-medium text-slate-500">Nhân viên</div>}
          {shown.map((p) =>
            option(
              String(p.id),
              <span className="flex min-w-0 items-center gap-1.5">
                <span className={cn("size-2 shrink-0 rounded-full", p.online ? "bg-emerald-500" : "bg-slate-300")} title={p.online ? "Đang online" : "Không online"} />
                <span className="truncate">{p.displayName}</span>
                <span className="truncate text-xs text-slate-400">{p.username}</span>
                {p.locked && <span className="text-xs text-red-500">đã khóa</span>}
              </span>,
            ),
          )}
          {needle && shown.length === 0 && teams.length === 0 && <p className="px-1 py-2 text-xs text-slate-500">Không có nhân viên này</p>}
        </div>
        <div className="flex items-center justify-between border-t border-slate-200 px-3 py-2 text-xs text-slate-500">
          Chỉ thấy hội thoại bạn được xem
          <button onClick={() => onFilter("")} disabled={filter === ""} className="font-medium text-[#3b6fcf] hover:underline disabled:opacity-40">
            Bỏ lọc
          </button>
        </div>
      </div>
    </>
  );
}
