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
  Save,
  Unlink,
  Settings,
  ShieldCheck,
  Trash2,
  UserCog,
  Users,
} from "lucide-react";
import { useEffect, useState } from "react";
import {
  api,
  HttpError,
  type LoginHours,
  type PageAccess,
  type StaffMember,
} from "@/lib/api";
import { avatarColor, initials } from "@/lib/format";
import { useMe } from "@/lib/me";
import { pagesOf, withoutPages, withPages } from "@/lib/page-access";
import { allPages, pageName } from "@/lib/pages";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { Dialog } from "./Dialog";
import { FormDialog, INPUT } from "./LabelDialogs";
import { Menu, MenuItem } from "./Menu";
import { PermissionGroups } from "./PermissionGroups";
import { PermissionMatrix } from "./PermissionMatrix";
import { groupsKey, staffKey } from "./staffKeys";

type SettingsTab = "hours" | "password";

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
function PageStack({ member, onEdit }: { member: StaffMember; onEdit: () => void }) {
  const director = member.role === "director";
  const pages = pagesOf(member, allPages());
  const first = pages.slice(0, 2);
  const more = pages.length - first.length;
  const names = pages.map(pageName).join(", ");
  return (
    <button
      type="button"
      disabled={director}
      onClick={onEdit}
      aria-label={`Pages quản lý của ${member.displayName}`}
      title={
        director
          ? `Giám đốc luôn quản lý tất cả các page: ${names}`
          : member.pageAccess.all
            ? `Tất cả các page, cả page kết nối sau này: ${names}. Bấm để sửa.`
            : `${names}. Bấm để sửa.`
      }
      className="mx-auto flex items-center justify-center rounded-full enabled:hover:opacity-80 disabled:cursor-default"
    >
      {first.map((c, i) => (
        <span
          key={c}
          className={cn(
            "flex size-8 items-center justify-center rounded-full text-[11px] font-semibold text-white ring-2 ring-white",
            avatarColor(c),
            i > 0 && "-ml-2",
          )}
        >
          {initials(pageName(c))}
        </span>
      ))}
      {more > 0 && (
        <span className="-ml-2 flex size-8 items-center justify-center rounded-full bg-zinc-600 text-xs font-medium text-white ring-2 ring-white">
          +{more}
        </span>
      )}
      {pages.length === 0 && <span className="text-zinc-400">Chưa có page</span>}
    </button>
  );
}

/** Pages quản lý of one person: every page (those connected later too), or the pages ticked (at least one). */
function PagesDialog({
  member,
  onSubmit,
  ...props
}: Props & { member: StaffMember; onSubmit: (access: PageAccess) => void }) {
  const connected = allPages();
  const [all, setAll] = useState(member.pageAccess.all);
  const [picked, setPicked] = useState<string[]>(() => pagesOf(member, connected));
  const flip = (c: string) =>
    setPicked((was) => (was.includes(c) ? was.filter((x) => x !== c) : connected.filter((x) => x === c || was.includes(x))));
  return (
    <FormDialog
      {...props}
      title={`Pages quản lý của ${member.displayName}`}
      onSubmit={() => onSubmit(all ? { all: true, channels: [] } : { all: false, channels: picked })}
    >
      <div className="space-y-3">
        <label className="flex cursor-pointer items-start gap-2.5">
          <input type="radio" name="page-access" className="mt-0.5" checked={all} onChange={() => setAll(true)} />
          <span>
            Tất cả các page
            <span className="block text-zinc-500">Cả những page kết nối sau này.</span>
          </span>
        </label>
        <label className="flex cursor-pointer items-start gap-2.5">
          <input type="radio" name="page-access" className="mt-0.5" checked={!all} onChange={() => setAll(false)} />
          <span>Chỉ các page được chọn</span>
        </label>
        <fieldset disabled={all} className="ml-6 max-h-64 space-y-1 overflow-y-auto rounded border border-slate-200 p-2 disabled:opacity-50">
          {connected.map((c) => (
            <label key={c} className="flex cursor-pointer items-center gap-2.5 rounded px-2 py-1.5 hover:bg-slate-50">
              <input type="checkbox" checked={picked.includes(c)} onChange={() => flip(c)} />
              {pageName(c)}
              {pageName(c) !== c && <span className="text-xs text-zinc-500">{c}</span>}
            </label>
          ))}
        </fieldset>
        {!all && picked.length === 0 && <p className="text-amber-700">Hãy chọn ít nhất một page.</p>}
      </div>
      <p className="text-zinc-600">
        Người này chỉ xem, trả lời và xem báo cáo của các page được giao. Có hiệu lực sau vài giây, không cần đăng nhập
        lại.
      </p>
    </FormDialog>
  );
}

