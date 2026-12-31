"use client";

import {
  ChevronDown,
  CircleCheck,
  EllipsisVertical,
  GripVertical,
  Info,
  Lock,
  LockOpen,
  Pencil,
  Plus,
  Search,
  Trash2,
} from "lucide-react";
import { useMemo, useState } from "react";
import { type AssignmentConfig, type AssignmentMember, type AssignmentTeam, type Person } from "@/lib/api";
import { memberOf, ordered, withMember } from "@/lib/assigning";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { FormDialog, INPUT } from "./LabelDialogs";
import { Menu, MenuItem } from "./Menu";
import { NOTE, SELECT, PersonCell, Switch } from "./AssignmentParts";

/** "15:01 01/07/2025", as on Vpage. */
function stamp(iso: string | null | undefined) {
  if (!iso) return "";
  const d = new Date(iso);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(d.getHours())}:${two(d.getMinutes())} ${two(d.getDate())}/${two(d.getMonth() + 1)}/${d.getFullYear()}`;
}

function PeoplePicker({
  value,
  people,
  onChange,
  empty = "Chọn nhân viên",
}: {
  value: number[];
  people: Person[];
  onChange: (v: number[]) => void;
  empty?: string;
}) {
  const [q, setQ] = useState("");
  const needle = fold(q.trim());
  const toggle = (id: number) => onChange(value.includes(id) ? value.filter((x) => x !== id) : [...value, id]);
  return (
    <Menu
      className={cn(SELECT, "flex w-60 items-center justify-between")}
      panelClassName="min-w-72"
      button={
        <>
          {value.length > 0 ? `Đã chọn ${value.length}` : empty}
          <ChevronDown className="size-4" />
        </>
      }
    >
      {() => (
        <div>
          <label className="m-2 flex h-8 items-center gap-1.5 rounded border border-slate-300 px-2">
            <Search className="size-4 text-slate-400" />
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên nhân viên" className="w-full outline-none" />
          </label>
          <div className="max-h-72 overflow-y-auto pb-1">
            {people
              .filter((p) => fold(`${p.displayName} ${p.username ?? ""}`).includes(needle))
              .map((p) => (
                <label key={p.id} className="flex cursor-pointer items-center gap-2 px-3 py-1.5 hover:bg-slate-50">
                  <input type="checkbox" checked={value.includes(p.id)} onChange={() => toggle(p.id)} />
                  <span className="truncate">{p.displayName}</span>
                  <span className="truncate text-xs text-slate-400">{p.username}</span>
                </label>
              ))}
          </div>
        </div>
      )}
    </Menu>
  );
}

export function StaffConfig({ config, people, onChange }: { config: AssignmentConfig; people: Person[]; onChange: (f: (c: AssignmentConfig) => AssignmentConfig) => void }) {
  const [q, setQ] = useState("");
  const [group, setGroup] = useState("");
  const [lock, setLock] = useState<"" | "open" | "locked">("");
  const [choosing, setChoosing] = useState(false);
  const [dragged, setDragged] = useState<number | null>(null);
  const rows = ordered(config, people);
  const order = rows.map((p) => p.id);
  const groups = [...new Set(people.map((p) => p.groupName))].sort();
  const needle = fold(q.trim());
  const shown = rows.filter((p) => {
    const m = memberOf(config, p.id);
    return (
      fold(`${p.displayName} ${p.username ?? ""}`).includes(needle) &&
      (!group || p.groupName === group) &&
      (!lock || (lock === "locked") === m.paused)
    );
  });
  const members = config.members.filter((m) => m.member);
  const total = members.filter((m) => !m.paused).reduce((sum, m) => sum + (m.ratio ?? 0), 0);
  const leaders = config.members.filter((m) => m.leader).map((m) => m.staffId);
  const allTicked = shown.length > 0 && shown.every((p) => memberOf(config, p.id).member);

  const setLeaders = (ids: number[]) =>
    onChange((c) => {
      let next = c;
      for (const p of people) {
        const want = ids.includes(p.id);
        if (memberOf(next, p.id).leader !== want) next = withMember(next, order, p.id, (m) => ({ ...m, leader: want }));
      }
      return next;
    });
  const tickAll = (on: boolean) =>
    onChange((c) => shown.reduce((next, p) => withMember(next, order, p.id, (m) => ({ ...m, member: on, ratio: m.ratio ?? 1 })), c));
  const drop = (target: number) => {
    if (dragged === null || dragged === target) return;
    const next = order.filter((id) => id !== dragged);
    next.splice(next.indexOf(target), 0, dragged);
    onChange((c) => ({ ...c, members: next.map((id) => c.members.find((m) => m.staffId === id)).filter((m): m is AssignmentMember => !!m) }));
    setDragged(null);
  };

  return (
    <>
      <div className="mb-3 flex items-center gap-3">
        <span>Chọn nhân viên làm Trưởng nhóm</span>
        <PeoplePicker value={leaders} people={people} onChange={setLeaders} />
        <span title="Trưởng nhóm thấy mọi hội thoại của các page trong cấu hình, chia và chuyển hội thoại cho nhân viên. Trưởng nhóm vẫn được chia hội thoại nếu được tích trong danh sách.">
          <Info className="size-4 text-slate-500" />
        </span>
      </div>
      <div className="mb-3 flex items-center gap-3">
        <Switch checked={config.transferEnabled} onChange={(transferEnabled) => onChange((c) => ({ ...c, transferEnabled }))} />
        <span>Cho phép nhân viên chuyển hội thoại cho nhân viên khác</span>
        <button onClick={() => setChoosing(true)} className="text-[#0d7bff] hover:underline">
          Chọn nhân viên chuyển/nhận hội thoại{config.transferStaff.length > 0 && ` (${config.transferStaff.length})`}
        </button>
      </div>
      <p className={cn(NOTE, "mb-4")}>
        - Nếu bạn muốn chia đều tỉ lệ cho tất cả nhân viên, điền 1 vào tất cả các dòng nhân viên.
        <br />- Nếu bạn muốn chia cho nhân viên A = 30%, B = 30%, C = 40%, bạn có thể điền A = 30, B = 30, C = 40.
        <br />- Tỉ lệ hội thoại sẽ được tính từ thời điểm nhân viên được cài đặt hoặc mới được mở khóa và xoay vòng theo từng ngày.
      </p>
      <div className="mb-3 flex gap-3">
        <label className="flex h-10 flex-1 items-center gap-2 rounded border border-slate-300 px-3 focus-within:border-[#0d7bff]">
          <Search className="size-4 text-slate-500" />
          <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên nhân viên" className="w-full outline-none" />
        </label>
        <select value={group} onChange={(e) => setGroup(e.target.value)} className={cn(SELECT, "w-44")} title="Nhóm nhân viên">
          <option value="">Nhóm nhân viên: Tất cả</option>
          {groups.map((g) => (
            <option key={g} value={g}>
              {g}
            </option>
          ))}
        </select>
        <select value={lock} onChange={(e) => setLock(e.target.value as typeof lock)} className={cn(SELECT, "w-44")} title="Trạng thái khóa">
          <option value="">Trạng thái khóa: Tất cả</option>
          <option value="open">Đang nhận</option>
          <option value="locked">Đã khóa nhận</option>
        </select>
      </div>
      <table className="w-full border border-slate-200">
        <thead>
          <tr className="border-b border-slate-200 text-left">
            <th className="w-10" />
            <th className="w-10 py-3">
              <input type="checkbox" checked={allTicked} onChange={(e) => tickAll(e.target.checked)} title="Chọn tất cả" />
            </th>
            <th className="font-semibold">
              Nhân viên ({members.length}/{people.length})
            </th>
            <th className="w-16" />
            <th className="w-44 font-semibold">Tỷ lệ tin nhắn</th>
            <th className="w-52 font-semibold">Ngày cài đặt</th>
          </tr>
        </thead>
        <tbody>
          {shown.map((p) => {
            const m = memberOf(config, p.id);
            const share = m.member && !m.paused && total > 0 ? Math.round(((m.ratio ?? 0) * 100) / total) : 0;
            const put = (change: Partial<AssignmentMember>) => onChange((c) => withMember(c, order, p.id, (m) => ({ ...m, ...change })));
            return (
              <tr
                key={p.id}
                draggable={m.member}
                onDragStart={() => setDragged(p.id)}
                onDragOver={(e) => m.member && dragged !== null && e.preventDefault()}
                onDrop={() => drop(p.id)}
                className={cn("border-b border-slate-100", dragged === p.id && "opacity-40")}
              >
                <td className="text-center text-slate-400">{m.member && <GripVertical className="mx-auto size-4 cursor-grab" />}</td>
                <td>
                  <input type="checkbox" checked={m.member} onChange={(e) => put({ member: e.target.checked, ratio: m.ratio ?? 1 })} />
                </td>
                <td className="py-2.5">
                  <PersonCell p={p} />
                </td>
                <td>
                  {m.member && (
                    <button
                      onClick={() => put({ paused: !m.paused })}
                      title={m.paused ? "Đã khóa nhận hội thoại mới. Bấm để mở khóa" : "Đang nhận hội thoại mới. Bấm để khóa: vẫn giữ hội thoại đã có"}
                      className={m.paused ? "text-red-500" : "text-emerald-600"}
                    >
                      {m.paused ? <Lock className="size-4" /> : <LockOpen className="size-4" />}
                    </button>
                  )}
                </td>
                <td>
                  {m.member && (
                    <span className="flex items-center gap-2">
                      <input
                        type="number"
                        min={0}
                        max={1000}
                        value={m.ratio ?? ""}
                        onChange={(e) => put({ ratio: e.target.value === "" ? null : Math.max(0, Math.min(1000, Number(e.target.value))) })}
                        className="h-10 w-[72px] rounded border border-slate-300 text-center outline-none focus:border-[#0d7bff]"
                      />
                      {share}%
                    </span>
                  )}
                </td>
                <td>
                  {m.member && (
                    <span className="flex items-center gap-1.5">
                      <CircleCheck className="size-4 text-emerald-600" />
                      {m.since ? stamp(m.since) : "Khi lưu"}
                    </span>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {choosing && (
        <TransferDialog
          value={config.transferStaff}
          people={people}
          onClose={() => setChoosing(false)}
          onSave={(transferStaff) => {
            onChange((c) => ({ ...c, transferStaff }));
            setChoosing(false);
          }}
        />
      )}
    </>
  );
}

function TransferDialog({ value, people, onClose, onSave }: { value: number[]; people: Person[]; onClose: () => void; onSave: (v: number[]) => void }) {
  const [picked, setPicked] = useState(value);
  const [q, setQ] = useState("");
  const needle = fold(q.trim());
  return (
    <FormDialog busy={false} failed={null} title="Chọn nhân viên chuyển/nhận hội thoại" onClose={onClose} onSubmit={() => onSave(picked)}>
      <p className="text-slate-600">
        Nhân viên được chọn có thể chuyển hội thoại của mình cho nhân viên khác được chọn ở đây (tab &quot;Chia hội thoại&quot; bên phải màn hình
        hội thoại).
      </p>
      <label className="flex h-9 items-center gap-1.5 rounded border border-slate-300 px-2">
        <Search className="size-4 text-slate-400" />
        <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên nhân viên" className="w-full outline-none" />
      </label>
      <div className="max-h-80 overflow-y-auto rounded border border-slate-200">
        {people
          .filter((p) => fold(`${p.displayName} ${p.username ?? ""}`).includes(needle))
          .map((p) => (
            <label key={p.id} className="flex cursor-pointer items-center gap-2 border-b border-slate-100 px-3 py-2 last:border-b-0 hover:bg-slate-50">
              <input type="checkbox" checked={picked.includes(p.id)} onChange={() => setPicked((v) => (v.includes(p.id) ? v.filter((x) => x !== p.id) : [...v, p.id]))} />
              {p.displayName}
              <span className="text-xs text-slate-400">{p.username}</span>
            </label>
          ))}
      </div>
    </FormDialog>
  );
}

export function TeamConfig({ config, people, onChange }: { config: AssignmentConfig; people: Person[]; onChange: (f: (c: AssignmentConfig) => AssignmentConfig) => void }) {
  const [selected, setSelected] = useState(0);
  const [q, setQ] = useState("");
  const [naming, setNaming] = useState<{ index: number | null; name: string } | null>(null);
  const team = config.teams[selected] as AssignmentTeam | undefined;
  const needle = fold(q.trim());
  const putTeam = (index: number, change: (t: AssignmentTeam) => AssignmentTeam) =>
    onChange((c) => ({ ...c, teams: c.teams.map((t, i) => (i === index ? change(t) : t)) }));
  const total = config.teams.reduce((sum, t) => sum + (t.ratio ?? 0), 0);

  return (
    <>
      <p className={cn(NOTE, "mb-4")}>
        - Nếu bạn muốn chia đều tỉ lệ cho tất cả các nhóm, điền 1 vào tất cả các dòng nhóm.
        <br />- Nếu bạn muốn chia cho nhóm A = 30%, B = 30%, C = 40%, bạn có thể điền A = 30, B = 30, C = 40.
      </p>
      <div className="grid grid-cols-[minmax(0,1fr)_minmax(0,1.3fr)] gap-4">
        <div className="self-start rounded border border-slate-200">
          <div className="flex items-center border-b border-slate-200 px-4 py-3 font-semibold">
            <span className="flex flex-1 items-center gap-2">
              Nhóm
              <button onClick={() => setNaming({ index: null, name: `Nhóm ${config.teams.length + 1}` })} title="Thêm nhóm" className="text-[#0d7bff]">
                <Plus className="size-4 rounded-full border border-[#0d7bff]" />
              </button>
            </span>
            <span className="w-36 text-center">Tỷ lệ</span>
            <span className="w-8" />
          </div>
          {config.teams.length === 0 && <p className="py-8 text-center text-slate-500">Chưa có nhóm</p>}
          {config.teams.map((t, i) => (
            <div
              key={i}
              onClick={() => setSelected(i)}
              className={cn("flex cursor-pointer items-center border-b border-slate-100 px-4 py-2 last:border-b-0", i === selected ? "bg-blue-50" : "hover:bg-slate-50")}
            >
              <span className="min-w-0 flex-1">
                <span className="block truncate font-medium">{t.name}</span>
                <span className="text-xs text-slate-500">
                  {t.members.length} nhân viên
                  {t.members.some((m) => m.leader) && ` · ${t.members.filter((m) => m.leader).length} trưởng nhóm`}
                </span>
              </span>
              <span className="flex w-36 items-center justify-center gap-2" onClick={(e) => e.stopPropagation()}>
                <input
                  type="number"
                  min={0}
                  max={1000}
                  value={t.ratio ?? ""}
                  onChange={(e) => putTeam(i, (t) => ({ ...t, ratio: e.target.value === "" ? null : Math.max(0, Math.min(1000, Number(e.target.value))) }))}
                  className="h-9 w-16 rounded border border-slate-300 text-center outline-none focus:border-[#0d7bff]"
                />
                {total > 0 ? Math.round(((t.ratio ?? 0) * 100) / total) : 0}%
              </span>
              <span className="flex w-8 justify-end" onClick={(e) => e.stopPropagation()}>
                <Menu title="Nhóm" className="flex size-7 items-center justify-center rounded hover:bg-slate-200" panelClassName="right-0 min-w-36" button={<EllipsisVertical className="size-4" />}>
                  {(close) => (
                    <>
                      <MenuItem
                        onClick={() => {
                          close();
                          setNaming({ index: i, name: t.name });
                        }}
                      >
                        <Pencil className="size-4" />
                        Sửa tên
                      </MenuItem>
                      <MenuItem
                        danger
                        onClick={() => {
                          close();
                          onChange((c) => ({ ...c, teams: c.teams.filter((_, k) => k !== i) }));
                          setSelected(0);
                        }}
                      >
                        <Trash2 className="size-4" />
                        Xóa nhóm
                      </MenuItem>
                    </>
                  )}
                </Menu>
              </span>
            </div>
          ))}
        </div>
        <div className="rounded border border-slate-200">
          <div className="flex border-b border-slate-200 px-4 py-3 font-semibold">
            <span className="flex-1">Nhân viên trong nhóm{team && `: ${team.name}`}</span>
            <span className="w-28 text-center">Trưởng nhóm</span>
          </div>
          <div className="border-b border-slate-200 p-3">
            <label className="flex h-10 items-center gap-2 rounded border border-slate-300 px-3 focus-within:border-[#0d7bff]">
              <Search className="size-4 text-slate-500" />
              <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên nhân viên" className="w-full outline-none" />
            </label>
            {!team && <p className="mt-2 text-xs text-orange-600">Vui lòng thêm nhóm trước</p>}
          </div>
          {!team ? (
            <p className="py-8 text-center text-slate-500">Không có nhân viên nào.</p>
          ) : (
            <div className="max-h-[460px] overflow-y-auto">
              {people
                .filter((p) => fold(`${p.displayName} ${p.username ?? ""}`).includes(needle))
                .map((p) => {
                  const row = team.members.find((m) => m.staffId === p.id);
                  return (
                    <div key={p.id} className="flex items-center border-b border-slate-100 px-4 py-2 last:border-b-0">
                      <label className="flex flex-1 cursor-pointer items-center gap-3">
                        <input
                          type="checkbox"
                          checked={!!row}
                          onChange={() =>
                            putTeam(selected, (t) => ({
                              ...t,
                              members: row ? t.members.filter((m) => m.staffId !== p.id) : [...t.members, { staffId: p.id, leader: false }],
                            }))
                          }
                        />
                        <PersonCell p={p} />
                      </label>
                      <span className="flex w-28 justify-center">
                        {row && (
                          <Switch
                            checked={row.leader}
                            onChange={(leader) =>
                              putTeam(selected, (t) => ({ ...t, members: t.members.map((m) => (m.staffId === p.id ? { ...m, leader } : m)) }))
                            }
                          />
                        )}
                      </span>
                    </div>
                  );
                })}
            </div>
          )}
        </div>
      </div>
      {naming && (
        <FormDialog busy={false} failed={null}
          title={naming.index === null ? "Thêm nhóm" : "Sửa tên nhóm"}
          onClose={() => setNaming(null)}
          onSubmit={() => {
            const name = naming.name.trim();
            if (!name) return;
            if (naming.index === null) {
              onChange((c) => ({ ...c, teams: [...c.teams, { id: null, name, ratio: 1, members: [] }] }));
              setSelected(config.teams.length);
            } else putTeam(naming.index, (t) => ({ ...t, name }));
            setNaming(null);
          }}
        >
          <label className="block">
            <span className="mb-1.5 block font-medium">Tên nhóm</span>
            <input value={naming.name} maxLength={100} onChange={(e) => setNaming({ ...naming, name: e.target.value })} className={INPUT} />
          </label>
        </FormDialog>
      )}
    </>
  );
}

export function ManualConfig({ config, people, onChange }: { config: AssignmentConfig; people: Person[]; onChange: (f: (c: AssignmentConfig) => AssignmentConfig) => void }) {
  const [q, setQ] = useState("");
  const needle = fold(q.trim());
  const order = useMemo(() => ordered(config, people).map((p) => p.id), [config, people]);
  return (
    <>
      <label className="mb-3 flex h-10 items-center gap-2 rounded border border-slate-300 px-3 focus-within:border-[#0d7bff]">
        <Search className="size-4 text-slate-500" />
        <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên nhân viên" className="w-full outline-none" />
      </label>
      <table className="w-full border border-slate-200">
        <thead>
          <tr className="border-b border-slate-200 text-left">
            <th className="px-4 py-3 font-semibold">Nhân viên</th>
            <th className="w-64 text-center font-semibold">Được phép chia hội thoại</th>
          </tr>
        </thead>
        <tbody>
          {people
            .filter((p) => fold(`${p.displayName} ${p.username ?? ""}`).includes(needle))
            .map((p) => (
              <tr key={p.id} className="border-b border-slate-100">
                <td className="px-4 py-2.5">
                  <PersonCell p={p} />
                </td>
                <td className="text-center">
                  <Switch
                    checked={memberOf(config, p.id).leader}
                    onChange={(leader) => onChange((c) => withMember(c, order, p.id, (m) => ({ ...m, leader })))}
                  />
                </td>
              </tr>
            ))}
        </tbody>
      </table>
    </>
  );
}
