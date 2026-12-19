"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ChevronDown,
  Menu as MenuIcon,
  Pause,
  Pencil,
  Play,
  Plus,
  Settings,
  Trash2,
} from "lucide-react";
import { useState } from "react";
import { api, HttpError, type PermissionGroup } from "@/lib/api";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { FormDialog, INPUT } from "./LabelDialogs";
import { Menu, MenuItem } from "./Menu";
import { groupsKey, staffKey } from "./staffKeys";

type Status = "all" | "active" | "stopped";

type Open =
  | { kind: "create" }
  | { kind: "rename"; group: PermissionGroup }
  | { kind: "delete"; group: PermissionGroup };

function errorText(e: unknown) {
  if (e instanceof HttpError && e.status !== 0 && e.status < 500)
    return e.message;
  return "Chưa lưu được. Hãy thử lại.";
}

/** Cài đặt > Nhân viên > Nhóm quyền, as on Vpage. */
export function PermissionGroups() {
  const qc = useQueryClient();
  const groups = useQuery({
    queryKey: groupsKey,
    queryFn: api.permissionGroups,
  });
  const [typed, setTyped] = useState("");
  const [typedStatus, setTypedStatus] = useState<Status>("all");
  const [filter, setFilter] = useState<{ name: string; status: Status }>({
    name: "",
    status: "all",
  });
  const [open, setOpen] = useState<Open | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  const shown = (groups.data ?? []).filter(
    (g) =>
      (!filter.name || fold(g.name).includes(fold(filter.name))) &&
      (filter.status === "all" || g.active === (filter.status === "active")),
  );

  const show = (o: Open | null) => {
    setFailed(null);
    setOpen(o);
  };
  const run = async (work: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(null);
    try {
      await work();
      setOpen(null);
    } catch (e) {
      setFailed(errorText(e));
    } finally {
      setBusy(false);
      qc.invalidateQueries({ queryKey: groupsKey });
      qc.invalidateQueries({ queryKey: staffKey });
    }
  };
  /** From the row menu, no dialog: a failure is shown above the table. */
  const [rowError, setRowError] = useState<string | null>(null);
  const toggle = async (g: PermissionGroup) => {
    setRowError(null);
    try {
      await api.updateGroup(g.id, { active: !g.active });
    } catch (e) {
      setRowError(errorText(e));
    } finally {
      qc.invalidateQueries({ queryKey: groupsKey });
    }
  };

  const count = <span>Số lượng: {shown.length}</span>;

  return (
    <div>
      <div className="bg-[#f6f7f9] px-5 pt-5 pb-5">
        <form
          className="flex justify-end gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            setFilter({ name: typed.trim(), status: typedStatus });
          }}
        >
          <input
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            placeholder="Tên nhóm quyền"
            className="h-10 w-[190px] rounded border border-slate-300 bg-white px-3.5 outline-none focus:border-[#0d7bff]"
          />
          <select
            aria-label="Trạng thái"
            value={typedStatus}
            onChange={(e) => setTypedStatus(e.target.value as Status)}
            className={cn(
              "h-10 w-[160px] rounded border border-slate-300 bg-white px-3 outline-none focus:border-[#0d7bff]",
              typedStatus === "all" && "text-zinc-500",
            )}
          >
            <option value="all">Trạng thái</option>
            <option value="active">Hoạt động</option>
            <option value="stopped">Ngừng hoạt động</option>
          </select>
          <button
            type="submit"
            className="ml-4 h-10 rounded bg-[#1fa39a] px-4 font-medium text-white hover:bg-[#1a8f87]"
          >
            Lọc
          </button>
        </form>
        <div className="mt-4 flex items-center">
          <button
            type="button"
            onClick={() => show({ kind: "create" })}
            className="flex h-9 items-center gap-1.5 rounded bg-[#43a047] px-3.5 text-[13px] font-medium text-white hover:bg-[#388e3c]"
          >
            <Plus className="size-4" />
            Tạo nhóm quyền
          </button>
          <span className="ml-auto">{count}</span>
        </div>
        {rowError && <p className="mt-3 text-red-600">{rowError}</p>}
      </div>

      <table className="w-full border-collapse text-[15px]">
        <thead>
          <tr className="border-y border-slate-300 bg-[#f6f7f9] text-center">
            <th className="w-[32%] border-r border-slate-200 py-2.5 font-semibold">
              Tên nhóm quyền
            </th>
            <th className="border-r border-slate-200 font-semibold">
              Số nhân viên đang gắn
            </th>
            <th className="w-[20%] border-r border-slate-200 font-semibold">
              Trạng thái
            </th>
            <th className="w-[12%]">
              <Settings className="mx-auto size-[18px]" strokeWidth={1.75} />
            </th>
          </tr>
        </thead>
        <tbody>
          {groups.isPending && (
            <tr>
              <td colSpan={4} className="py-10 text-center text-zinc-500">
                Đang tải...
              </td>
            </tr>
          )}
          {groups.isError && (
            <tr>
              <td colSpan={4} className="py-10 text-center text-red-600">
                Không tải được nhóm quyền.
              </td>
            </tr>
          )}
          {groups.isSuccess && shown.length === 0 && (
            <tr>
              <td colSpan={4} className="py-10 text-center text-zinc-500">
                Không có nhóm quyền nào.
              </td>
            </tr>
          )}
          {shown.map((g) => {
            const builtIn = g.kind !== "custom";
            return (
              <tr key={g.id} className="border-b border-slate-200">
                <td className="border-r border-slate-200 px-3 py-2.5">
                  {g.name}
                </td>
                <td className="border-r border-slate-200 text-center">
                  {g.staffCount}
                </td>
                <td className="border-r border-slate-200 text-center">
                  <span
                    className={cn(
                      "inline-block rounded-md px-2 py-0.5 text-[13px] font-semibold text-white",
                      g.active ? "bg-[#0a8a5f]" : "bg-zinc-400",
                    )}
                  >
                    {g.active ? "Hoạt động" : "Ngừng hoạt động"}
                  </span>
                </td>
                <td className="text-center">
                  {builtIn ? (
                    <span
                      title="Nhóm quyền mặc định: không sửa, ngừng hay xóa được"
                      className="inline-flex cursor-not-allowed items-center gap-1 text-zinc-300"
                    >
                      <MenuIcon className="size-[18px]" strokeWidth={1.75} />
                      <ChevronDown className="size-4" />
                    </span>
                  ) : (
                    <Menu
                      title="Thao tác"
                      className="inline-flex items-center gap-1 text-zinc-700"
                      panelClassName="right-0 min-w-48"
                      button={
                        <>
                          <MenuIcon
                            className="size-[18px]"
                            strokeWidth={1.75}
                          />
                          <ChevronDown className="size-4" />
                        </>
                      }
                    >
                      {(close) => (
                        <>
                          <MenuItem
                            onClick={() => (
                              close(),
                              show({ kind: "rename", group: g })
                            )}
                          >
                            <Pencil className="size-4" /> Sửa tên
                          </MenuItem>
                          <MenuItem onClick={() => (close(), toggle(g))}>
                            {g.active ? (
                              <>
                                <Pause className="size-4" /> Ngừng hoạt động
                              </>
                            ) : (
                              <>
                                <Play className="size-4" /> Hoạt động lại
                              </>
                            )}
                          </MenuItem>
                          <MenuItem
                            danger={g.staffCount === 0}
                            disabled={g.staffCount > 0}
                            title={
                              g.staffCount > 0
                                ? "Còn nhân viên trong nhóm: chuyển họ sang nhóm khác trước"
                                : undefined
                            }
                            onClick={() => (
                              close(),
                              show({ kind: "delete", group: g })
                            )}
                          >
                            <Trash2 className="size-4" /> Xóa
                          </MenuItem>
                        </>
                      )}
                    </Menu>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      <div className="flex justify-end px-5 py-4">{count}</div>

      {(open?.kind === "create" || open?.kind === "rename") && (
        <NameDialog
          title={
            open.kind === "create" ? "Tạo nhóm quyền" : "Sửa tên nhóm quyền"
          }
          initial={open.kind === "rename" ? open.group.name : ""}
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(name) =>
            run(() =>
              open.kind === "rename"
                ? api.updateGroup(open.group.id, { name })
                : api.createGroup(name),
            )
          }
        />
      )}
      {open?.kind === "delete" && (
        <FormDialog
          danger
          title="Xóa nhóm quyền"
          submit="Xóa"
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={() => run(() => api.deleteGroup(open.group.id))}
        >
          <p>
            Xóa nhóm quyền <b>{open.group.name}</b>?
          </p>
        </FormDialog>
      )}
    </div>
  );
}

function NameDialog({
  title,
  initial,
  onSubmit,
  ...props
}: {
  title: string;
  initial: string;
  busy: boolean;
  failed: string | null;
  onClose: () => void;
  onSubmit: (name: string) => void;
}) {
  const [name, setName] = useState(initial);
  return (
    <FormDialog {...props} title={title} onSubmit={() => onSubmit(name.trim())}>
      <label className="block">
        <span className="mb-2 block">Tên nhóm quyền</span>
        <input
          required
          pattern=".*\S.*"
          maxLength={50}
          value={name}
          onChange={(e) => setName(e.target.value)}
          className={INPUT}
        />
      </label>
      <p className="text-zinc-600">
        Nhóm mới chưa có quyền nào: hãy tích quyền cho nhóm ở tab Phân quyền.
      </p>
    </FormDialog>
  );
}
