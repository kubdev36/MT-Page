"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  ChevronDown,
  CircleHelp,
  KeyRound,
  Lock,
  LockOpen,
  Menu as MenuIcon,
  Pencil,
  Link2,
  Plus,
  Unlink,
  Settings,
  ShieldCheck,
  Trash2,
  UserCog,
  Users,
} from "lucide-react";
import { useState } from "react";
import { api, HttpError, type StaffMember } from "@/lib/api";
import { avatarColor, initials } from "@/lib/format";
import { useMe } from "@/lib/me";
import { withoutPages, withPages } from "@/lib/page-access";
import { allPages } from "@/lib/pages";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { FormDialog } from "./LabelDialogs";
import { Menu, MenuItem } from "./Menu";
import { PermissionGroups } from "./PermissionGroups";
import { PermissionMatrix } from "./PermissionMatrix";
import { groupsKey, staffKey } from "./staffKeys";
import { PageStack, PagesDialog, BulkPagesDialog } from "./StaffPages";
import {
  type SettingsTab,
  AddDialog,
  NameDialog,
  RoleDialog,
  clock,
  BulkHoursDialog,
  SettingsDialog,
  LockDialog,
} from "./StaffDialogs";

type Open =
  | { kind: "add" }
  | { kind: "name"; member: StaffMember }
  | { kind: "role"; member: StaffMember }
  | { kind: "settings"; member: StaffMember; tab: SettingsTab }
  | { kind: "lock"; members: StaffMember[]; locked: boolean }
  | { kind: "hours"; members: StaffMember[] }
  | { kind: "pages"; member: StaffMember }
  | { kind: "bulk-pages"; members: StaffMember[]; adding: boolean }
  | { kind: "delete"; member: StaffMember };

