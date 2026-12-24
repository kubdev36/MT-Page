"use client";

import { useQuery } from "@tanstack/react-query";
import { CircleHelp, Save } from "lucide-react";
import { useEffect, useState } from "react";
import { api, type LoginHours, type StaffMember } from "@/lib/api";
import { cn } from "@/lib/utils";
import { Dialog } from "./Dialog";
import { FormDialog, INPUT } from "./LabelDialogs";
import { groupsKey } from "./staffKeys";

export type SettingsTab = "hours" | "password";

export type Props = { busy: boolean; failed: string | null; onClose: () => void };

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

export function AddDialog({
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

export function NameDialog({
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

export function RoleDialog({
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
export function clock(minutes: number) {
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
export function BulkHoursDialog({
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

export function SettingsDialog({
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

export function LockDialog({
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
