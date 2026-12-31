import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, ChevronDown, Clock3, Loader2, Pencil, Plus, Repeat2, Save, Search, SquareArrowOutUpRight, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Dialog } from "@/components/settings/Dialog";
import { Menu } from "@/components/settings/Menu";
import { api, type AppointmentDto, type AppointmentTab, type ConversationDto } from "@/lib/api";
import { explain } from "@/lib/errors";
import {
  type Form,
  formOf,
  inMinutes,
  MAX_CONTENT,
  newForm,
  QUICK,
  REPEATS,
  repeatText,
  type Shown,
  shownStatus,
  STATUS_TEXT,
  TABS,
  timeDate,
  toInput,
} from "@/lib/appointments";
import { usePeople } from "@/lib/assignment";
import { useMe } from "@/lib/me";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { AppointmentIcon } from "./AppointmentIcon";
import { Avatar } from "./Avatar";
import { DateTimePicker } from "./DateTimePicker";

/** The ⏰ marks of the conversation list are asked for again this often: others' appointments send no event here. */
const MARKS_EVERY_MS = 60_000;

/** The ⏰ of each conversation with an appointment not finished, by conversation id. */
export function useAppointmentMarks() {
  const { data } = useQuery({ queryKey: qk.openAppointments, queryFn: api.openAppointments, refetchInterval: MARKS_EVERY_MS });
  return useMemo(() => new Map((data ?? []).map((m) => [m.conversationId, m])), [data]);
}

/** The notices are asked for again this often, besides the worker's event when one is due. */
const DUE_EVERY_MS = 60_000;

const customer = (c: ConversationDto) => c.customerName ?? c.externalCustomerId;

/** Redrawn every `everyMs`: "Quá hạn" comes with the time. */
function useNow(everyMs: number) {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(timer);
  }, [everyMs]);
  return now;
}

const errorText = (e: unknown) => explain(e, "Không lưu được, thử lại sau.");

/**
 * "Thêm lịch hẹn" / "Sửa lịch hẹn", as in Vpage: Nội dung, Thời gian (with 15 phút nữa, 30 phút nữa, 1 tiếng nữa),
 * Người nhận thông báo, and Lặp lại (Hàng ngày / Hàng tuần / Hàng tháng, until a day). `conversation`: where a new
 * one goes; `editing`: the one to change.
 */