/** Gắn page / Gỡ page for the people ticked (directors are left as they are: they have every page). */
function BulkPagesDialog({
  members,
  adding,
  onSubmit,
  ...props
}: Props & { members: StaffMember[]; adding: boolean; onSubmit: (pages: string[]) => void }) {
  const connected = allPages();
  const [picked, setPicked] = useState<string[]>([]);
  const changed = members.filter((m) => m.role !== "director");
  return (
    <FormDialog
      {...props}
      title={adding ? "Gắn page" : "Gỡ page"}
      danger={!adding}
      submit={adding ? "Gắn" : "Gỡ"}
      onSubmit={() => picked.length > 0 && onSubmit(picked)}
    >
      <p>
        {adding ? "Gắn" : "Gỡ"} các page dưới đây {adding ? "cho" : "khỏi"} <b>{changed.length}</b> nhân viên
        {changed.length < members.length && " (giám đốc luôn có tất cả các page nên được bỏ qua)"}.
        {adding && " Người đang có tất cả các page thì vẫn giữ nguyên."}
      </p>
      <div className="max-h-64 space-y-1 overflow-y-auto rounded border border-slate-200 p-2">
        {connected.map((c) => (
          <label key={c} className="flex cursor-pointer items-center gap-2.5 rounded px-2 py-1.5 hover:bg-slate-50">
            <input
              type="checkbox"
              checked={picked.includes(c)}
              onChange={() => setPicked((was) => (was.includes(c) ? was.filter((x) => x !== c) : [...was, c]))}
            />
            {pageName(c)}
          </label>
        ))}
      </div>
    </FormDialog>
  );
}

type Props = { busy: boolean; failed: string | null; onClose: () => void };

function Field({
  title,
  hint,
  children,
}: {
  title: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <label className="block">
      <span className="mb-2 block">{title}</span>
      {children}
      {hint && <span className="mt-1 block text-xs text-zinc-500">{hint}</span>}
    </label>
  );
}

/** Active groups, and the current one even when stopped. Empty value until the groups are loaded. */
function GroupSelect({
  value,
  onChange,
}: {
  value: number | null;
  onChange: (id: number) => void;
}) {
  const groups = useQuery({
    queryKey: groupsKey,
    queryFn: api.permissionGroups,
  });
  const choices = (groups.data ?? []).filter((g) => g.active || g.id === value);
  // A new account starts in "Nhân viên trực page".
  useEffect(() => {
    if (value === null && groups.data) {
      const agent = groups.data.find((g) => g.kind === "agent");
      if (agent) onChange(agent.id);
    }
  }, [value, groups.data, onChange]);
  return (
    <select
      required
      value={value ?? ""}
      onChange={(e) => onChange(Number(e.target.value))}
      className={INPUT}
    >
      {value === null && <option value="">Đang tải...</option>}
      {choices.map((g) => (
        <option key={g.id} value={g.id}>
          {g.name}
          {g.active ? "" : " (ngừng hoạt động)"}
        </option>
      ))}
    </select>
  );
}

