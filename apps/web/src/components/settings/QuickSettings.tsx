"use client";

import { useQueryClient } from "@tanstack/react-query";
import {
  ChevronDown,
  Copy,
  Ellipsis,
  Eye,
  FileDown,
  FileUp,
  Pencil,
  Plus,
  Settings,
  Trash2,
} from "lucide-react";
import { useState } from "react";
import {
  api,
  HttpError,
  type QuickGroup,
  type QuickMessage,
  type QuickMessageInput,
} from "@/lib/api";
import { fullTime } from "@/lib/format";
import {
  asInput,
  matchesQuick,
  quickNumbers,
  useQuickGroups,
} from "@/lib/quick";
import { allPages, pageName } from "@/lib/pages";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { writeXlsx } from "@/lib/xlsx";
import { LabelBlock } from "./LabelBlock";
import { CopyDialog, DeleteDialog, GroupDialog } from "./LabelDialogs";
import { ActionButton } from "./LabelSettings";
import { Menu, MenuItem } from "./Menu";
import { AttachmentsDialog, ImportDialog, QuickDialog } from "./QuickDialogs";
import { toSheet } from "./quickSheet";

/** Same limit as the API (domain::clean_quick_message). */
const MAX_POSITION = 100_000;

type Open =
  | { kind: "message"; message?: QuickMessage }
  | { kind: "group"; group?: QuickGroup }
  | { kind: "copy" }
  | { kind: "import" }
  | { kind: "attachments"; message: QuickMessage }
  | { kind: "delete-messages"; messages: QuickMessage[] }
  | { kind: "delete-group"; group: QuickGroup };

function errorText(e: unknown) {
  if (e instanceof HttpError) {
    if (e.conflict === "name") return "Tên nhóm này đã có. Hãy đặt tên khác.";
    if (e.conflict === "shortcut")
      return "Phím tắt này đã dùng cho tin nhắn khác trong nhóm.";
    if (e.conflict === "channel")
      return "Page này đang dùng nhóm tin nhắn khác.";
    if (e.status === 404) return "Tin nhắn hoặc nhóm này đã bị xóa.";
    // Someone else saved it meanwhile: the server says so.
    if (e.status === 409 && e.said) return e.said;
    if (e.status === 413 || e.status === 415)
      return "Có ảnh hoặc file không gửi được: quá lớn hoặc không đúng loại.";
    if (e.status === 400)
      return "Có ô chưa đúng. Hãy xem lại tiêu đề, phím tắt và nội dung.";
  }
  return "Chưa lưu được. Hãy thử lại.";
}

function download(blob: Blob, name: string) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

const day = (iso: string) =>
  new Date(iso).toLocaleString("vi-VN", {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });

export function QuickSettings() {
  const qc = useQueryClient();
  const { groups, isPending, error } = useQuickGroups();
  const [groupId, setGroupId] = useState<number | null>(null);
  const [q, setQ] = useState("");
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const [open, setOpen] = useState<Open | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const group = groups.find((g) => g.id === groupId) ?? groups[0];
  const needle = fold(q.trim());
  const shown = group?.messages.filter((m) => matchesQuick(m, needle)) ?? [];
  // Never act on a message that the search hides.
  const selected = shown.filter((m) => picked.has(m.id));
  const numbers = quickNumbers(group);
  const categories = [
    ...new Set(
      group?.messages.flatMap((m) => (m.category ? [m.category] : [])),
    ),
  ].sort();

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
      await qc.invalidateQueries({ queryKey: qk.quickGroups });
      setBusy(false);
    }
  };
  const edit = (m: QuickMessage, change: Partial<QuickMessageInput>) =>
    save(() => api.updateQuick(m.id, asInput(m, change)));
  const dialog = { busy, failed, onClose: () => show(null) };
  const exportSheet = () => {
    if (!group) return;
    const { rows, widths } = toSheet(group);
    download(
      writeXlsx(rows, widths),
      `tin-nhan-nhanh-${fold(group.name).replace(/[^0-9a-z]+/g, "-")}.xlsx`,
    );
  };
  const template = () => {
    const { rows, widths } = toSheet(null);
    const example = [
      "/chao",
      "Chào khách",
      "Chào hỏi",
      "",
      "Dạ em chào anh/chị, em có thể giúp gì ạ?",
      "#0d7bff",
      "#ffffff",
      "Bật",
      "Ảnh trước",
      "",
      "",
    ];
    download(writeXlsx([rows[0], example], widths), "mau-tin-nhan-nhanh.xlsx");
  };

  if (isPending)
    return (
      <p className="p-6 text-center text-slate-500">Đang tải tin nhắn nhanh…</p>
    );
  if (error && groups.length === 0)
    return (
      <p className="p-6 text-center text-red-600">
        Chưa tải được tin nhắn nhanh. Hãy tải lại trang.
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
          title="Chưa có. Muốn tin nhắn riêng cho một page: tạo một nhóm chỉ có page đó"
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
                  "-mb-px border-b-2 px-4 py-2.5 font-medium uppercase",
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
            Chưa có nhóm tin nhắn nào. Bấm &quot;Thêm nhóm&quot; để bắt đầu.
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
                                  api.updateQuickGroup(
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
              <p className="mt-2.5">
                <span className="font-medium">Pages đang áp dụng: </span>
                {group.channels.length > 0 ? (
                  group.channels.join(", ")
                ) : (
                  <span className="text-slate-500">chưa có page nào</span>
                )}
              </p>
              <label
                title={`Bật: tin không có phím tắt được chọn bằng "/" và số thứ tự của nó trong các tin đang dùng (ví dụ /3). Tắt: tin không có phím tắt không hiện khi gõ "/".`}
                className="mt-2.5 flex w-fit cursor-pointer items-center gap-2"
              >
                <input
                  type="checkbox"
                  checked={!group.autoNumbers}
                  disabled={busy}
                  onChange={(e) =>
                    save(() =>
                      api.updateQuickGroup(
                        group.id,
                        group.name,
                        group.channels,
                        !e.target.checked,
                      ),
                    )
                  }
                  className="size-4"
                />
                Tắt tự động hiển thị phím tắt theo số thứ tự
              </label>
            </div>

            <div>
              <div className="flex flex-wrap items-center gap-2.5">
                <Menu
                  className="flex h-9 items-center gap-2 rounded bg-[#0d7bff] px-3.5 text-[13px] font-medium text-white hover:bg-[#0a68d8]"
                  panelClassName="left-0 min-w-44"
                  button={
                    <>
                      <Plus className="size-4" />
                      Thêm mới
                      <ChevronDown className="size-4" />
                    </>
                  }
                >
                  {(close) => (
                    <>
                      <MenuItem
                        onClick={() => {
                          close();
                          show({ kind: "message" });
                        }}
                      >
                        <Pencil className="size-4" />
                        Tạo tin nhắn
                      </MenuItem>
                      <MenuItem
                        onClick={() => {
                          close();
                          show({ kind: "import" });
                        }}
                      >
                        <FileUp className="size-4" />
                        Import Excel
                      </MenuItem>
                    </>
                  )}
                </Menu>
                <ActionButton
                  icon={FileDown}
                  className="bg-[#16a34a] hover:bg-[#15803d]"
                  disabled={group.messages.length === 0}
                  title="Tải về file .xlsx các tin nhắn của nhóm này (không gồm ảnh, file)"
                  onClick={exportSheet}
                >
                  Xuất excel
                </ActionButton>
                <ActionButton
                  icon={Copy}
                  className="bg-[#2e9e73] hover:bg-[#268561]"
                  disabled={selected.length === 0 || groups.length < 2}
                  title={
                    groups.length < 2
                      ? "Cần có từ 2 nhóm"
                      : "Chọn tin nhắn trong bảng trước"
                  }
                  onClick={() => show({ kind: "copy" })}
                >
                  Sao chép tin nhắn
                </ActionButton>
                <ActionButton
                  icon={Trash2}
                  className="bg-[#f04438] hover:bg-[#d92d20]"
                  disabled={selected.length === 0}
                  title="Chọn tin nhắn trong bảng trước"
                  onClick={() =>
                    show({ kind: "delete-messages", messages: selected })
                  }
                >
                  Xóa tin nhắn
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
                  placeholder="Tìm bằng tiêu đề, nội dung tin nhắn"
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
                              e.target.checked ? shown.map((m) => m.id) : [],
                            ),
                          )
                        }
                        className="size-4 align-middle"
                      />
                    </th>
                    <th className="w-[7%] font-semibold">Phím tắt</th>
                    <th className="w-[13%] text-left font-semibold">Tiêu đề</th>
                    <th className="w-[9%] font-semibold">Danh mục</th>
                    <th className="w-[7%] font-semibold">Thứ tự</th>
                    <th className="text-left font-semibold">Tin nhắn</th>
                    <th className="w-[7%] font-semibold">Tin nhắn con</th>
                    <th className="w-[7%] font-semibold">Tệp đính kèm</th>
                    <th className="w-[7%] font-semibold">Trạng thái</th>
                    <th className="w-[10%] font-semibold">Ngày tạo</th>
                    <th className="w-[72px]">
                      <Settings className="mx-auto size-4" />
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {shown.map((m) => {
                    const files =
                      m.attachments.length +
                      m.children.reduce((n, c) => n + c.attachments.length, 0);
                    return (
                      <tr key={m.id} className="text-center hover:bg-slate-50">
                        <td>
                          <input
                            type="checkbox"
                            checked={picked.has(m.id)}
                            onChange={() => {
                              const next = new Set(picked);
                              if (!next.delete(m.id)) next.add(m.id);
                              setPicked(next);
                            }}
                            className="size-4 align-middle"
                          />
                        </td>
                        <td>
                          {m.shortcut
                            ? `/${m.shortcut}`
                            : numbers.has(m.id) && (
                                <span
                                  title="Số thứ tự tự đánh (STT): gõ / và số này trong ô chat"
                                  className="text-slate-400"
                                >
                                  /{numbers.get(m.id)}
                                </span>
                              )}
                        </td>
                        <td className="text-left">
                          <LabelBlock
                            label={{
                              name: m.title,
                              background: m.background,
                              color: m.color,
                            }}
                          />
                        </td>
                        <td>{m.category}</td>
                        <td>
                          <input
                            key={m.position}
                            type="number"
                            min={0}
                            max={MAX_POSITION}
                            defaultValue={m.position}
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
                                e.target.value = String(m.position);
                              else if (position !== m.position)
                                void edit(m, { position });
                            }}
                            className="h-9 w-[72px] rounded border border-slate-300 px-3 outline-none focus:border-[#0d7bff]"
                          />
                        </td>
                        <td className="text-left">
                          <p
                            title={m.content}
                            className="line-clamp-3 whitespace-pre-line"
                          >
                            {m.content}
                          </p>
                        </td>
                        <td>{m.children.length}</td>
                        <td>
                          {files > 0 && (
                            <button
                              title={`Xem ${files} ảnh, file`}
                              onClick={() =>
                                show({ kind: "attachments", message: m })
                              }
                              className="inline-flex size-8 items-center justify-center rounded bg-[#f79009] text-white hover:bg-[#dc6803]"
                            >
                              <Eye className="size-4" />
                            </button>
                          )}
                        </td>
                        <td>
                          <button
                            role="switch"
                            aria-checked={m.enabled}
                            disabled={busy}
                            title={
                              m.enabled
                                ? "Đang dùng. Bấm để tắt"
                                : "Đã tắt. Bấm để dùng lại"
                            }
                            onClick={() => edit(m, { enabled: !m.enabled })}
                            className={cn(
                              "inline-flex h-5 w-9 items-center rounded-full border p-0.5 align-middle transition-colors",
                              m.enabled
                                ? "border-[#0d7bff] bg-[#0d7bff]"
                                : "border-slate-300 bg-white",
                            )}
                          >
                            <span
                              className={cn(
                                "size-3.5 rounded-full transition-transform",
                                m.enabled
                                  ? "translate-x-4 bg-white"
                                  : "bg-slate-500",
                              )}
                            />
                          </button>
                        </td>
                        <td title={fullTime(m.createdAt)}>
                          {day(m.createdAt)}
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
                                    show({ kind: "message", message: m });
                                  }}
                                >
                                  <Pencil className="size-4" />
                                  Sửa tin nhắn
                                </MenuItem>
                                <MenuItem
                                  danger
                                  onClick={() => {
                                    close();
                                    show({
                                      kind: "delete-messages",
                                      messages: [m],
                                    });
                                  }}
                                >
                                  <Trash2 className="size-4" />
                                  Xóa tin nhắn này
                                </MenuItem>
                              </>
                            )}
                          </Menu>
                        </td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
              {shown.length === 0 && (
                <p className="border border-t-0 border-slate-200 py-6 text-center text-slate-500">
                  {needle
                    ? "Không có tin nhắn nào khớp"
                    : "Nhóm này chưa có tin nhắn"}
                </p>
              )}
            </div>
          </>
        )}
      </div>

      {open?.kind === "message" && group && (
        <QuickDialog
          {...dialog}
          message={open.message}
          categories={categories}
          onSave={(build) =>
            save(async () => {
              const input = await build();
              if (open.message) await api.updateQuick(open.message.id, input);
              else await api.createQuick(group.id, input);
            })
          }
        />
      )}
      {open?.kind === "import" && group && (
        <ImportDialog
          {...dialog}
          taken={
            new Set(
              group.messages.flatMap((m) => (m.shortcut ? [m.shortcut] : [])),
            )
          }
          onTemplate={template}
          onSave={(items) =>
            save(async () => {
              const { ids } = await api.importQuick(group.id, items);
              setNotice(`Đã nhập ${ids.length} tin nhắn.`);
            })
          }
        />
      )}
      {open?.kind === "attachments" && (
        <AttachmentsDialog message={open.message} onClose={() => show(null)} />
      )}
      {open?.kind === "group" && (
        <GroupDialog
          {...dialog}
          group={open.group}
          onSave={(name) =>
            save(async () => {
              if (open.group)
                await api.updateQuickGroup(
                  open.group.id,
                  name,
                  open.group.channels,
                );
              else choose((await api.createQuickGroup(name)).id);
            })
          }
        />
      )}
      {open?.kind === "copy" && group && (
        <CopyDialog
          {...dialog}
          count={selected.length}
          targets={groups.filter((g) => g.id !== group.id)}
          what="tin nhắn"
          rule="Phím tắt đã dùng ở nhóm kia thì để trống. Ảnh và file được sao chép theo."
          onSave={(to) =>
            save(async () => {
              const { copied } = await api.copyQuick(
                selected.map((m) => m.id),
                to,
              );
              setPicked(new Set());
              setNotice(`Đã sao chép ${copied} tin nhắn.`);
            })
          }
        />
      )}
      {open?.kind === "delete-messages" && (
        <DeleteDialog
          {...dialog}
          title={
            open.messages.length === 1
              ? `Xóa tin nhắn "${open.messages[0].title}"?`
              : `Xóa ${open.messages.length} tin nhắn?`
          }
          onConfirm={() =>
            save(async () => {
              await api.deleteQuick(open.messages.map((m) => m.id));
              setPicked(new Set());
            })
          }
        >
          Không khôi phục được. Các tin đã gửi cho khách vẫn giữ nguyên. Nếu chỉ
          muốn ngừng dùng, hãy tắt ở cột Trạng thái.
        </DeleteDialog>
      )}
      {open?.kind === "delete-group" && (
        <DeleteDialog
          {...dialog}
          title={`Xóa nhóm "${open.group.name}"?`}
          onConfirm={() => save(() => api.deleteQuickGroup(open.group.id))}
        >
          {open.group.messages.length > 0
            ? `${open.group.messages.length} tin nhắn trong nhóm cũng bị xóa, và không khôi phục được.`
            : "Nhóm này chưa có tin nhắn."}
        </DeleteDialog>
      )}
    </div>
  );
}
