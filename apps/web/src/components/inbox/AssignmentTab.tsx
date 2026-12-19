import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Hourglass, Search, UserRound, Users } from "lucide-react";
import { useState } from "react";
import { api, type AssignmentEvent, type ConversationDto, HttpError } from "@/lib/api";
import { personName, useAssignmentMe, usePeople } from "@/lib/assignment";
import { avatarColor, initials } from "@/lib/format";
import { qk } from "@/lib/realtime";
import { fold } from "@/lib/search";
import { cn } from "@/lib/utils";
import { StaffWatch } from "./StaffWatch";

const REASONS: Record<AssignmentEvent["reason"], string> = {
  auto: "Tự động chia theo tỉ lệ",
  returning: "Khách cũ: về lại người đã chăm sóc",
  reclaim: "Quá thời gian chưa xử lý: chuyển người khác",
  return: "Quá thời gian chưa trả lời: về danh sách chờ",
  manual: "Chia tay",
  transfer: "Nhân viên tự chuyển",
};

function stamp(iso: string) {
  const d = new Date(iso);
  const two = (n: number) => String(n).padStart(2, "0");
  return `${two(d.getHours())}:${two(d.getMinutes())} ${d.getDate()}/${d.getMonth() + 1}`;
}

/**
 * Tab "Chia hội thoại" of the right column: who has the conversation, give it to someone, and its history; then,
 * for leaders, Theo dõi nhân viên.
 */