function PasswordFields({
  value,
  onChange,
}: {
  value: [string, string];
  onChange: (v: [string, string]) => void;
}) {
  return (
    <>
      <Field title="Mật khẩu" hint="8 đến 128 ký tự.">
        <input
          type="password"
          required
          minLength={8}
          maxLength={128}
          autoComplete="new-password"
          value={value[0]}
          onChange={(e) => onChange([e.target.value, value[1]])}
          className={INPUT}
        />
      </Field>
      <Field title="Nhập lại mật khẩu">
        <input
          type="password"
          required
          autoComplete="new-password"
          value={value[1]}
          onChange={(e) => onChange([value[0], e.target.value])}
          className={INPUT}
        />
      </Field>
    </>
  );
}

function AddDialog({
  onSubmit,
  failed,
  ...props
}: Props & {
  onSubmit: (input: {
    username: string;
    displayName: string;
    password: string;
    groupId: number;
  }) => void;
}) {
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState<[string, string]>(["", ""]);
  const [groupId, setGroupId] = useState<number | null>(null);
  const [mismatch, setMismatch] = useState(false);
  return (
    <FormDialog
      {...props}
      title="Thêm nhân viên"
      failed={mismatch ? "Hai mật khẩu chưa giống nhau." : failed}
      onSubmit={() => {
        setMismatch(password[0] !== password[1]);
        if (password[0] === password[1] && groupId !== null)
          onSubmit({ username, displayName, password: password[0], groupId });
      }}
    >
      <Field
        title="Tên đăng nhập"
        hint="3 đến 50 ký tự: chữ thường không dấu, số, dấu chấm, gạch ngang, gạch dưới."
      >
        <input
          required
          pattern="[a-z0-9._\-]{3,50}"
          autoComplete="off"
          value={username}
          onChange={(e) => setUsername(e.target.value.toLowerCase())}
          className={INPUT}
        />
      </Field>
      <Field title="Tên hiển thị">
        <input
          required
          pattern=".*\S.*"
          maxLength={100}
          value={displayName}
          onChange={(e) => setDisplayName(e.target.value)}
          className={INPUT}
        />
      </Field>
      <PasswordFields value={password} onChange={setPassword} />
      <Field title="Nhóm quyền">
        <GroupSelect value={groupId} onChange={setGroupId} />
      </Field>
    </FormDialog>
  );
}

function NameDialog({
  member,
  onSubmit,
  ...props
}: Props & { member: StaffMember; onSubmit: (name: string) => void }) {
  const [name, setName] = useState(member.displayName);
  return (
    <FormDialog
      {...props}
      title="Sửa tên nhân viên"
      onSubmit={() => onSubmit(name)}
    >
      <Field title={`Tên hiển thị của ${member.username}`}>
        <input
          required
          pattern=".*\S.*"
          maxLength={100}
          value={name}
          onChange={(e) => setName(e.target.value)}
          className={INPUT}
        />
      </Field>
    </FormDialog>
  );
}

function RoleDialog({
  member,
  onSubmit,
  ...props
}: Props & { member: StaffMember; onSubmit: (groupId: number) => void }) {
  const [groupId, setGroupId] = useState<number | null>(member.groupId);
  return (
    <FormDialog
      {...props}
      title="Phân quyền nhân viên"
      onSubmit={() => groupId !== null && onSubmit(groupId)}
    >
      <Field title={`Nhóm quyền của ${member.displayName}`}>
        <GroupSelect value={groupId} onChange={setGroupId} />
      </Field>
      <p className="text-zinc-600">
        Nhân viên làm được gì là do quyền của nhóm (tab Phân quyền). Đổi nhóm có
        hiệu lực sau vài giây, không cần đăng nhập lại.
      </p>
    </FormDialog>
  );
}

/** "07:30" */
function clock(minutes: number) {
  return `${String(Math.floor(minutes / 60)).padStart(2, "0")}:${String(minutes % 60).padStart(2, "0")}`;
}

const HOURS = Array.from({ length: 24 }, (_, i) => i);
const MINUTES = Array.from({ length: 12 }, (_, i) => i * 5);
const SELECT =
  "h-10 w-[80px] rounded border border-slate-300 bg-white px-3 outline-none focus:border-[#0d7bff]";

