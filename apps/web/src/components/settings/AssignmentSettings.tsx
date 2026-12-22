"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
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
  Save,
  Search,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import { useMemo, useState } from "react";
import {
  api,
  type AssignMode,
  type AssignmentConfig,
  type AssignmentMember,
  type AssignmentSettings as Settings,
  type AssignmentSetup,
  type AssignmentTeam,
  HttpError,
  type Person,
  type WaitKind,
} from "@/lib/api";
import { usePeople } from "@/lib/assignment";
import { memberOf, ordered, takenPages, withMember } from "@/lib/assigning";
import { avatarColor, initials } from "@/lib/format";
import { useMe } from "@/lib/me";
import { qk } from "@/lib/realtime";
import { tidyShifts } from "@/lib/shifts";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { FormDialog, INPUT } from "./LabelDialogs";
import { Menu, MenuItem } from "./Menu";
import { ShiftList } from "./ShiftConfig";

const MODES: [AssignMode, string][] = [
  ["staff", "Chia theo nhân viên"],
  ["team", "Chia theo nhóm"],
  ["shift", "Chia theo ca"],
  ["manual", "Chia thủ công"],
];

const KINDS: [WaitKind, string][] = [
  ["unread", "Chưa đọc"],
  ["unreplied", "Chưa trả lời"],
];

const NOTE = "rounded-md border border-cyan-200 bg-cyan-50 px-3.5 py-2.5 text-[13px] leading-6 text-cyan-900";
const SELECT = "h-10 rounded border border-slate-300 bg-white px-3 outline-none focus:border-[#0d7bff]";

function errorText(e: unknown) {
  if (e instanceof HttpError && e.status !== 0 && e.status < 500) return e.message;
  return "Chưa lưu được. Hãy thử lại.";
}

