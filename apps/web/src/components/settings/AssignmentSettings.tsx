"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Save, ShieldCheck } from "lucide-react";
import { useEffect, useState } from "react";
import {
  api,
  type AssignMode,
  type AssignmentConfig,
  type AssignmentSettings as Settings,
  type AssignmentSetup,
  HttpError,
} from "@/lib/api";
import { usePeople } from "@/lib/assignment";
import { explain } from "@/lib/errors";
import { useMe } from "@/lib/me";
import { qk } from "@/lib/realtime";
import { tidyShifts } from "@/lib/shifts";
import { cn } from "@/lib/utils";
import { INPUT } from "./LabelDialogs";
import { Configs } from "./AssignmentConfigs";
import { NOTE, SELECT, Switch, Toggle, KindSelect, Minutes, TimeOfDay } from "./AssignmentParts";

const MODES: [AssignMode, string][] = [
  ["staff", "Chia theo nhân viên"],
  ["team", "Chia theo nhóm"],
  ["shift", "Chia theo ca"],
  ["manual", "Chia thủ công"],
];

const errorText = (e: unknown) => explain(e, "Chưa lưu được. Hãy thử lại.");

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
  // `version` is left out: after someone else's save, this one still says which version its changes start from.
  const dirty = JSON.stringify({ ...draft, version: 0 }) !== JSON.stringify({ ...saved, version: 0 });
  // Someone else saved: start from theirs, unless this one has changes. Those keep the version they started from, so
  // Lưu gets 409 instead of undoing theirs; said at once.
  const [base, setBase] = useState(saved);
  const [othersSaved, setOthersSaved] = useState(false);
  if (saved !== base) {
    setBase(saved);
    if (JSON.stringify(draft) === JSON.stringify(base)) setDraft(saved);
    else setOthersSaved(true);
  }
  // A reload or a closed tab would lose the changes: the browser asks first.
  useEffect(() => {
    if (!dirty) return;
    const warn = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener("beforeunload", warn);
    return () => removeEventListener("beforeunload", warn);
  }, [dirty]);
  const takeTheirs = async () => {
    let fresh;
    try {
      fresh = await qc.fetchQuery({ queryKey: qk.assignmentSetup, queryFn: api.assignmentSetup, staleTime: 0 });
    } catch (e) {
      setMessage({ ok: false, text: explain(e, "Chưa tải được. Hãy thử lại.") });
      return;
    }
    setBase(fresh);
    setDraft(fresh);
    setOthersSaved(false);
    setMessage(null);
  };

  const s = draft.settings;
  const set = (change: (s: Settings) => Settings) => setDraft((d) => ({ ...d, settings: change(d.settings) }));
  const setConfigs = (change: (c: AssignmentConfig[]) => AssignmentConfig[]) => setDraft((d) => ({ ...d, configs: change(d.configs) }));

  const save = async () => {
    setBusy(true);
    setMessage(null);
    try {
      const after = await api.saveAssignment({ settings: draft.settings, configs: draft.configs.map(tidyShifts), version: draft.version });
      qc.setQueryData(qk.assignmentSetup, after);
      // All of it, the pages too: without them the page would say "Có thay đổi chưa lưu" right after saving.
      setBase(after);
      setDraft(after);
      setOthersSaved(false);
      qc.invalidateQueries({ queryKey: qk.assignmentMe });
      setMessage({ ok: true, text: "Đã lưu cài đặt chia hội thoại." });
    } catch (e) {
      if (e instanceof HttpError && e.status === 409) setOthersSaved(true);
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
        {othersSaved && !message && (
          <span className="rounded bg-white px-3 py-2 text-sm text-amber-700 shadow">Người khác vừa lưu cài đặt này, thay đổi của bạn chưa lưu.</span>
        )}
        {dirty && !othersSaved && !message && <span className="rounded bg-white px-3 py-2 text-sm text-amber-700 shadow">Có thay đổi chưa lưu</span>}
        {othersSaved && (
          <button onClick={() => void takeTheirs()} className="h-11 rounded border border-slate-300 bg-white px-4 text-sm shadow hover:bg-slate-50">
            Bỏ thay đổi, tải bản mới
          </button>
        )}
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