function TimePicker({
  value,
  onChange,
}: {
  value: number;
  onChange: (m: number) => void;
}) {
  const h = Math.floor(value / 60);
  const m = value % 60;
  return (
    <span className="flex items-center gap-3">
      <select
        aria-label="Giờ"
        value={h}
        onChange={(e) => onChange(Number(e.target.value) * 60 + m)}
        className={SELECT}
      >
        {HOURS.map((x) => (
          <option key={x} value={x}>
            {x}
          </option>
        ))}
      </select>
      :
      <select
        aria-label="Phút"
        value={m}
        onChange={(e) => onChange(h * 60 + Number(e.target.value))}
        className={SELECT}
      >
        {/* A value saved before that is not a multiple of 5 stays choosable. */}
        {(MINUTES.includes(m)
          ? MINUTES
          : [...MINUTES, m].sort((a, b) => a - b)
        ).map((x) => (
          <option key={x} value={x}>
            {x}
          </option>
        ))}
      </select>
    </span>
  );
}

/** "Cài đặt nhân viên", as on Vpage: login hours and password, each saved on its own. */
function HoursFields({
  hours,
  onChange: setHours,
}: {
  hours: LoginHours;
  onChange: (h: LoginHours) => void;
}) {
  return (
    <>
      <label className="flex items-center gap-3">
        <input
          type="checkbox"
          checked={hours.enabled}
          onChange={(e) => setHours({ ...hours, enabled: e.target.checked })}
          className="size-4"
        />
        Chỉ cho phép đăng nhập theo thời gian bên dưới
      </label>
      <div
        className={cn(
          "flex items-center gap-3",
          !hours.enabled && "opacity-60",
        )}
      >
        <TimePicker
          value={hours.from}
          onChange={(from) => setHours({ ...hours, from })}
        />
        Đến
        <TimePicker
          value={hours.to}
          onChange={(to) => setHours({ ...hours, to })}
        />
        <span title="Giờ Việt Nam. Giờ kết thúc nhỏ hơn giờ bắt đầu nghĩa là qua đêm (vd 19:00 đến 07:30 sáng hôm sau). Ngoài khung giờ này nhân viên không đăng nhập được, và đang đăng nhập cũng bị đăng xuất.">
          <CircleHelp className="size-[18px] text-[#0d7bff]" />
        </span>
      </div>
      <p className="text-red-600">
        <b>Chú ý:</b> cài đặt này không có tác dụng với quyền giám đốc.
      </p>
    </>
  );
}

