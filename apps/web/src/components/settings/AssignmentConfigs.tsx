"use client";

import { ChevronDown, EllipsisVertical, Pencil, Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { type AssignMode, type AssignmentConfig, type Person } from "@/lib/api";
import { takenPages } from "@/lib/assigning";
import { cn } from "@/lib/utils";
import { FormDialog, INPUT } from "./LabelDialogs";
import { Menu, MenuItem } from "./Menu";
import { ShiftList } from "./ShiftConfig";
import { StaffConfig, TeamConfig, ManualConfig } from "./ConfigForms";
import { SELECT } from "./AssignmentParts";

type ConfigProps = {
  mode: AssignMode;
  configs: AssignmentConfig[];
  setConfigs: (change: (c: AssignmentConfig[]) => AssignmentConfig[]) => void;
  channels: string[];
  people: Person[];
};

export function Configs({ mode, configs, setConfigs, channels, people }: ConfigProps) {
  const mine = configs.map((c, i) => ({ c, i })).filter(({ c }) => c.mode === mode);
  const [open, setOpen] = useState(0);
  const [naming, setNaming] = useState<{ index: number | null; name: string } | null>(null);
  const [deleting, setDeleting] = useState<number | null>(null);
  const current = mine[Math.min(open, mine.length - 1)];

  const change = (index: number, f: (c: AssignmentConfig) => AssignmentConfig) =>
    setConfigs((all) => all.map((c, i) => (i === index ? f(c) : c)));
  const add = (name: string) => {
    setConfigs((all) => [
      ...all,
      { id: null, mode, name, channels: [], transferEnabled: false, transferStaff: [], members: [], teams: [], shifts: [] },
    ]);
    setOpen(mine.length);
  };

  return (
    <div>
      <div className="flex items-end border-b border-slate-200">
        {mine.map(({ c }, k) => (
          <button
            key={k}
            onClick={() => setOpen(k)}
            className={cn("-mb-px border-b-2 px-4 py-2.5", current?.c === c ? "border-[#0d7bff] font-medium" : "border-transparent text-slate-500 hover:text-zinc-800")}
          >
            {c.name}
          </button>
        ))}
        <button
          onClick={() => setNaming({ index: null, name: `Cấu hình ${mine.length + 1}` })}
          className="mb-1.5 ml-auto flex h-9 items-center gap-1.5 rounded border border-[#0d7bff] px-3 text-[13px] text-[#0d7bff] hover:bg-blue-50"
        >
          <Plus className="size-4" />
          Thêm cấu hình
        </button>
      </div>
      {!current && <p className="py-10 text-center text-slate-500">Chưa có cấu hình nào. Bấm &quot;Thêm cấu hình&quot; để bắt đầu.</p>}
      {current && (
        <div className="mt-4 rounded-md border border-slate-200 p-4">
          <div className="mb-1 flex items-center gap-3">
            <span>Cài đặt cho các pages</span>
            <PagePicker
              value={current.c.channels}
              channels={channels}
              taken={takenPages(configs, mode, current.c)}
              onChange={(chs) => change(current.i, (c) => ({ ...c, channels: chs }))}
            />
            <span className="ml-auto" />
            <Menu
              title="Cấu hình"
              className="flex size-8 items-center justify-center rounded hover:bg-slate-100"
              panelClassName="right-0 min-w-44"
              button={<EllipsisVertical className="size-4" />}
            >
              {(close) => (
                <>
                  <MenuItem
                    onClick={() => {
                      close();
                      setNaming({ index: current.i, name: current.c.name });
                    }}
                  >
                    <Pencil className="size-4" />
                    Sửa tên
                  </MenuItem>
                  <MenuItem
                    danger
                    onClick={() => {
                      close();
                      setDeleting(current.i);
                    }}
                  >
                    <Trash2 className="size-4" />
                    Xóa cấu hình
                  </MenuItem>
                </>
              )}
            </Menu>
          </div>
          <p className="mb-4 text-xs text-cyan-800">Khi có page mới, bạn cần chọn thêm page để áp dụng cài đặt chia hội thoại</p>
          {mode === "staff" && <StaffConfig config={current.c} people={people} onChange={(f) => change(current.i, f)} />}
          {mode === "shift" && (
            <>
              <StaffConfig config={current.c} people={people} onChange={(f) => change(current.i, f)} />
              <ShiftList config={current.c} people={people} onChange={(f) => change(current.i, f)} />
            </>
          )}
          {mode === "team" && <TeamConfig config={current.c} people={people} onChange={(f) => change(current.i, f)} />}
          {mode === "manual" && <ManualConfig config={current.c} people={people} onChange={(f) => change(current.i, f)} />}
        </div>
      )}

      {naming && (
        <FormDialog busy={false} failed={null}
          title={naming.index === null ? "Thêm cấu hình" : "Sửa tên cấu hình"}
          onClose={() => setNaming(null)}
          onSubmit={() => {
            const name = naming.name.trim();
            if (!name) return;
            if (naming.index === null) add(name);
            else change(naming.index, (c) => ({ ...c, name }));
            setNaming(null);
          }}
        >
          <label className="block">
            <span className="mb-1.5 block font-medium">Tên cấu hình</span>
            <input value={naming.name} maxLength={100} onChange={(e) => setNaming({ ...naming, name: e.target.value })} className={INPUT} />
          </label>
          <p className="text-slate-500">Bấm &quot;Lưu&quot; ở cuối trang để lưu lại thay đổi.</p>
        </FormDialog>
      )}
      {deleting !== null && (
        <FormDialog busy={false} failed={null}
          title="Xóa cấu hình"
          submit="Xóa"
          danger
          onClose={() => setDeleting(null)}
          onSubmit={() => {
            setConfigs((all) => all.filter((_, i) => i !== deleting));
            setOpen(0);
            setDeleting(null);
          }}
        >
          <p>
            Xóa cấu hình <b>{configs[deleting]?.name}</b>? Các page của cấu hình sẽ không được chia hội thoại nữa cho tới khi được thêm vào cấu
            hình khác. Hội thoại đã chia vẫn giữ người phụ trách.
          </p>
        </FormDialog>
      )}
    </div>
  );
}

/** "14 pages đã chọn". A page in another configuration of the mode cannot be picked. */
function PagePicker({
  value,
  channels,
  taken,
  onChange,
}: {
  value: string[];
  channels: string[];
  taken: Map<string, string>;
  onChange: (v: string[]) => void;
}) {
  const toggle = (ch: string) => onChange(value.includes(ch) ? value.filter((c) => c !== ch) : [...value, ch]);
  return (
    <Menu
      className={cn(SELECT, "flex w-72 items-center justify-between bg-slate-100")}
      panelClassName="min-w-72"
      button={
        <>
          {value.length > 0 ? `${value.length} pages đã chọn` : "Chọn page"}
          <ChevronDown className="size-4" />
        </>
      }
    >
      {() => (
        <div className="max-h-80 overflow-y-auto py-1">
          {channels.map((ch) => {
            const other = taken.get(ch);
            return (
              <label key={ch} className={cn("flex items-center gap-2 px-3 py-1.5", other ? "cursor-not-allowed text-slate-400" : "cursor-pointer hover:bg-slate-50")}>
                <input type="checkbox" disabled={!!other} checked={value.includes(ch)} onChange={() => toggle(ch)} />
                <span className="flex-1">{ch}</span>
                {other && <span className="text-xs">ở &quot;{other}&quot;</span>}
              </label>
            );
          })}
        </div>
      )}
    </Menu>
  );
}

/** "Đã chọn 9": several staff. */