export function AppointmentDialog({
  conversation,
  editing,
  onClose,
}: {
  conversation?: ConversationDto;
  editing?: AppointmentDto;
  onClose: () => void;
}) {
  const qc = useQueryClient();
  const me = useMe();
  const [form, setForm] = useState<Form>(() => (editing ? formOf(editing) : newForm(new Date(), me?.id)));
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  // The quick button that set the time ("15 phút nữa"…), shown chosen until the time is set another way.
  const [quick, setQuick] = useState<number | null>(null);
  const edit = (change: Partial<Form>) => {
    setError(null);
    setForm((f) => ({ ...f, ...change }));
  };

  const save = async () => {
    const input = toInput(form, new Date(), editing?.remindAt);
    if (typeof input === "string") return setError(input);
    setSaving(true);
    try {
      if (editing) await api.updateAppointment(editing.id, input);
      else if (conversation) await api.createAppointment(conversation.id, input);
      await qc.invalidateQueries({ queryKey: qk.appointments });
      onClose();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setSaving(false);
    }
  };

  const field = "w-full rounded-md border border-slate-300 px-3 py-2 outline-none focus:border-[#1677ff]";
  return (
    <Dialog title={editing ? "Sửa lịch hẹn" : "Thêm lịch hẹn"} blue width="w-[640px]" onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
        className="space-y-3 px-5 py-4"
      >
        {conversation && (
          <div className="flex items-center gap-3">
            <Avatar id={conversation.externalCustomerId} size={36} />
            <span className="font-medium text-zinc-900">{customer(conversation)}</span>
          </div>
        )}
        <textarea
          value={form.content}
          onChange={(e) => edit({ content: e.target.value })}
          maxLength={MAX_CONTENT}
          rows={3}
          aria-label="Nội dung"
          placeholder="Nhập nội dung lịch hẹn"
          className={cn(field, "resize-y")}
        />
        <div className="grid grid-cols-3 gap-3">
          {QUICK.map(([minutes, label]) => (
            <button
              key={minutes}
              type="button"
              aria-pressed={quick === minutes}
              onClick={() => {
                edit({ time: inMinutes(new Date(), minutes) });
                setQuick(minutes);
              }}
              className={cn(
                "rounded-full border py-2 transition-colors",
                quick === minutes
                  ? "border-[#1590e6] bg-[#e6f4ff] font-medium text-[#1590e6]"
                  : "border-transparent bg-slate-100 hover:bg-slate-200",
              )}
            >
              {label}
            </button>
          ))}
        </div>
        <div className="grid grid-cols-2 gap-3">
          <DateTimePicker
            label="Thời gian"
            withTime
            value={form.time}
            onChange={(time) => {
              edit({ time });
              setQuick(null);
            }}
          />
          <RecipientPicker chosen={form.recipientIds} onChange={(recipientIds) => edit({ recipientIds })} />
        </div>
        <label className="flex w-fit cursor-pointer items-center gap-2.5">
          <input
            type="checkbox"
            role="switch"
            checked={form.repeating}
            onChange={(e) => edit({ repeating: e.target.checked })}
            className="peer sr-only"
          />
          <span
            aria-hidden
            className="relative h-5 w-11 rounded-full bg-slate-400 transition-colors peer-checked:bg-[#1590e6] peer-focus-visible:ring-2 peer-focus-visible:ring-[#1590e6]/40 after:absolute after:top-0.5 after:left-0.5 after:size-4 after:rounded-full after:bg-white after:transition-transform peer-checked:after:translate-x-6"
          />
          Lặp lại
        </label>
        {form.repeating && (
          <div className="grid grid-cols-2 gap-3">
            <label className="space-y-1">
              <span className="text-slate-600">Tần suất</span>
              <select value={form.repeat} onChange={(e) => edit({ repeat: e.target.value as Form["repeat"] })} className={cn(field, "h-10 py-0")}>
                {REPEATS.map(([value, label]) => (
                  <option key={value} value={value}>
                    {label}
                  </option>
                ))}
              </select>
            </label>
            <div className="space-y-1">
              <span className="text-slate-600">Thời gian kết thúc</span>
              <DateTimePicker label="Thời gian kết thúc" placeholder="Không kết thúc" value={form.until} onChange={(until) => edit({ until })} />
            </div>
          </div>
        )}
        {error && (
          <p role="alert" className="rounded bg-red-50 px-3 py-2 text-red-600">
            {error}
          </p>
        )}
        <div className="flex justify-end pt-2">
          <button
            type="submit"
            disabled={saving}
            className="flex items-center gap-2 rounded bg-[#1590e6] px-4 py-2 text-white hover:bg-[#0f7dcc] disabled:opacity-60"
          >
            {saving ? <Loader2 className="size-4 animate-spin" /> : <Save className="size-4" />}
            {editing ? "Lưu thay đổi" : "Tạo nhắc hẹn"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}

/** Staff accounts, with a search; locked ones cannot be chosen. */
function RecipientPicker({ chosen, onChange }: { chosen: number[]; onChange: (ids: number[]) => void }) {
  const people = usePeople();
  const [q, setQ] = useState("");
  const needle = fold(q.trim());
  const found = people.list.filter((p) => !p.locked && fold(`${p.displayName} ${p.username ?? ""}`).includes(needle));
  const flip = (id: number) => onChange(chosen.includes(id) ? chosen.filter((x) => x !== id) : [...chosen, id]);
  const names = chosen.map((id) => people.byId.get(id)?.displayName ?? `Nhân viên #${id}`);
  return (
    <Menu
      block
      title="Chọn người nhận thông báo"
      className="flex h-10 w-full items-center gap-2 rounded-md border border-slate-300 bg-white px-3 text-left hover:border-slate-400"
      panelClassName="w-80"
      button={
        <>
          <span className="flex-1 truncate">{names.length === 0 ? "Người nhận thông báo" : names.join(", ")}</span>
          <ChevronDown className="size-4 fill-zinc-600 text-zinc-600" />
        </>
      }
    >
      {() => (
        <>
          <label className="mx-2 mb-1 flex h-9 items-center rounded-md border border-slate-300 px-2 focus-within:border-[#1677ff]">
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm nhân viên" className="w-full outline-none" />
            <Search className="size-4 text-slate-400" />
          </label>
          <div className="max-h-64 overflow-y-auto">
            {found.map((p) => (
              <label key={p.id} className="flex cursor-pointer items-center gap-2 px-3 py-1.5 hover:bg-slate-50">
                <input
                  type="checkbox"
                  aria-label={p.displayName}
                  checked={chosen.includes(p.id)}
                  onChange={() => flip(p.id)}
                  className="size-4 accent-[#1677ff]"
                />
                <span className="min-w-0">
                  <span className="block truncate">{p.displayName}</span>
                  {p.groupName && <span className="block truncate text-xs text-slate-500">{p.groupName}</span>}
                </span>
              </label>
            ))}
            {found.length === 0 && <p className="px-3 py-2 text-slate-500">Không có nhân viên nào.</p>}
          </div>
        </>
      )}
    </Menu>
  );
}

/** The card of each state, as in Vpage: plain, green when done, orange when overdue, struck through when cancelled. */
const CARD: Record<Shown, string> = {
  pending: "border-slate-200 bg-white text-zinc-900",
  done: "border-green-600 bg-green-50 text-green-700",
  overdue: "border-orange-400 bg-orange-50 text-orange-600",
  cancelled: "border-slate-200 bg-slate-50 text-slate-500 line-through",
};

/**
 * One appointment as a card: the round mark (a click finishes one not finished), "Tên khách - SĐT" and the time, the
 * content; "Sửa", "Hủy lịch hẹn" and "Mở hội thoại" on the right.
 */
function AppointmentItem({
  a,
  now,
  onOpen,
  onEdit,
}: {
  a: AppointmentDto;
  now: number;
  /** Opens its conversation. */
  onOpen?: (c: ConversationDto) => void;
  onEdit: (a: AppointmentDto) => void;
}) {
  const qc = useQueryClient();
  const people = usePeople();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const shown = shownStatus(a, now);
  const conv = a.conversation;
  const finish = async (how: "done" | "cancel") => {
    setBusy(true);
    setError(null);
    try {
      await api.finishAppointment(a.id, how);
      await qc.invalidateQueries({ queryKey: qk.appointments });
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const recipients = a.recipientIds.map((id) => people.byId.get(id)?.displayName ?? `Nhân viên #${id}`).join(", ");
  const repeat = repeatText(a);
  const details = [
    STATUS_TEXT[shown],
    repeat,
    `Nhận thông báo: ${recipients || "—"}`,
    a.createdByName && `Tạo bởi ${a.createdByName}`,
    a.finishedByName && a.finishedAt && `${a.status === "done" ? "Hoàn thành" : "Hủy"} bởi ${a.finishedByName} lúc ${timeDate(a.finishedAt)}`,
  ]
    .filter(Boolean)
    .join("\n");
  const open = a.status === "pending";
  const side = "flex size-7 items-center justify-center rounded text-[#1677ff] hover:bg-black/5 disabled:opacity-50";
  return (
    <li data-appointment={a.id} data-status={shown} title={details} className={cn("group flex gap-3 rounded-md border px-3 py-2.5", CARD[shown])}>
      <span className="mt-0.5 shrink-0">
        {shown === "done" ? (
          <span className="flex size-5 items-center justify-center rounded-full bg-green-600 text-white">
            <Check className="size-3.5" strokeWidth={3} />
          </span>
        ) : shown === "cancelled" ? (
          <span className="block size-5" />
        ) : (
          <button
            type="button"
            title="Hoàn thành"
            aria-label="Hoàn thành"
            disabled={busy}
            onClick={() => void finish("done")}
            className={cn(
              "flex size-5 items-center justify-center rounded-full",
              shown === "overdue" ? "bg-orange-500 text-white hover:bg-green-600" : "bg-slate-200 text-slate-500 hover:bg-green-600 hover:text-white",
            )}
          >
            {shown === "overdue" ? <Clock3 className="size-3.5" strokeWidth={2.5} /> : <Check className="size-3.5" strokeWidth={3} />}
          </button>
        )}
      </span>
      <div className="min-w-0 flex-1 space-y-1">
        <p className="flex flex-wrap items-baseline gap-x-6">
          <span className="font-semibold">
            {conv ? customer(conv) : "Hội thoại khác"}
            {conv?.customerPhone && <span className="font-normal"> - {conv.customerPhone}</span>}
          </span>
          <span className="tabular-nums">{timeDate(a.remindAt)}</span>
          {repeat && <Repeat2 aria-label={repeat} className="size-3.5 self-center" />}
        </p>
        <p className="break-words whitespace-pre-wrap">{a.content}</p>
        {error && (
          <p role="alert" className="text-xs text-red-600 no-underline">
            {error}
          </p>
        )}
      </div>
      <div className="flex shrink-0 items-start gap-0.5">
        {open && (
          <span className="flex gap-0.5 opacity-0 group-focus-within:opacity-100 group-hover:opacity-100">
            <button type="button" title="Sửa" aria-label="Sửa" disabled={busy} onClick={() => onEdit(a)} className={side}>
              <Pencil className="size-4" />
            </button>
            <button type="button" title="Hủy lịch hẹn" aria-label="Hủy lịch hẹn" disabled={busy} onClick={() => void finish("cancel")} className={cn(side, "text-red-600")}>
              <X className="size-4" />
            </button>
          </span>
        )}
        {onOpen && conv && (
          <button type="button" title="Mở hội thoại" aria-label="Mở hội thoại" onClick={() => onOpen(conv)} className={side}>
            <SquareArrowOutUpRight className="size-4" />
          </button>
        )}
      </div>
    </li>
  );
}

/**
 * "Danh sách lịch hẹn" from the side bar or the notice: the person's own (made by them, or they are told), in Vpage's
 * five tabs. "+" adds one to the open conversation.
 */
export function AppointmentsDialog({
  tab: firstTab = "all",
  conversation,
  onOpen,
  onClose,
}: {
  /** The tab it opens on. */
  tab?: AppointmentTab;
  /** The conversation open in the inbox, for "+". */
  conversation?: ConversationDto | null;
  onOpen: (c: ConversationDto) => void;
  onClose: () => void;
}) {
  const now = useNow(30_000);
  const [tab, setTab] = useState<AppointmentTab>(firstTab);
  const [editing, setEditing] = useState<AppointmentDto | null>(null);
  const [adding, setAdding] = useState(false);
  const { data, isLoading, error } = useQuery({
    queryKey: qk.myAppointments(tab),
    queryFn: () => api.myAppointments(tab),
    refetchInterval: 60_000,
  });
  const canAdd = conversation != null && conversation.id > 0;
  return (
    <Dialog title="Danh sách lịch hẹn" blue width="w-[780px]" onClose={onClose}>
      <div className="flex items-center border-b border-slate-200 px-2">
        <div role="tablist" className="flex">
          {TABS.map(([key, label]) => (
            <button
              key={key}
              role="tab"
              aria-selected={tab === key}
              title={data ? `${data.counts[key]} lịch hẹn` : undefined}
              onClick={() => setTab(key)}
              className={cn(
                "-mb-px border-b-2 px-2.5 py-2.5 text-[15px]",
                tab === key ? "border-[#1677ff] text-zinc-900" : "border-transparent text-zinc-700 hover:text-zinc-900",
              )}
            >
              {label}
            </button>
          ))}
        </div>
        <span className="flex-1" />
        <button
          type="button"
          title={canAdd ? "Thêm lịch hẹn cho khách đang mở" : "Mở một hội thoại để thêm lịch hẹn"}
          aria-label="Thêm lịch hẹn"
          disabled={!canAdd}
          onClick={() => setAdding(true)}
          className="p-1.5 text-green-600 hover:text-green-700 disabled:text-slate-300"
        >
          <Plus className="size-5" />
        </button>
      </div>
      <div className="min-h-40 bg-slate-100 p-3">
        {isLoading ? (
          <p className="flex items-center justify-center gap-2 p-8 text-slate-500">
            <Loader2 className="size-4 animate-spin" /> Đang tải
          </p>
        ) : error ? (
          <p role="alert" className="p-6 text-center text-red-600">
            {errorText(error)}
          </p>
        ) : data && data.items.length > 0 ? (
          <ul className="space-y-2 text-[15px]">
            {data.items.map((a) => (
              <AppointmentItem
                key={a.id}
                a={a}
                now={now}
                onEdit={setEditing}
                onOpen={(c) => {
                  onOpen(c);
                  onClose();
                }}
              />
            ))}
          </ul>
        ) : (
          <p className="p-8 text-center text-slate-500">Không có lịch hẹn nào.</p>
        )}
      </div>
      {editing && <AppointmentDialog editing={editing} onClose={() => setEditing(null)} />}
      {adding && conversation && <AppointmentDialog conversation={conversation} onClose={() => setAdding(false)} />}
    </Dialog>
  );
}

/**
 * At the top of the conversation list, as in Vpage: "Lịch nhắc hẹn – Bạn có N lịch nhắc hẹn", counting the
 * appointments not finished, due or not, that the person is told of. A click opens "Danh sách lịch hẹn".
 */
export function DueNotices({ onShow }: { onShow: () => void }) {
  const { data: count = 0 } = useQuery({ queryKey: qk.waitingAppointments, queryFn: api.waitingAppointments, refetchInterval: DUE_EVERY_MS });
  if (count === 0) return null;
  return (
    <button
      type="button"
      onClick={onShow}
      className="flex w-full shrink-0 items-center gap-4 border-b border-slate-200 bg-slate-50 px-4 py-4 text-left hover:bg-slate-100"
    >
      <AppointmentIcon size={48} />
      <span className="min-w-0">
        <span className="block text-[17px] font-semibold text-slate-700">Lịch nhắc hẹn</span>
        <span className="mt-1 block text-base text-zinc-800">
          Bạn có {count} lịch nhắc hẹn
        </span>
      </span>
    </button>
  );
}