/** Thao tác > Cài đặt giới hạn đăng nhập: the same hours for every staff member picked. */
function BulkHoursDialog({
  members,
  busy,
  failed,
  onClose,
  onSubmit,
}: Props & { members: StaffMember[]; onSubmit: (h: LoginHours) => void }) {
  const [hours, setHours] = useState<LoginHours>(
    members.find((m) => m.loginHours.enabled)?.loginHours ?? {
      enabled: true,
      from: 8 * 60,
      to: 17 * 60 + 30,
    },
  );
  const [problem, setProblem] = useState<string | null>(null);
  return (
    <Dialog title="Cài đặt giới hạn đăng nhập" wide onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (hours.from === hours.to)
            return setProblem("Giờ bắt đầu và giờ kết thúc phải khác nhau.");
          setProblem(null);
          onSubmit(hours);
        }}
      >
        <div className="space-y-5 px-5 py-5 text-[15px]">
          <p className="text-zinc-600">
            Áp dụng cho {members.length} nhân viên:{" "}
            {members.map((m) => m.displayName).join(", ")}
          </p>
          <HoursFields hours={hours} onChange={setHours} />
          {(problem ?? failed) && (
            <p className="text-red-600">{problem ?? failed}</p>
          )}
        </div>
        <div className="flex justify-end border-t border-slate-200 bg-slate-100 px-5 py-4">
          <button
            type="submit"
            disabled={busy}
            className="flex h-10 items-center gap-2 rounded bg-[#43a047] px-4 font-medium text-white hover:bg-[#388e3c] disabled:opacity-50"
          >
            <Save className="size-4" />
            Lưu
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function SettingsDialog({
  member,
  self,
  tab,
  busy,
  failed,
  onTab,
  onClose,
  onHours,
  onPassword,
}: Props & {
  member: StaffMember;
  self: boolean;
  tab: SettingsTab;
  onTab: (t: SettingsTab) => void;
  onHours: (h: LoginHours) => void;
  onPassword: (password: string) => void;
}) {
  const [hours, setHours] = useState<LoginHours>(member.loginHours);
  const [password, setPassword] = useState<[string, string]>(["", ""]);
  const [problem, setProblem] = useState<string | null>(null);
  const submit = () => {
    if (tab === "hours") {
      if (hours.from === hours.to)
        return setProblem("Giờ bắt đầu và giờ kết thúc phải khác nhau.");
      setProblem(null);
      onHours(hours);
    } else {
      if (password[0] !== password[1])
        return setProblem("Hai mật khẩu chưa giống nhau.");
      setProblem(null);
      onPassword(password[0]);
    }
  };
  const tabButton = (t: SettingsTab, label: string) => (
    <button
      type="button"
      onClick={() => {
        setProblem(null);
        onTab(t);
      }}
      className={cn(
        "-mb-px h-11 border-b-2 px-4 text-[15px]",
        tab === t
          ? "border-[#0d7bff] text-zinc-900"
          : "border-transparent text-zinc-600 hover:text-zinc-900",
      )}
    >
      {label}
    </button>
  );
  return (
    <Dialog title="Cài đặt nhân viên" wide onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          submit();
        }}
      >
        <div className="flex border-b border-slate-200 px-1">
          {tabButton("hours", "Thời gian đăng nhập")}
          {tabButton("password", "Mật khẩu")}
        </div>
        <div className="space-y-5 px-5 py-5 text-[15px]">
          <p className="text-zinc-600">
            {member.displayName} ({member.username})
          </p>
          {tab === "hours" ? (
            <>
              <HoursFields hours={hours} onChange={setHours} />
            </>
          ) : (
            <>
              <p>
                Đặt mật khẩu mới thì tài khoản sẽ bị đăng xuất trên mọi thiết bị
                {self && ", kể cả trình duyệt này"}.
              </p>
              <PasswordFields value={password} onChange={setPassword} />
            </>
          )}
          {(problem ?? failed) && (
            <p className="text-red-600">{problem ?? failed}</p>
          )}
        </div>
        <div className="flex justify-end border-t border-slate-200 bg-slate-100 px-5 py-4">
          <button
            type="submit"
            disabled={busy}
            className="flex h-10 items-center gap-2 rounded bg-[#43a047] px-4 font-medium text-white hover:bg-[#388e3c] disabled:opacity-50"
          >
            <Save className="size-4" />
            Lưu
          </button>
        </div>
      </form>
    </Dialog>
  );
}

function LockDialog({
  members,
  skippedSelf,
  locked,
  onSubmit,
  ...props
}: Props & {
  members: StaffMember[];
  skippedSelf: boolean;
  locked: boolean;
  onSubmit: (members: StaffMember[]) => void;
}) {
  const names = members.map((m) => m.displayName).join(", ");
  return (
    <FormDialog
      {...props}
      danger={locked}
      title={locked ? "Khóa tài khoản" : "Mở khóa tài khoản"}
      submit={locked ? "Khóa" : "Mở khóa"}
      onSubmit={() => (members.length ? onSubmit(members) : props.onClose())}
    >
      {members.length > 0 ? (
        <p>
          {locked ? "Khóa" : "Mở khóa"} <b>{names}</b>?
          {locked &&
            " Người bị khóa sẽ bị đăng xuất và không đăng nhập được cho tới khi mở khóa."}
        </p>
      ) : (
        <p>Không có tài khoản nào để {locked ? "khóa" : "mở khóa"}.</p>
      )}
      {skippedSelf && (
        <p className="text-zinc-600">
          Tài khoản của bạn được bỏ qua: không tự khóa mình được.
        </p>
      )}
    </FormDialog>
  );
}