export function AssignmentTab({ conversation: c, onAssignee }: { conversation: ConversationDto; onAssignee?: (filter: string) => void }) {
  const qc = useQueryClient();
  const me = useAssignmentMe();
  const people = usePeople();
  const state = useQuery({
    queryKey: qk.assignment(c.id),
    queryFn: () => api.conversationAssignment(c.id),
    enabled: c.id > 0,
  });
  const [q, setQ] = useState("");
  const [picked, setPicked] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<{ ok: boolean; text: string } | null>(null);

  if (c.id < 0) return <Hint text="Tin nhắn đang được lưu. Chia được sau giây lát." />;
  if (state.isPending) return <Hint text="Đang tải…" />;
  if (state.error || !state.data) return <Hint text="Chưa tải được. Hãy thử lại." />;

  const { conversation: now, can, to, history } = state.data;
  const teams = me?.teams ?? [];
  const teamName = (id: number) => teams.find((t) => t.id === id)?.name ?? `Nhóm #${id}`;
  const owner = now.assigneeId != null ? people.byId.get(now.assigneeId) : undefined;
  const needle = fold(q.trim());
  const choices = people.list.filter(
    (p) =>
      !p.locked &&
      p.id !== now.assigneeId &&
      (can === "any" || to.includes(p.id)) &&
      fold(`${p.displayName} ${p.username}`).includes(needle),
  );
  const teamChoices = can === "any" && me?.mode === "team" ? teams.filter((t) => t.id !== now.teamId && fold(t.name).includes(needle)) : [];

  const give = async () => {
    if (!picked) return;
    setBusy(true);
    setMessage(null);
    const target = picked === "none" ? {} : picked.startsWith("team:") ? { teamId: Number(picked.slice(5)) } : { staffId: Number(picked) };
    try {
      await api.assign(c.id, target, now.assignmentVersion ?? 0);
      setPicked(null);
      setQ("");
      setMessage({ ok: true, text: picked === "none" ? "Đã đưa về danh sách chờ." : "Đã chia hội thoại." });
    } catch (e) {
      setMessage({
        ok: false,
        text: e instanceof HttpError && e.status !== 0 && e.status < 500 ? e.message : "Chưa chia được. Hãy thử lại.",
      });
    } finally {
      setBusy(false);
      qc.invalidateQueries({ queryKey: qk.assignment(c.id) });
    }
  };

  return (
    <div className="text-sm">
      <section className="border-b border-slate-200 p-4">
        <h3 className="mb-3 font-semibold">Người phụ trách</h3>
        {owner || now.assigneeId != null ? (
          <div className="flex items-center gap-3">
            <span className={cn("relative flex size-10 items-center justify-center rounded-full text-sm font-semibold text-white", avatarColor(owner?.username ?? String(now.assigneeId)))}>
              {initials(owner?.displayName ?? "?")}
              <span className={cn("absolute right-0 bottom-0 size-3 rounded-full border-2 border-white", owner?.online ? "bg-emerald-500" : "bg-slate-300")} />
            </span>
            <div className="min-w-0">
              <div className="truncate font-medium">
                {personName(people.byId, now.assigneeId)}
                {now.assigneeId === me?.staffId && <span className="ml-1.5 rounded bg-blue-100 px-1.5 text-xs text-blue-700">Bạn</span>}
              </div>
              <div className="text-xs text-slate-500">{owner?.online ? "Đang online" : "Không online"}</div>
            </div>
          </div>
        ) : now.teamId != null ? (
          <div className="flex items-center gap-2 font-medium text-violet-800">
            <Users className="size-5" />
            {teamName(now.teamId)}
          </div>
        ) : (
          <div className="flex items-center gap-2 text-amber-700">
            <Hourglass className="size-4" />
            Chưa được chia (đang ở danh sách chờ)
          </div>
        )}
        {me && !me.enabled && (
          <p className="mt-3 rounded bg-slate-50 px-3 py-2 text-xs text-slate-500">
            Tính năng chia hội thoại đang tắt: mọi người vẫn thấy mọi hội thoại.
          </p>
        )}
      </section>

      {can !== "none" && (
        <section className="border-b border-slate-200 p-4">
          <h3 className="mb-2 font-semibold">{can === "transfer" ? "Chuyển cho nhân viên khác" : "Chia cho"}</h3>
          <label className="mb-2 flex h-8 items-center gap-1.5 rounded border border-slate-300 px-2 focus-within:border-[#3b6fcf]">
            <Search className="size-4 text-slate-400" />
            <input value={q} onChange={(e) => setQ(e.target.value)} placeholder="Tìm tên nhân viên" className="w-full outline-none" />
          </label>
          <div className="max-h-64 overflow-y-auto rounded border border-slate-200">
            {can === "any" && (now.assigneeId != null || now.teamId != null) && !needle && (
              <Choice id="none" picked={picked} onPick={setPicked}>
                <Hourglass className="size-4 text-amber-600" />
                Đưa về danh sách chờ
              </Choice>
            )}
            {teamChoices.map((t) => (
              <Choice key={t.id} id={`team:${t.id}`} picked={picked} onPick={setPicked}>
                <Users className="size-4 text-violet-600" />
                {t.name}
              </Choice>
            ))}
            {choices.map((p) => (
              <Choice key={p.id} id={String(p.id)} picked={picked} onPick={setPicked}>
                <span className={cn("size-2 shrink-0 rounded-full", p.online ? "bg-emerald-500" : "bg-slate-300")} title={p.online ? "Đang online" : "Không online"} />
                <span className="truncate">{p.displayName}</span>
                <span className="ml-auto truncate text-xs text-slate-400">{p.groupName}</span>
              </Choice>
            ))}
            {choices.length === 0 && teamChoices.length === 0 && <p className="px-3 py-3 text-xs text-slate-500">Không có nhân viên nào để chọn</p>}
          </div>
          {message && <p className={cn("mt-2 text-xs", message.ok ? "text-emerald-700" : "text-red-600")}>{message.text}</p>}
          <div className="mt-3 flex justify-end">
            <button
              onClick={give}
              disabled={!picked || busy}
              className="h-8 rounded bg-[#1677ff] px-4 text-sm font-medium text-white hover:bg-[#0f63d6] disabled:opacity-50"
            >
              {busy ? "Đang chia…" : can === "transfer" ? "Chuyển" : "Chia"}
            </button>
          </div>
        </section>
      )}

      <section className="p-4">
        <h3 className="mb-2 font-semibold">Lịch sử chia</h3>
        {history.length === 0 && <p className="text-xs text-slate-500">Chưa được chia lần nào.</p>}
        <ol className="space-y-2.5">
          {history.map((h) => (
            <li key={h.id} className="flex gap-2.5">
              <UserRound className="mt-0.5 size-4 shrink-0 text-slate-400" />
              <div className="min-w-0">
                <div>
                  {h.toStaff || h.toTeam ? (
                    <>
                      Cho <span className="font-medium">{h.toStaff ?? h.toTeam}</span>
                    </>
                  ) : (
                    "Về danh sách chờ"
                  )}
                  {(h.fromStaff || h.fromTeam) && <span className="text-slate-500"> (từ {h.fromStaff ?? h.fromTeam})</span>}
                </div>
                <div className="text-xs text-slate-500">
                  {stamp(h.at)} · {h.byStaff ? `${REASONS[h.reason]} bởi ${h.byStaff}` : REASONS[h.reason]}
                </div>
              </div>
            </li>
          ))}
        </ol>
      </section>
      <StaffWatch onAssignee={onAssignee} />
    </div>
  );
}

function Choice({ id, picked, onPick, children }: { id: string; picked: string | null; onPick: (id: string) => void; children: React.ReactNode }) {
  return (
    <label className={cn("flex cursor-pointer items-center gap-2 border-b border-slate-100 px-3 py-2 last:border-b-0 hover:bg-slate-50", picked === id && "bg-blue-50")}>
      <input type="radio" name="assign-to" checked={picked === id} onChange={() => onPick(id)} />
      {children}
    </label>
  );
}

function Hint({ text }: { text: string }) {
  return <p className="p-6 text-center text-xs text-slate-400 italic">{text}</p>;
}
