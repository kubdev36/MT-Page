"use client";

import { useQueryClient } from "@tanstack/react-query";
import {
  ChevronDown,
  Copy,
  Ellipsis,
  type LucideIcon,
  Pencil,
  Plus,
  Settings,
  Trash2,
} from "lucide-react";
import { useState } from "react";
import {
  api,
  HttpError,
  type Label,
  type LabelGroup,
  type LabelInput,
} from "@/lib/api";
import { fullTime } from "@/lib/format";
import { shortcutText, useLabels } from "@/lib/labels";
import { allPages, pageName } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { LabelBlock } from "./LabelBlock";
import {
  CopyDialog,
  DeleteDialog,
  GroupDialog,
  LabelDialog,
} from "./LabelDialogs";
import { Menu, MenuItem } from "./Menu";

/** Same limit as the API (domain::clean_label). */
const MAX_POSITION = 100_000;

type Open =
  | { kind: "label"; label?: Label }
  | { kind: "group"; group?: LabelGroup }
  | { kind: "copy" }
  | { kind: "delete-labels"; labels: Label[] }
  | { kind: "delete-group"; group: LabelGroup };

function errorText(e: unknown) {
  if (e instanceof HttpError) {
    if (e.conflict === "name") return "Tên này đã có. Hãy đặt tên khác.";
    if (e.conflict === "shortcut")
      return "Phím tắt này đã dùng cho nhãn khác trong nhóm.";
    if (e.conflict === "channel") return "Kênh này đang dùng nhóm nhãn khác.";
    if (e.status === 404) return "Nhãn hoặc nhóm này đã bị xóa.";
    // Someone else saved it meanwhile: the server says so.
    if (e.status === 409 && e.said) return e.said;
  }
  return "Chưa lưu được. Hãy thử lại.";
}