/** "07:39 7/4/24", as on Vpage. */
function stamp(iso: string | null) {
  if (!iso) return "—";
  const d = new Date(iso);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(d.getHours())}:${two(d.getMinutes())} ${d.getDate()}/${d.getMonth() + 1}/${String(d.getFullYear()).slice(-2)}`;
}

function errorText(e: unknown) {
  if (e instanceof HttpError && e.status !== 0 && e.status < 500)
    return e.message;
  return "Chưa lưu được. Hãy thử lại.";
}

export function StaffSettings() {
  const me = useMe();
  if (!me) return null;
  if (!me.rights.includes("staff.manage")) {
    return (
      <div className="rounded-md bg-white p-8 text-center text-zinc-600">
        <ShieldCheck className="mx-auto mb-3 size-8 text-zinc-400" />
        Nhóm quyền của bạn không được xem và quản lý nhân viên.
      </div>
    );
  }
  return <StaffTabs myUsername={me.username} />;
}

function StaffTabs({ myUsername }: { myUsername: string }) {
  const [tab, setTab] = useState<"staff" | "groups" | "rights">("staff");
  return (
    <div className="overflow-hidden rounded-md bg-white">
      <div className="flex border-b border-slate-200 px-1">
        <Tab
          icon={Users}
          active={tab === "staff"}
          onClick={() => setTab("staff")}
        >
          Nhân viên
        </Tab>
        <Tab
          icon={UserCog}
          active={tab === "groups"}
          onClick={() => setTab("groups")}
        >
          Nhóm quyền
        </Tab>
        <Tab
          icon={KeyRound}
          active={tab === "rights"}
          onClick={() => setTab("rights")}
        >
          Phân quyền
        </Tab>
      </div>
      {tab === "staff" && <StaffPanel myUsername={myUsername} />}
      {tab === "groups" && <PermissionGroups />}
      {tab === "rights" && <PermissionMatrix />}
    </div>
  );
}

function StaffPanel({ myUsername }: { myUsername: string }) {
  const qc = useQueryClient();
  const staff = useQuery({ queryKey: staffKey, queryFn: api.staff });
  const [typed, setTyped] = useState("");
  const [filter, setFilter] = useState("");
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [open, setOpen] = useState<Open | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState<string | null>(null);

  const all = staff.data ?? [];
  const shown = filter
    ? all.filter((s) =>
        fold(`${s.displayName} ${s.username}`).includes(fold(filter)),
      )
    : all;
  const pickedRows = shown.filter((s) => picked.has(s.username));
  const allPicked = shown.length > 0 && pickedRows.length === shown.length;

  const show = (o: Open | null) => {
    setFailed(null);
    setOpen(o);
  };
  /** Runs the change, then reloads the list; the dialog stays open with the reason when it fails. */
  const run = async (work: () => Promise<unknown>) => {
    setBusy(true);
    setFailed(null);
    try {
      await work();
      setOpen(null);
      setPicked(new Set());
    } catch (e) {
      setFailed(errorText(e));
    } finally {
      setBusy(false);
      qc.invalidateQueries({ queryKey: staffKey });
      qc.invalidateQueries({ queryKey: groupsKey });
    }
  };

  return (
    <div>
      <div className="bg-[#f6f7f9] px-5 pt-5 pb-0">
        <form
          className="flex justify-end gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            setFilter(typed.trim());
          }}
        >
          <input
            value={typed}
            onChange={(e) => setTyped(e.target.value)}
            placeholder="Tên nhân viên"
            className="h-10 w-[144px] rounded border border-slate-300 bg-white px-3.5 outline-none focus:border-[#0d7bff]"
          />
          <button
            type="submit"
            className="h-10 rounded bg-[#1fa39a] px-4 font-medium text-white hover:bg-[#1a8f87]"
          >
            Lọc
          </button>
        </form>
        <div className="mt-4 mb-5 flex items-center gap-5">
          <button
            type="button"
            onClick={() => show({ kind: "add" })}
            className="flex h-9 items-center gap-1.5 rounded bg-[#43a047] px-3.5 text-[13px] font-medium text-white hover:bg-[#388e3c]"
          >
            <Plus className="size-4" />
            Thêm mới
          </button>
          <Menu
            className="flex h-9 items-center gap-2 rounded border border-slate-300 bg-white px-3 text-[13px]"
            panelClassName="left-0 min-w-56"
            button={
              <>
                Thao tác <ChevronDown className="size-4" />
              </>
            }
          >
            {(close) => (
              <>
                {pickedRows.length === 0 && (
                  <p className="px-3 py-2 whitespace-nowrap text-zinc-500">
                    Hãy tích chọn nhân viên trước.
                  </p>
                )}
                <MenuItem
                  disabled={pickedRows.length === 0}
                  onClick={() => {
                    close();
                    show({ kind: "hours", members: pickedRows });
                  }}
                >
                  <Settings className="size-4" strokeWidth={1.75} /> Cài đặt
                  giới hạn đăng nhập
                </MenuItem>
                <MenuItem
                  disabled={pickedRows.length === 0}
                  onClick={() => {
                    close();
                    show({ kind: "bulk-pages", members: pickedRows, adding: false });
                  }}
                >
                  <Unlink className="size-4" /> Gỡ page
                </MenuItem>
                <MenuItem
                  disabled={pickedRows.length === 0}
                  onClick={() => {
                    close();
                    show({ kind: "bulk-pages", members: pickedRows, adding: true });
                  }}
                >
                  <Link2 className="size-4" /> Gắn page
                </MenuItem>
              </>
            )}
          </Menu>
          <span className="ml-auto">Số lượng: {shown.length}</span>
        </div>
      </div>

      <div className="overflow-x-auto">
        <table className="w-full border-collapse text-[15px]">
          <thead>
            <tr className="border-y border-slate-300 bg-[#f6f7f9] text-center font-semibold">
              <th className="w-[42px] border-r border-slate-200 py-2.5">
                <input
                  type="checkbox"
                  aria-label="Chọn tất cả"
                  checked={allPicked}
                  onChange={() =>
                    setPicked(
                      allPicked
                        ? new Set()
                        : new Set(shown.map((s) => s.username)),
                    )
                  }
                  className="size-4 align-middle"
                />
              </th>
              <th className="w-[80px] border-r border-slate-200 font-semibold">
                Avatar
              </th>
              <th className="min-w-[260px] border-r border-slate-200 font-semibold">
                Tên nhân viên / Tên đăng nhập
              </th>
              <th className="w-[286px] min-w-[230px] border-r border-slate-200 font-semibold">
                Quyền sử dụng
              </th>
              <th className="w-[166px] border-r border-slate-200 font-semibold">
                <span className="inline-flex items-center gap-1.5">
                  Pages quản lý
                  <span title="Các page người này được xem, trả lời và xem báo cáo. Bấm vào ô để sửa. Giám đốc luôn có tất cả các page.">
                    <CircleHelp className="size-4 text-zinc-500" />
                  </span>
                </span>
              </th>
              <th className="w-[168px] border-r border-slate-200 font-semibold whitespace-nowrap">
                Truy cập gần nhất
              </th>
              <th className="w-[143px] border-r border-slate-200 font-semibold">
                Ngày tạo
              </th>
              <th className="w-[82px] border-r border-slate-200 font-semibold">
                Cài đặt
              </th>
              <th className="w-[68px]">
                <Settings className="mx-auto size-[18px]" strokeWidth={1.75} />
              </th>
            </tr>
          </thead>
          <tbody>
            {staff.isPending && (
              <tr>
                <td colSpan={9} className="py-10 text-center text-zinc-500">
                  Đang tải...
                </td>
              </tr>
            )}
            {staff.isError && (
              <tr>
                <td colSpan={9} className="py-10 text-center text-red-600">
                  Không tải được danh sách nhân viên.
                </td>
              </tr>
            )}
            {staff.isSuccess && shown.length === 0 && (
              <tr>
                <td colSpan={9} className="py-10 text-center text-zinc-500">
                  Không có nhân viên nào.
                </td>
              </tr>
            )}
            {shown.map((s) => {
              const self = s.username === myUsername;
              return (
                <tr
                  key={s.id}
                  className={cn(
                    "border-b border-slate-200",
                    s.locked ? "bg-slate-50" : "even:bg-white odd:bg-[#fafbfc]",
                  )}
                >
                  <td className="border-r border-slate-200 text-center">
                    <input
                      type="checkbox"
                      aria-label={`Chọn ${s.displayName}`}
                      checked={picked.has(s.username)}
                      onChange={() => {
                        const next = new Set(picked);
                        if (!next.delete(s.username)) next.add(s.username);
                        setPicked(next);
                      }}
                      className="size-4 align-middle"
                    />
                  </td>
                  <td className="border-r border-slate-200">
                    <div
                      className={cn(
                        "mx-auto flex size-10 items-center justify-center rounded-full text-sm font-semibold text-white",
                        s.locked ? "bg-zinc-400" : avatarColor(s.username),
                      )}
                    >
                      {initials(s.displayName)}
                    </div>
                  </td>
                  <td className="border-r border-slate-200 px-3 py-2.5 leading-[22px]">
                    <div className="flex items-center gap-2">
                      <span
                        className={cn("uppercase", s.locked && "text-zinc-500")}
                      >
                        {s.displayName}
                      </span>
                      <IconButton
                        title="Sửa tên"
                        onClick={() => show({ kind: "name", member: s })}
                      />
                    </div>
                    <div>{s.username}</div>
                    <div className="flex gap-1.5">
                      {self && (
                        <span className="rounded bg-blue-50 px-1.5 text-xs leading-5 text-[#0d7bff]">
                          Bạn
                        </span>
                      )}
                      {s.locked && (
                        <span className="inline-flex items-center gap-1 rounded bg-red-50 px-1.5 text-xs leading-5 text-red-600">
                          <Lock className="size-3" /> Đã khóa
                        </span>
                      )}
                    </div>
                  </td>
                  <td className="border-r border-slate-200 px-3">
                    <div className="flex items-center">
                      <span className="flex-1">{s.groupName}</span>
                      <span className="mx-3 h-6 border-l border-slate-200" />
                      <IconButton
                        title={
                          self
                            ? "Không tự đổi quyền của mình được"
                            : "Đổi quyền"
                        }
                        disabled={self}
                        onClick={() => show({ kind: "role", member: s })}
                      />
                    </div>
                  </td>
                  <td className="border-r border-slate-200">
                    <PageStack member={s} onEdit={() => show({ kind: "pages", member: s })} />
                  </td>
                  <td className="border-r border-slate-200 px-3 leading-[22px]">
                    <div title="Lần dùng gần nhất">{stamp(s.lastSeenAt)}</div>
                    <div title="Lần đăng nhập gần nhất (giữ 30 ngày)">
                      {stamp(s.lastLoginAt)}
                    </div>
                  </td>
                  <td className="border-r border-slate-200 px-3">
                    {stamp(s.createdAt)}
                  </td>
                  <td className="border-r border-slate-200 text-center">
                    <button
                      type="button"
                      title={
                        s.loginHours.enabled && s.role !== "director"
                          ? `Cài đặt nhân viên · đăng nhập ${clock(s.loginHours.from)}–${clock(s.loginHours.to)}`
                          : "Cài đặt nhân viên"
                      }
                      onClick={() =>
                        show({ kind: "settings", member: s, tab: "hours" })
                      }
                      className="text-[#0d7bff] hover:text-[#0a68d8]"
                    >
                      <Settings className="size-5" strokeWidth={1.75} />
                    </button>
                    {s.loginHours.enabled && s.role !== "director" && (
                      <div className="text-[11px] leading-4 text-zinc-500">
                        {clock(s.loginHours.from)}–{clock(s.loginHours.to)}
                      </div>
                    )}
                  </td>
                  <td className="text-center">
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
                          <ChevronDown
                            className={cn(
                              "size-4",
                              s.locked ? "text-red-600" : "text-[#0d7bff]",
                            )}
                          />
                        </>
                      }
                    >
                      {(close) => (
                        <>
                          {s.locked ? (
                            <MenuItem
                              disabled={self}
                              onClick={() => (
                                close(),
                                show({
                                  kind: "lock",
                                  members: [s],
                                  locked: false,
                                })
                              )}
                            >
                              <LockOpen className="size-4" /> Mở khóa tài khoản
                            </MenuItem>
                          ) : (
                            <MenuItem
                              danger={!self}
                              disabled={self}
                              title={
                                self ? "Không tự khóa mình được" : undefined
                              }
                              onClick={() => (
                                close(),
                                show({
                                  kind: "lock",
                                  members: [s],
                                  locked: true,
                                })
                              )}
                            >
                              <Lock className="size-4" /> Khóa tài khoản
                            </MenuItem>
                          )}
                          <MenuItem
                            danger={!self}
                            disabled={self}
                            title={self ? "Không tự xóa mình được" : undefined}
                            onClick={() => (
                              close(),
                              show({ kind: "delete", member: s })
                            )}
                          >
                            <Trash2 className="size-4" /> Xóa tài khoản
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
      </div>

      {open?.kind === "add" && (
        <AddDialog
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(input) => run(() => api.addStaff(input))}
        />
      )}
      {open?.kind === "name" && (
        <NameDialog
          member={open.member}
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(displayName) =>
            run(() => api.updateStaff(open.member.username, { displayName }))
          }
        />
      )}
      {open?.kind === "role" && (
        <RoleDialog
          member={open.member}
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(groupId) =>
            run(() => api.updateStaff(open.member.username, { groupId }))
          }
        />
      )}
      {open?.kind === "settings" && (
        <SettingsDialog
          member={open.member}
          self={open.member.username === myUsername}
          tab={open.tab}
          busy={busy}
          failed={failed}
          onTab={(tab) => show({ ...open, tab })}
          onClose={() => show(null)}
          onHours={(loginHours) =>
            run(() => api.updateStaff(open.member.username, { loginHours }))
          }
          onPassword={(password) =>
            run(() => api.resetPassword(open.member.username, password))
          }
        />
      )}
      {open?.kind === "hours" && (
        <BulkHoursDialog
          members={open.members}
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(loginHours) =>
            run(async () => {
              for (const m of open.members)
                await api.updateStaff(m.username, { loginHours });
            })
          }
        />
      )}
      {open?.kind === "pages" && (
        <PagesDialog
          member={open.member}
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(pageAccess) => run(() => api.updateStaff(open.member.username, { pageAccess }))}
        />
      )}
      {open?.kind === "bulk-pages" && (
        <BulkPagesDialog
          members={open.members}
          adding={open.adding}
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(pages) =>
            run(async () => {
              const connected = allPages();
              const left: string[] = [];
              for (const m of open.members) {
                if (m.role === "director") continue;
                const pageAccess = open.adding
                  ? withPages(m.pageAccess, connected, pages)
                  : withoutPages(m.pageAccess, connected, pages);
                if (pageAccess) await api.updateStaff(m.username, { pageAccess });
                else left.push(m.displayName);
              }
              if (left.length > 0)
                throw new Error(`Không gỡ hết page của ${left.join(", ")}: mỗi người cần ít nhất một page.`);
            })
          }
        />
      )}
      {open?.kind === "delete" && (
        <FormDialog
          danger
          title="Xóa tài khoản"
          submit="Xóa"
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={() => run(() => api.deleteStaff(open.member.username))}
        >
          <p>
            Xóa tài khoản <b>{open.member.displayName}</b> (
            {open.member.username})? Người này bị đăng xuất và không đăng nhập
            lại được. Không hoàn tác được: muốn dùng lại phải tạo tài khoản mới.
          </p>
          <p className="text-zinc-600">
            Ghi chú và lịch sử nhãn người này đã làm vẫn giữ tên của họ.
          </p>
        </FormDialog>
      )}
      {open?.kind === "lock" && (
        <LockDialog
          members={open.members.filter(
            (m) => m.username !== myUsername || !open.locked,
          )}
          skippedSelf={
            open.locked && open.members.some((m) => m.username === myUsername)
          }
          locked={open.locked}
          busy={busy}
          failed={failed}
          onClose={() => show(null)}
          onSubmit={(members) =>
            run(async () => {
              for (const m of members)
                await api.updateStaff(m.username, { locked: open.locked });
            })
          }
        />
      )}
    </div>
  );
}

/** Without onClick: not built yet. */
function Tab({
  icon: Icon,
  active,
  onClick,
  children,
}: {
  icon: typeof Users;
  active?: boolean;
  onClick?: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      disabled={!onClick}
      onClick={onClick}
      title={onClick ? undefined : "Chưa làm"}
      className={cn(
        "flex h-[44px] items-center gap-2 border-b-2 px-4 text-[15px]",
        active
          ? "border-[#0d7bff] text-[#0d7bff]"
          : "border-transparent text-zinc-600 enabled:hover:text-zinc-900 disabled:cursor-not-allowed",
      )}
    >
      <Icon className="size-4" strokeWidth={1.75} />
      {children}
    </button>
  );
}

function IconButton({
  title,
  disabled,
  onClick,
}: {
  title: string;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      title={title}
      disabled={disabled}
      onClick={onClick}
      className="text-[#0d7bff] hover:text-[#0a68d8] disabled:cursor-not-allowed disabled:text-zinc-300"
    >
      <Pencil className="size-4" strokeWidth={1.75} />
    </button>
  );
}

/** Phân quyền page of one person: their pages, a click to change them (a director always has every page). */
