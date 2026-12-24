"use client";

import { useState } from "react";
import { type PageAccess, type StaffMember } from "@/lib/api";
import { avatarColor, initials } from "@/lib/format";
import { pagesOf } from "@/lib/page-access";
import { allPages, pageName } from "@/lib/pages";
import { cn } from "@/lib/utils";
import { FormDialog } from "./LabelDialogs";
import { type Props } from "./StaffDialogs";

export function PageStack({ member, onEdit }: { member: StaffMember; onEdit: () => void }) {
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
export function PagesDialog({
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
export function BulkPagesDialog({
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