export function LabelSettings() {
  const qc = useQueryClient();
  const { groups, isPending, error } = useLabels();
  const [groupId, setGroupId] = useState<number | null>(null);
  const [q, setQ] = useState("");
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const [open, setOpen] = useState<Open | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const group = groups.find((g) => g.id === groupId) ?? groups[0];
  const needle = fold(q.trim());
  const shown =
    group?.labels.filter((l) => fold(l.name).includes(needle)) ?? [];
  // Never act on a label that the search hides.
  const selected = shown.filter((l) => picked.has(l.id));

  const show = (next: Open | null) => {
    setFailed(null);
    setNotice(null);
    setOpen(next);
  };
  const choose = (id: number) => {
    setGroupId(id);
    setPicked(new Set());
    setQ("");
    setFailed(null);
    setNotice(null);
  };
  /** Closes the dialog once saved; otherwise it stays open and tells why. */
  const save = async (work: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(null);
    setNotice(null);
    try {
      await work();
      setOpen(null);
    } catch (e) {
      setFailed(errorText(e));
    } finally {
      // Also after an error: somebody else may have changed them.
      await qc.invalidateQueries({ queryKey: qk.labelGroups });
      setBusy(false);
    }
  };
  const edit = (label: Label, change: Partial<LabelInput>) =>
    save(() => api.updateLabel(label.id, { ...label, ...change }));
  const dialog = { busy, failed, onClose: () => show(null) };

  if (isPending)
    return <p className="p-6 text-center text-slate-500">Đang tải nhãn…</p>;
  if (error && groups.length === 0)
    return (
      <p className="p-6 text-center text-red-600">
        Chưa tải được nhãn. Hãy tải lại trang.
      </p>
    );

  return (
    <div className="rounded-md border border-slate-300 bg-white">
      <div className="flex border-b border-slate-200 font-medium">
        <span className="flex items-center gap-1.5 border-b-2 border-[#0d7bff] px-4 py-2.5">
          Theo doanh nghiệp
          <span className="rounded-sm bg-[#0d7bff] px-1.5 py-0.5 text-xs font-semibold text-white">
            Khuyên dùng
          </span>
        </span>
        <button
          disabled
          title="Chưa có. Muốn nhãn riêng cho một page: tạo một nhóm chỉ có page đó"
          className="cursor-not-allowed px-4 py-2.5 text-slate-500"
        >
          Theo từng page
        </button>
      </div>

      <div className="space-y-5 p-5">
        <p className="rounded border border-[#8ed1dc] bg-[#e6f4f7] px-5 py-4 leading-relaxed text-[#0f6b7c]">
          Bạn có thể tạo nhiều cấu hình cho các nhóm ngành hàng khác nhau, gắn
          các trang cùng ngành hàng vào 1 cấu hình để sử dụng cài đặt chung. Khi
          có trang mới, bạn gắn trang vào cấu hình để áp dụng các cài đặt chung.
        </p>

        <div className="flex items-end gap-4">
          <div className="flex min-w-0 flex-1 flex-wrap border-b border-slate-200">
            {groups.map((g) => (
              <button
                key={g.id}
                onClick={() => choose(g.id)}
                className={cn(
                  "-mb-px border-b-2 px-4 py-2.5 font-medium",
                  g.id === group?.id
                    ? "border-[#0d7bff]"
                    : "border-transparent text-slate-500 hover:text-zinc-900",
                )}
              >
                {g.name}
              </button>
            ))}
          </div>
          <button
            onClick={() => show({ kind: "group" })}
            className="flex h-10 shrink-0 items-center gap-3 rounded border border-[#0d7bff] px-4 font-medium text-[#0d7bff] hover:bg-blue-50"
          >
            <Plus className="size-4" />
            Thêm nhóm
          </button>
        </div>

        {!group ? (
          <p className="p-10 text-center text-slate-500">
            Chưa có nhóm nhãn nào. Bấm &quot;Thêm nhóm&quot; để bắt đầu.
          </p>
        ) : (
          <>
            <div>
              <div className="flex items-center gap-2.5">
                <span className="font-medium">Cài đặt cho các page</span>
                <div className="relative">
                  <span className="pointer-events-none absolute -top-2 left-3 z-10 bg-gradient-to-b from-white from-50% to-slate-100 to-50% px-1 text-xs leading-4 text-slate-500">
                    Chọn page
                  </span>
                  <Menu
                    className="flex h-[42px] items-center gap-3 rounded border border-slate-300 bg-slate-100 px-4 font-medium hover:bg-slate-200"
                    panelClassName="left-0 max-h-80 min-w-72 overflow-y-auto"
                    button={
                      <>
                        {group.channels.length} pages đã chọn
                        <ChevronDown className="size-4" />
                      </>
                    }
                  >
                    {() =>
                      allPages().map((ch) => {
                        const other = groups.find(
                          (g) => g.id !== group.id && g.channels.includes(ch),
                        );
                        const on = group.channels.includes(ch);
                        return (
                          <label
                            key={ch}
                            className={cn(
                              "flex items-center gap-2.5 px-3 py-2 whitespace-nowrap",
                              other
                                ? "cursor-not-allowed text-slate-400"
                                : "cursor-pointer hover:bg-slate-100",
                            )}
                          >
                            <input
                              type="checkbox"
                              checked={on}
                              disabled={busy || !!other}
                              onChange={() =>
                                save(() =>
                                  api.updateLabelGroup(
                                    group.id,
                                    group.name,
                                    on
                                      ? group.channels.filter((x) => x !== ch)
                                      : [...group.channels, ch],
                                  ),
                                )
                              }
                            />
                            {pageName(ch)}
                            {other && (
                              <span className="text-xs">
                                (đang dùng nhóm {other.name})
                              </span>
                            )}
                          </label>
                        );
                      })
                    }
                  </Menu>
                </div>
                <span className="flex-1" />
                <Menu
                  title="Nhóm này"
                  button={<Ellipsis className="size-5" />}
                  className="rounded p-1.5 text-slate-600 hover:bg-slate-100"
                  panelClassName="right-0"
                >
                  {(close) => (
                    <>
                      <MenuItem
                        onClick={() => {
                          close();
                          show({ kind: "group", group });
                        }}
                      >
                        <Pencil className="size-4" />
                        Đổi tên nhóm
                      </MenuItem>
                      <MenuItem
                        danger
                        onClick={() => {
                          close();
                          show({ kind: "delete-group", group });
                        }}
                      >
                        <Trash2 className="size-4" />
                        Xóa nhóm
                      </MenuItem>
                    </>
                  )}
                </Menu>
              </div>
              <p className="mt-1.5 text-xs text-slate-500">
                Khi có page mới, bạn cần chọn thêm page để sử dụng nhãn trong
                nhóm. Mỗi page dùng một nhóm.
              </p>
            </div>

            <div>
              <div className="flex flex-wrap items-center gap-2.5">
                <ActionButton
                  icon={Plus}
                  className="bg-[#0d7bff] hover:bg-[#0a68d8]"
                  onClick={() => show({ kind: "label" })}
                >
                  Thêm mới
                </ActionButton>
                <ActionButton
                  icon={Copy}
                  className="bg-[#2e9e73] hover:bg-[#268561]"
                  disabled={selected.length === 0 || groups.length < 2}
                  title={
                    groups.length < 2
                      ? "Cần có từ 2 nhóm"
                      : "Chọn nhãn trong bảng trước"
                  }
                  onClick={() => show({ kind: "copy" })}
                >
                  Sao chép nhãn
                </ActionButton>
                <ActionButton
                  icon={Trash2}
                  className="bg-[#f04438] hover:bg-[#d92d20]"
                  disabled={selected.length === 0}
                  title="Chọn nhãn trong bảng trước"
                  onClick={() =>
                    show({ kind: "delete-labels", labels: selected })
                  }
                >
                  Xóa nhãn
                </ActionButton>
                {selected.length > 0 && (
                  <span className="text-slate-500">
                    Đã chọn {selected.length}
                  </span>
                )}
                {!open && failed && (
                  <span className="text-red-600">{failed}</span>
                )}
                {notice && <span className="text-emerald-700">{notice}</span>}
                <span className="flex-1" />
                <input
                  value={q}
                  onChange={(e) => setQ(e.target.value)}
                  placeholder="Tìm theo tên nhãn"
                  className="h-9 w-[378px] rounded border border-slate-300 px-3 outline-none focus:border-[#0d7bff]"
                />
              </div>
              <p className="mt-6 pr-5 text-right">Số lượng: {shown.length}</p>

              <table className="mt-2.5 w-full border-collapse [&_td]:border [&_td]:border-slate-200 [&_td]:px-3 [&_td]:py-2.5 [&_th]:border [&_th]:border-slate-200 [&_th]:px-3 [&_th]:py-2.5">
                <thead>
                  <tr className="border-b-2 border-b-slate-300 bg-slate-100">
                    <th className="w-12">
                      <input
                        type="checkbox"
                        title="Chọn tất cả"
                        checked={
                          shown.length > 0 && selected.length === shown.length
                        }
                        onChange={(e) =>
                          setPicked(
                            new Set(
                              e.target.checked ? shown.map((l) => l.id) : [],
                            ),
                          )
                        }
                        className="size-4 align-middle"
                      />
                    </th>
                    <th className="w-[11%] font-semibold">Phím tắt</th>
                    <th className="text-left font-semibold">Tên nhãn</th>
                    <th className="w-[19%] font-semibold">Thứ tự</th>
                    <th className="w-[12%] font-semibold">Trạng thái</th>
                    <th className="w-[14%] font-semibold">Ngày tạo</th>
                    <th className="w-[92px]">
                      <Settings className="mx-auto size-4" />
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {shown.map((l) => (
                    <tr key={l.id} className="text-center hover:bg-slate-50">
                      <td>
                        <input
                          type="checkbox"
                          checked={picked.has(l.id)}
                          onChange={() => {
                            const next = new Set(picked);
                            if (!next.delete(l.id)) next.add(l.id);
                            setPicked(next);
                          }}
                          className="size-4 align-middle"
                        />
                      </td>
                      <td
                        title={
                          l.shortcut && l.shortcut.length > 1
                            ? "Bấm Ctrl + Alt, gõ mã này rồi Enter"
                            : undefined
                        }
                      >
                        {l.shortcut && shortcutText(l.shortcut)}
                      </td>
                      <td className="text-left">
                        <LabelBlock label={l} />
                      </td>
                      <td className="text-left">
                        <input
                          key={l.position}
                          type="number"
                          min={0}
                          max={MAX_POSITION}
                          defaultValue={l.position}
                          title="Số nhỏ đứng trước"
                          onKeyDown={(e) =>
                            e.key === "Enter" && e.currentTarget.blur()
                          }
                          onBlur={(e) => {
                            const position = e.target.valueAsNumber;
                            if (
                              !Number.isInteger(position) ||
                              position < 0 ||
                              position > MAX_POSITION
                            )
                              e.target.value = String(l.position);
                            else if (position !== l.position)
                              void edit(l, { position });
                          }}
                          className="h-9 w-[72px] rounded border border-slate-300 px-3 outline-none focus:border-[#0d7bff]"
                        />
                      </td>
                      <td>
                        <button
                          role="switch"
                          aria-checked={l.enabled}
                          disabled={busy}
                          title={
                            l.enabled
                              ? "Đang dùng. Bấm để tắt"
                              : "Đã tắt. Bấm để dùng lại"
                          }
                          onClick={() => edit(l, { enabled: !l.enabled })}
                          className={cn(
                            "inline-flex h-5 w-9 items-center rounded-full border p-0.5 align-middle transition-colors",
                            l.enabled
                              ? "border-[#0d7bff] bg-[#0d7bff]"
                              : "border-slate-300 bg-white",
                          )}
                        >
                          <span
                            className={cn(
                              "size-3.5 rounded-full transition-transform",
                              l.enabled
                                ? "translate-x-4 bg-white"
                                : "bg-slate-500",
                            )}
                          />
                        </button>
                      </td>
                      <td title={fullTime(l.createdAt)}>
                        {new Date(l.createdAt).toLocaleDateString("vi-VN", {
                          day: "2-digit",
                          month: "2-digit",
                          year: "numeric",
                        })}
                      </td>
                      <td>
                        <Menu
                          title="Sửa, xóa"
                          className="flex items-center gap-1 rounded p-1 text-slate-600 hover:bg-slate-200"
                          panelClassName="right-0"
                          button={
                            <>
                              <Settings className="size-3.5" />
                              <ChevronDown className="size-3.5" />
                            </>
                          }
                        >
                          {(close) => (
                            <>
                              <MenuItem
                                onClick={() => {
                                  close();
                                  show({ kind: "label", label: l });
                                }}
                              >
                                <Pencil className="size-4" />
                                Sửa nhãn
                              </MenuItem>
                              <MenuItem
                                danger
                                onClick={() => {
                                  close();
                                  show({ kind: "delete-labels", labels: [l] });
                                }}
                              >
                                <Trash2 className="size-4" />
                                Xóa nhãn này
                              </MenuItem>
                            </>
                          )}
                        </Menu>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              {shown.length === 0 && (
                <p className="border border-t-0 border-slate-200 py-6 text-center text-slate-500">
                  {needle ? "Không có nhãn này" : "Nhóm này chưa có nhãn"}
                </p>
              )}
            </div>
          </>
        )}
      </div>

      {open?.kind === "label" && group && (
        <LabelDialog
          {...dialog}
          label={open.label}
          onSave={(input) =>
            save(() =>
              open.label
                ? api.updateLabel(open.label.id, input)
                : api.createLabel(group.id, input),
            )
          }
        />
      )}
      {open?.kind === "group" && (
        <GroupDialog
          {...dialog}
          group={open.group}
          onSave={(name) =>
            save(async () => {
              if (open.group)
                await api.updateLabelGroup(
                  open.group.id,
                  name,
                  open.group.channels,
                );
              else choose((await api.createLabelGroup(name)).id);
            })
          }
        />
      )}
      {open?.kind === "copy" && group && (
        <CopyDialog
          {...dialog}
          count={selected.length}
          targets={groups.filter((g) => g.id !== group.id)}
          onSave={(to) =>
            save(async () => {
              const { copied } = await api.copyLabels(
                selected.map((l) => l.id),
                to,
              );
              const skipped = selected.length - copied;
              setPicked(new Set());
              setNotice(
                `Đã sao chép ${copied} nhãn${skipped > 0 ? `, bỏ qua ${skipped} nhãn trùng tên` : ""}.`,
              );
            })
          }
        />
      )}
      {open?.kind === "delete-labels" && (
        <DeleteDialog
          {...dialog}
          title={
            open.labels.length === 1
              ? `Xóa nhãn "${open.labels[0].name}"?`
              : `Xóa ${open.labels.length} nhãn?`
          }
          onConfirm={() =>
            save(async () => {
              await api.deleteLabels(open.labels.map((l) => l.id));
              setPicked(new Set());
            })
          }
        >
          Các hội thoại đang có nhãn này sẽ mất nhãn, và không khôi phục được.
          Nếu chỉ muốn ngừng dùng, hãy tắt ở cột Trạng thái: hội thoại cũ vẫn
          giữ nhãn.
        </DeleteDialog>
      )}
      {open?.kind === "delete-group" && (
        <DeleteDialog
          {...dialog}
          title={`Xóa nhóm "${open.group.name}"?`}
          onConfirm={() => save(() => api.deleteLabelGroup(open.group.id))}
        >
          {open.group.labels.length > 0
            ? `${open.group.labels.length} nhãn trong nhóm cũng bị xóa. Các hội thoại đang có những nhãn này sẽ mất nhãn, và không khôi phục được.`
            : "Nhóm này chưa có nhãn."}
        </DeleteDialog>
      )}
    </div>
  );
}

export function ActionButton({
  icon: Icon,
  className,
  children,
  ...button
}: { icon: LucideIcon } & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  return (
    <button
      {...button}
      className={cn(
        "flex h-9 items-center gap-2 rounded px-3.5 text-[13px] font-medium text-white disabled:opacity-60",
        className,
      )}
    >
      <Icon className="size-4" />
      {children}
    </button>
  );
}
