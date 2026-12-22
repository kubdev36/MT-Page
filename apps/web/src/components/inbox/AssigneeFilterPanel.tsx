import { Search, Users, X } from "lucide-react";
import { useEffect, useState } from "react";
import { type AssigneeChoice, chosenCount, readAssignees, writeAssignees } from "@/lib/assignee-filter";
import { useAssignmentMe, usePeople } from "@/lib/assignment";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { StaffAvatar } from "./StaffAvatar";

type Tab = "staff" | "teams";

/**
 * "Lọc hội thoại được phân công", as in Vpage: "chưa được phân công" and any number of staff members and teams; a
 * conversation is kept if one of them holds. The filter is the API's comma list (lib/assignee-filter). Nothing changes
 * until "Lọc"; closing otherwise keeps the filter as it was.
 */
export function AssigneeFilterPanel({ filter, onFilter, onClose }: { filter: string; onFilter: (f: string) => void; onClose: () => void }) {
  const me = useAssignmentMe();
  const people = usePeople();
  const [tab, setTab] = useState<Tab>("staff");
  const [q, setQ] = useState("");
  const [draft, setDraft] = useState<AssigneeChoice>(() => readAssignees(filter, me?.staffId));
  const needle = fold(q.trim());
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const teams = me?.teams ?? [];
  const shownPeople = people.list.filter((p) => fold(`${p.displayName} ${p.username}`).includes(needle));
  const shownTeams = teams.filter((t) => fold(t.name).includes(needle));
  const given = draft.staff.length + draft.teams.length > 0;
  const givenNames = [
    ...draft.staff.map((id) => people.byId.get(id)?.displayName ?? `Nhân viên #${id}`),
    ...draft.teams.map((id) => teams.find((t) => t.id === id)?.name ?? `Nhóm #${id}`),
  ].join(", ");
  const flip = (list: number[], id: number) => (list.includes(id) ? list.filter((x) => x !== id) : [...list, id]);
  const count = chosenCount(draft);

  const row = (key: string, on: boolean, toggle: () => void, avatar: React.ReactNode, name: string, sub?: React.ReactNode) => (
    <label key={key} className="flex cursor-pointer items-center gap-3 rounded px-2 py-2 hover:bg-slate-50">
      <input type="checkbox" aria-label={name} checked={on} onChange={toggle} className="size-4 shrink-0 accent-[#1677ff]" />
      {avatar}
      <span className="min-w-0">
        <span className="block truncate text-[15px] text-zinc-800">{name}</span>
        {sub && <span className="block truncate text-xs text-slate-500">{sub}</span>}
      </span>
    </label>
  );

  return (
    <div className="fixed inset-0 z-50 flex items-start justify-center bg-black/40 pt-[6vh]" onClick={onClose}>
      <div
        role="dialog"
        aria-label="Lọc hội thoại được phân công"
        onClick={(e) => e.stopPropagation()}
        className="flex max-h-[86vh] w-[760px] max-w-[95vw] flex-col overflow-hidden rounded-md bg-white text-sm text-zinc-800 shadow-2xl"
      >
        <div className="flex items-center justify-between bg-[#3b6fcf] px-4 py-2.5 text-white">
          <span className="text-[15px]">Lọc hội thoại được phân công</span>
          <button onClick={onClose} title="Đóng" aria-label="Đóng" className="text-white/80 hover:text-white">
            <X className="size-5" />
          </button>
        </div>

        <div className="flex flex-col gap-2 px-4 pt-4">
          <label className="flex cursor-pointer items-center gap-2.5">
            <input
              type="checkbox"
              checked={draft.unassigned}
              onChange={() => setDraft((d) => ({ ...d, unassigned: !d.unassigned }))}
              className="size-4 accent-[#1677ff]"
            />
            Hội thoại chưa được phân công
          </label>
          <label className={cn("flex items-center gap-2.5", given ? "cursor-pointer" : "text-slate-500")}>
            {/* Ticked when someone is chosen below; unticking lets them all go. */}
            <input
              type="checkbox"
              checked={given}
              disabled={!given}
              onChange={() => setDraft((d) => ({ ...d, staff: [], teams: [] }))}
              className="size-4 accent-[#1677ff]"
            />
            <span className="min-w-0 truncate">
              Hội thoại đã được phân cho:{given ? <span className="font-semibold text-zinc-900"> {givenNames}</span> : " (chọn ở danh sách dưới)"}
            </span>
          </label>
        </div>

        <div className="mx-4 mt-3 flex border-b border-slate-200">
          {(
            [
              ["staff", "Nhân viên"],
              ["teams", "Nhóm"],
            ] as const
          ).map(([key, label]) => (
            <button
              key={key}
              role="tab"
              aria-selected={tab === key}
              onClick={() => setTab(key)}
              className={cn("w-40 border-b-2 py-2.5 text-center", tab === key ? "border-[#1677ff] font-medium text-zinc-900" : "border-transparent text-slate-500")}
            >
              {label}
            </button>
          ))}
        </div>

        <label className="mx-4 mt-3 flex h-10 shrink-0 items-center gap-2 rounded border border-slate-300 px-3 focus-within:border-[#1677ff]">
          <Search className="size-4 text-slate-400" />
          <input autoFocus value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên" className="h-full flex-1 outline-none" />
        </label>

        <div className="mx-2 mt-2 min-h-[200px] flex-1 overflow-y-auto px-2 pb-2">
          {tab === "staff"
            ? shownPeople.map((p) =>
                row(
                  `s${p.id}`,
                  draft.staff.includes(p.id),
                  () => setDraft((d) => ({ ...d, staff: flip(d.staff, p.id) })),
                  <span className="relative">
                    <StaffAvatar person={p} id={p.id} size={36} hint="Nhân viên" />
                    <span
                      className={cn("absolute -right-0.5 -bottom-0.5 size-3 rounded-full ring-2 ring-white", p.online ? "bg-emerald-500" : "bg-slate-300")}
                      title={p.online ? "Đang online" : "Không online"}
                    />
                  </span>,
                  p.displayName,
                  <>
                    ({p.username}){p.locked && <span className="ml-1 text-red-500">đã khóa</span>}
                  </>,
                ),
              )
            : shownTeams.map((t) =>
                row(
                  `t${t.id}`,
                  draft.teams.includes(t.id),
                  () => setDraft((d) => ({ ...d, teams: flip(d.teams, t.id) })),
                  <span className="flex size-9 shrink-0 items-center justify-center rounded-full bg-slate-200 text-slate-600">
                    <Users className="size-4" />
                  </span>,
                  t.name,
                ),
              )}
          {(tab === "staff" ? shownPeople : shownTeams).length === 0 && (
            <p className="px-2 py-3 text-slate-500">
              {needle ? "Không tìm thấy" : tab === "staff" ? "Chưa có nhân viên nào" : "Bạn chưa ở nhóm nào"}
            </p>
          )}
        </div>

        <div className="flex items-center justify-end gap-2 border-t border-slate-200 px-4 py-3">
          <span className="mr-auto text-xs text-slate-500">Chỉ thấy hội thoại bạn được xem.</span>
          <button
            onClick={() => {
              onFilter("");
              onClose();
            }}
            disabled={filter === "" && count === 0}
            className="rounded bg-slate-400 px-4 py-1.5 font-medium text-white hover:bg-slate-500 disabled:opacity-50"
          >
            Bỏ lọc
          </button>
          <button
            onClick={() => {
              onFilter(writeAssignees(draft));
              onClose();
            }}
            className="rounded bg-[#1677ff] px-4 py-1.5 font-medium text-white hover:bg-[#0f63d6]"
          >
            Lọc{count > 0 ? ` (${count})` : ""}
          </button>
        </div>
      </div>
    </div>
  );
}