/** "15:01 01/07/2025", as on Vpage. */
function stamp(iso: string | null | undefined) {
  if (!iso) return "";
  const d = new Date(iso);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(d.getHours())}:${two(d.getMinutes())} ${two(d.getDate())}/${two(d.getMonth() + 1)}/${d.getFullYear()}`;
}

export function AssignmentSettings() {
  const me = useMe();
  if (!me) return null;
  if (!me.rights.includes("settings.assignment")) {
    return (
      <div className="rounded-md bg-white p-8 text-center text-zinc-600">
        <ShieldCheck className="mx-auto mb-3 size-8 text-zinc-400" />
        Nhóm quyền của bạn không được cài đặt chia hội thoại.
      </div>
    );
  }
  return <Loaded />;
}

function Loaded() {
  const setup = useQuery({ queryKey: qk.assignmentSetup, queryFn: api.assignmentSetup, staleTime: Infinity });
  if (setup.isPending) return <p className="text-slate-500">Đang tải…</p>;
  if (setup.error || !setup.data) return <p className="text-red-600">Chưa tải được cài đặt. Hãy tải lại trang.</p>;
  return <Editor saved={setup.data} channels={setup.data.channels} />;
}

function Editor({ saved, channels }: { saved: AssignmentSetup; channels: string[] }) {
  const qc = useQueryClient();
  const people = usePeople();
  const [draft, setDraft] = useState<AssignmentSetup>(saved);
  const [tab, setTab] = useState<AssignMode>(saved.settings.mode);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);
  const dirty = JSON.stringify(draft) !== JSON.stringify(saved);
  // Someone else saved: start from theirs, unless this one has changes, to what was there before theirs.
  const [base, setBase] = useState(saved);
  if (saved !== base) {
    setBase(saved);
    if (JSON.stringify(draft) === JSON.stringify(base)) setDraft(saved);
  }

  const s = draft.settings;
  const set = (change: (s: Settings) => Settings) => setDraft((d) => ({ ...d, settings: change(d.settings) }));
  const setConfigs = (change: (c: AssignmentConfig[]) => AssignmentConfig[]) => setDraft((d) => ({ ...d, configs: change(d.configs) }));

  const save = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const after = await api.saveAssignment({ settings: draft.settings, configs: draft.configs.map(tidyShifts) });
      qc.setQueryData(qk.assignmentSetup, after);
      setDraft({ settings: after.settings, configs: after.configs });
      qc.invalidateQueries({ queryKey: qk.assignmentMe });
      setMessage({ ok: true, text: "Đã lưu cài đặt chia hội thoại." });
    } catch (e) {
      setMessage({ ok: false, text: errorText(e) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="space-y-5 pb-20">
      <div className="space-y-5 rounded-md bg-white p-5">
        <p className={NOTE}>
          Do việc cài đặt có thể tốn nhiều thời gian, bạn nên cài đặt ở bên dưới, sau đó mới bật tính năng và đổi chế độ chia để tránh gián đoạn
          trong quá trình bạn đang cài đặt.
        </p>
        <div className="flex flex-wrap items-center gap-3">
          <Switch checked={s.enabled} onChange={(enabled) => set((s) => ({ ...s, enabled }))} />
          <span>Bật tính năng chia hội thoại.</span>
          <span className="ml-3">Chọn chế độ chia</span>
          <select value={s.mode} onChange={(e) => set((s) => ({ ...s, mode: e.target.value as AssignMode }))} className={cn(SELECT, "w-56")}>
            {MODES.map(([k, label]) => (
              <option key={k} value={k}>
                {label}
              </option>
            ))}
          </select>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <Switch checked={s.hours.enabled} onChange={(enabled) => set((s) => ({ ...s, hours: { ...s.hours, enabled } }))} />
          <span>Chỉ chia hội thoại trong khung giờ.</span>
          <TimeOfDay minutes={s.hours.from} onChange={(from) => set((s) => ({ ...s, hours: { ...s.hours, from } }))} />
          <span className="mx-1">Đến</span>
          <TimeOfDay minutes={s.hours.to} onChange={(to) => set((s) => ({ ...s, hours: { ...s.hours, to } }))} />
        </div>
        <p className={NOTE}>
          Thường dùng để không chia hội thoại vào ban đêm, khi sang ngày mới, bạn có thể vào mục Hội thoại để lọc các hội thoại chưa được chia
          (Tìm theo nhân viên được phân công → Chưa được chia) để chia lại.
        </p>
        <p className="text-xs text-slate-500">
          Các tùy chọn về Livestream, bot của ứng dụng khác, lời mời kết bạn và bình luận bài viết chỉ có ở Facebook nên chưa có ở đây: các page
          hiện tại là Zalo OA.
        </p>
      </div>

      <div className={NOTE}>
        Với từng chế độ chia, bạn có thể tạo nhiều cấu hình để gộp các page sử dụng chung các cấu hình này. VD:
        <br />- Bạn có 10 page, 5 page thời trang, 5 page mỹ phẩm, bạn có thể tạo 2 cấu hình: thời trang và mỹ phẩm, thêm các page tương ứng vào
        trong 2 cấu hình này.
        <br />- Một page chỉ được nằm trong 1 cấu hình.
        <br />- Một nhân viên có thể nằm trong nhiều cấu hình, VD nhân viên A ở cấu hình thời trang có tỉ lệ 1, ở cấu hình mỹ phẩm tỉ lệ 2.
      </div>

      <div className="rounded-md bg-white p-5">
        <div className="mb-4 flex border-b border-slate-200">
          {MODES.map(([k, label]) => (
            <button
              key={k}
              onClick={() => setTab(k)}
              className={cn("-mb-px border-b-2 px-4 py-2.5", tab === k ? "border-[#0d7bff] font-medium text-zinc-900" : "border-transparent text-slate-500 hover:text-zinc-800")}
            >
              {label}
              {s.mode === k && <span className="ml-1.5 rounded bg-emerald-100 px-1.5 text-[11px] font-medium text-emerald-700">đang dùng</span>}
            </button>
          ))}
        </div>
        {tab === "staff" && <StaffOptions s={s} set={set} />}
        {tab === "team" && <TeamOptions s={s} set={set} />}
        {tab === "shift" && <ShiftOptions s={s} set={set} />}
        {tab === "manual" && <ManualOptions s={s} set={set} />}
        <Configs key={tab} mode={tab} configs={draft.configs} setConfigs={setConfigs} channels={channels} people={people.list} />
      </div>

      <div className="fixed right-8 bottom-6 z-20 flex items-center gap-3">
        {message && (
          <span className={cn("rounded bg-white px-3 py-2 text-sm shadow", message.ok ? "text-emerald-700" : "text-red-600")}>{message.text}</span>
        )}
        {dirty && !message && <span className="rounded bg-white px-3 py-2 text-sm text-amber-700 shadow">Có thay đổi chưa lưu</span>}
        <button
          onClick={save}
          disabled={busy || !dirty}
          className="flex h-11 items-center gap-2 rounded bg-[#0d7bff] px-5 font-medium text-white shadow-lg hover:bg-[#0a68d8] disabled:opacity-50"
        >
          <Save className="size-4" />
          {busy ? "Đang lưu…" : "Lưu"}
        </button>
      </div>
    </div>
  );
}

// ---------------------------------------------------------------------------------------------------------
// The options of each mode

type SetSettings = (change: (s: Settings) => Settings) => void;

function Row({ children, className }: { children: React.ReactNode; className?: string }) {
  return <div className={cn("flex flex-wrap items-center gap-3", className)}>{children}</div>;
}

function StaffOptions({ s, set }: { s: Settings; set: SetSettings }) {
  const st = s.staff;
  const put = (change: Partial<Settings["staff"]>) => set((s) => ({ ...s, staff: { ...s.staff, ...change } }));
  return (
    <>
      <p className="mb-3">Hệ thống chỉ chia hội thoại cho nhân viên online, các nhân viên chỉ được xem hội thoại do nhân viên đó phụ trách</p>
      <div className="mb-5 space-y-4 rounded-md border border-slate-200 p-4">
        <Row>
          <Switch checked={st.limitEnabled} onChange={(limitEnabled) => put({ limitEnabled })} />
          <span className="font-medium">Không chia hội thoại cho nhân viên có số hội thoại</span>
          <KindSelect value={st.limitKind} onChange={(limitKind) => put({ limitKind })} />
          <span className="font-medium">vượt quá</span>
          <input
            type="number"
            min={1}
            max={100000}
            value={st.limit}
            onChange={(e) => put({ limit: Number(e.target.value) })}
            className={cn(INPUT, "w-24 text-center")}
          />
          <span className="basis-full pl-12 text-slate-600">Hội thoại chưa trả lời là hội thoại có tin nhắn cuối cùng là của khách hàng</span>
        </Row>
        <div>
          <Row>
            <Switch checked={st.onlineOnly} onChange={(onlineOnly) => put({ onlineOnly })} />
            <span className="font-medium">Chỉ chia hội thoại cho nhân viên đang online</span>
          </Row>
          <div className="mt-1 flex items-start gap-4 pl-12">
            <p className="flex-1 text-slate-500">
              Không chia hội thoại cho nhân viên vắng mặt sau:
              <br />
              Khi nhân viên không có thao tác trên màn hình hội thoại (gõ bàn phím, dùng chuột…), hệ thống sẽ chuyển trạng thái nhân viên sang
              vắng mặt và ngừng chia hội thoại cho nhân viên. Bật tính năng này thì các nhân viên tích cực trả lời hơn, sẽ được ưu tiên chia nhiều
              hội thoại hơn.
            </p>
            <Minutes value={st.awayMinutes} onChange={(awayMinutes) => put({ awayMinutes })} />
          </div>
        </div>
        <div>
          <Row>
            <Switch checked={st.transferEnabled} onChange={(transferEnabled) => put({ transferEnabled })} />
            <span className="font-medium">Chuyển hội thoại cho nhân viên khác nếu hội thoại</span>
            <KindSelect value={st.transferKind} onChange={(transferKind) => put({ transferKind })} />
            <span className="font-medium">Sau</span>
            <span className="ml-auto">
              <Minutes value={st.transferMinutes} onChange={(transferMinutes) => put({ transferMinutes })} />
            </span>
          </Row>
          <p className="mt-1 pl-12 text-slate-500">Sau khoảng thời gian đã chọn, nếu hội thoại chưa được xử lý, hệ thống sẽ chuyển cho nhân viên khác.</p>
        </div>
        <Toggle checked={st.fallbackAll} onChange={(fallbackAll) => put({ fallbackAll })}>
          Chia hội thoại theo tỉ lệ cho tất cả nhân viên khi không có nhân viên nào online.
        </Toggle>
        <Toggle checked={st.outsidersSeeAll} onChange={(outsidersSeeAll) => put({ outsidersSeeAll })}>
          Cho phép nhân viên không nằm trong danh sách xem được tất cả các hội thoại.
        </Toggle>
        <Toggle checked={st.unconfiguredVisible} onChange={(unconfiguredVisible) => put({ unconfiguredVisible })}>
          Cho phép nhân viên xem hội thoại của các page không nằm trong cấu hình nào.
        </Toggle>
        <div>
          <Toggle checked={st.selfStatus} onChange={(selfStatus) => put({ selfStatus })}>
            Cho phép nhân viên tự chọn trạng thái Nhận hội thoại/ngừng nhận hội thoại.
          </Toggle>
          <ul className="mt-2 list-disc space-y-1 pl-12 text-slate-600">
            <li>
              Nhân viên vào ca, bấm &quot;Bắt đầu nhận hội thoại&quot; thì mới bắt đầu chia hội thoại mới. Nhân viên sắp về có thể bấm ngừng nhận hội
              thoại để chỉ trả lời nốt hội thoại đã được chia. Hội thoại mới sẽ chia cho nhân viên ca sau.
            </li>
            <li>Bật tính năng này thì các nhân viên hay đi làm sớm hơn, về muộn hơn sẽ được ưu tiên chia nhiều hội thoại hơn.</li>
          </ul>
        </div>
      </div>
    </>
  );
}

function ShiftOptions({ s, set }: { s: Settings; set: SetSettings }) {
  const sh = s.shift;
  const put = (change: Partial<Settings["shift"]>) => set((s) => ({ ...s, shift: { ...s.shift, ...change } }));
  return (
    <>
      <p className="mb-3">
        Hệ thống chỉ chia hội thoại cho nhân viên đang trong ca làm việc, các nhân viên chỉ được xem hội thoại do nhân viên đó phụ trách
      </p>
      <div className="mb-5 space-y-4 rounded-md border border-slate-200 p-4">
        <div>
          <Row>
            <Switch checked={sh.onlineOnly} onChange={(onlineOnly) => put({ onlineOnly })} />
            <span className="font-medium">Chỉ chia hội thoại cho nhân viên đang online</span>
          </Row>
          <div className="mt-1 flex items-start gap-4 pl-12">
            <p className="flex-1 text-slate-500">
              Không chia hội thoại cho nhân viên vắng mặt sau:
              <br />
              Khi nhân viên trong ca không có thao tác trên màn hình hội thoại, hệ thống sẽ chuyển trạng thái nhân viên sang vắng mặt và ngừng chia
              hội thoại cho nhân viên.
            </p>
            <Minutes value={sh.awayMinutes} onChange={(awayMinutes) => put({ awayMinutes })} />
          </div>
        </div>
        <div>
          <Row>
            <Switch checked={sh.transferEnabled} onChange={(transferEnabled) => put({ transferEnabled })} />
            <span className="font-medium">Chuyển hội thoại cho nhân viên khác nếu hội thoại</span>
            <KindSelect value={sh.transferKind} onChange={(transferKind) => put({ transferKind })} />
            <span className="font-medium">Sau</span>
            <span className="ml-auto">
              <Minutes value={sh.transferMinutes} onChange={(transferMinutes) => put({ transferMinutes })} />
            </span>
          </Row>
          <p className="mt-1 pl-12 text-slate-500">
            Hết ca, hội thoại vẫn ở lại với nhân viên đang phụ trách. Bật tùy chọn này thì sau khoảng thời gian đã chọn, hội thoại chưa được xử lý sẽ
            được chuyển cho nhân viên khác đang trong ca.
          </p>
        </div>
        <Toggle checked={sh.outsidersSeeAll} onChange={(outsidersSeeAll) => put({ outsidersSeeAll })}>
          Cho phép nhân viên ngoài danh sách xem tất cả hội thoại.
        </Toggle>
        <Toggle checked={sh.unconfiguredVisible} onChange={(unconfiguredVisible) => put({ unconfiguredVisible })}>
          Cho phép nhân viên xem hội thoại của các page không nằm trong cấu hình nào.
        </Toggle>
        <Toggle checked={sh.selfStatus} onChange={(selfStatus) => put({ selfStatus })}>
          Cho phép nhân viên tự chọn trạng thái Nhận hội thoại/ngừng nhận hội thoại.
        </Toggle>
      </div>
    </>
  );
}

function TeamOptions({ s, set }: { s: Settings; set: SetSettings }) {
  const put = (change: Partial<Settings["team"]>) => set((s) => ({ ...s, team: { ...s.team, ...change } }));
  return (
    <>
      <p className="mb-3">Hội thoại sẽ được chia về nhóm, các nhân viên trong nhóm đều xem chung hội thoại</p>
      <div className="mb-5 space-y-4 rounded-md border border-slate-200 p-4">
        <Toggle checked={s.team.outsidersSeeAll} onChange={(outsidersSeeAll) => put({ outsidersSeeAll })}>
          Cho phép nhân viên không nằm trong danh sách xem được tất cả hội thoại.
        </Toggle>
        <Toggle checked={s.team.unconfiguredVisible} onChange={(unconfiguredVisible) => put({ unconfiguredVisible })}>
          Cho phép nhân viên xem hội thoại của các page không nằm trong cấu hình nào.
        </Toggle>
      </div>
    </>
  );
}

function ManualOptions({ s, set }: { s: Settings; set: SetSettings }) {
  const put = (change: Partial<Settings["manual"]>) => set((s) => ({ ...s, manual: { ...s.manual, ...change } }));
  return (
    <>
      <p className="mb-3">
        Hệ thống sẽ không tự động chia hội thoại, người quản lý cần chỉ định nhân viên xử lý cho từng hội thoại.
        <br />
        Cài đặt dưới đây sẽ chọn nhân viên trở thành vai trò quản lý, được phép xem tất cả hội thoại và chỉ định nhân viên xử lý.
      </p>
      <div className="mb-5 flex items-center gap-4 rounded-md border border-slate-200 p-4">
        <Switch checked={s.manual.returnEnabled} onChange={(returnEnabled) => put({ returnEnabled })} />
        <div className="flex-1">
          <div className="font-medium">Tự động chuyển hội thoại về danh sách chờ Chia nếu nhân viên không trả lời sau</div>
          <div className="text-slate-500">Hệ thống sẽ chuyển về danh sách chờ chia để quản lý có thể chia lại cho nhân viên khác.</div>
        </div>
        <Minutes value={s.manual.returnMinutes} onChange={(returnMinutes) => put({ returnMinutes })} />
      </div>
    </>
  );
}

// ---------------------------------------------------------------------------------------------------------
// Configurations

type ConfigProps = {
  mode: AssignMode;
  configs: AssignmentConfig[];
  setConfigs: (change: (c: AssignmentConfig[]) => AssignmentConfig[]) => void;
  channels: string[];
  people: Person[];
};

function Configs({ mode, configs, setConfigs, channels, people }: ConfigProps) {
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
              .filter((p) => fold(`${p.displayName} ${p.username}`).includes(needle))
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

function StaffConfig({ config, people, onChange }: { config: AssignmentConfig; people: Person[]; onChange: (f: (c: AssignmentConfig) => AssignmentConfig) => void }) {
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
      fold(`${p.displayName} ${p.username}`).includes(needle) &&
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
          .filter((p) => fold(`${p.displayName} ${p.username}`).includes(needle))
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

function TeamConfig({ config, people, onChange }: { config: AssignmentConfig; people: Person[]; onChange: (f: (c: AssignmentConfig) => AssignmentConfig) => void }) {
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
                .filter((p) => fold(`${p.displayName} ${p.username}`).includes(needle))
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

function ManualConfig({ config, people, onChange }: { config: AssignmentConfig; people: Person[]; onChange: (f: (c: AssignmentConfig) => AssignmentConfig) => void }) {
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
            .filter((p) => fold(`${p.displayName} ${p.username}`).includes(needle))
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

// ---------------------------------------------------------------------------------------------------------
// Small parts

export function PersonCell({ p }: { p: Person }) {
  return (
    <span className="flex min-w-0 items-center gap-3">
      <span className={cn("relative flex size-9 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white", avatarColor(p.username))}>
        {initials(p.displayName)}
        <span className={cn("absolute right-0 bottom-0 size-2.5 rounded-full border-2 border-white", p.online ? "bg-emerald-500" : "bg-slate-300")} />
      </span>
      <span className="min-w-0">
        <span className="block truncate">
          {p.displayName} - {p.username}
        </span>
        <span className="text-xs text-slate-500">
          {p.groupName}
          {p.locked && <span className="ml-1.5 text-red-500">· tài khoản đã khóa</span>}
        </span>
      </span>
    </span>
  );
}

export function Switch({ checked, onChange, disabled }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cn(
        "inline-flex h-5 w-9 shrink-0 items-center rounded-full border p-0.5 transition-colors disabled:opacity-50",
        checked ? "border-[#0d7bff] bg-[#0d7bff]" : "border-slate-300 bg-slate-100",
      )}
    >
      <span className={cn("size-3.5 rounded-full shadow transition-transform", checked ? "translate-x-4 bg-white" : "bg-slate-500")} />
    </button>
  );
}

function Toggle({ checked, onChange, children }: { checked: boolean; onChange: (v: boolean) => void; children: React.ReactNode }) {
  return (
    <div className="flex items-center gap-3">
      <Switch checked={checked} onChange={onChange} />
      <span>{children}</span>
    </div>
  );
}

function KindSelect({ value, onChange }: { value: WaitKind; onChange: (v: WaitKind) => void }) {
  return (
    <select value={value} onChange={(e) => onChange(e.target.value as WaitKind)} className={cn(SELECT, "w-56")}>
      {KINDS.map(([k, label]) => (
        <option key={k} value={k}>
          {label}
        </option>
      ))}
    </select>
  );
}

/** A number of minutes, shown in phút or giờ. */
function Minutes({ value, onChange }: { value: number; onChange: (minutes: number) => void }) {
  const [unit, setUnit] = useState(value >= 60 && value % 60 === 0 ? 60 : 1);
  return (
    <span className="flex shrink-0 gap-2">
      <input
        type="number"
        min={1}
        value={value / unit}
        onChange={(e) => onChange(Math.max(1, Math.round(Number(e.target.value) * unit)))}
        className={cn(INPUT, "w-20 text-center")}
      />
      <select
        value={unit}
        onChange={(e) => {
          const next = Number(e.target.value);
          onChange(Math.max(1, Math.round((value / unit) * next)));
          setUnit(next);
        }}
        className={cn(SELECT, "w-56")}
      >
        <option value={1}>phút</option>
        <option value={60}>giờ</option>
      </select>
    </span>
  );
}

/** "7 : 0", hours and 5-minute steps, as on Vpage. */
export function TimeOfDay({ minutes, onChange }: { minutes: number; onChange: (m: number) => void }) {
  const h = Math.floor(minutes / 60);
  const m = minutes % 60;
  return (
    <span className="flex items-center gap-1">
      <select value={h} onChange={(e) => onChange(Number(e.target.value) * 60 + m)} className={cn(SELECT, "w-16")}>
        {Array.from({ length: 24 }, (_, i) => (
          <option key={i} value={i}>
            {i}
          </option>
        ))}
      </select>
      :
      <select value={m} onChange={(e) => onChange(h * 60 + Number(e.target.value))} className={cn(SELECT, "w-16")}>
        {Array.from({ length: 12 }, (_, i) => i * 5)
          .concat(m % 5 ? [m] : [])
          .map((i) => (
            <option key={i} value={i}>
              {i}
            </option>
          ))}
      </select>
    </span>
  );
}

