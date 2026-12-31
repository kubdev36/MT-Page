"use client";

import { useState } from "react";
import { type Person, type WaitKind } from "@/lib/api";
import { avatarColor, initials } from "@/lib/format";
import { cn } from "@/lib/utils";
import { INPUT } from "./LabelDialogs";

const KINDS: [WaitKind, string][] = [
  ["unread", "Chưa đọc"],
  ["unreplied", "Chưa trả lời"],
];

export const NOTE = "rounded-md border border-cyan-200 bg-cyan-50 px-3.5 py-2.5 text-[13px] leading-6 text-cyan-900";
export const SELECT = "h-10 rounded border border-slate-300 bg-white px-3 outline-none focus:border-[#0d7bff]";

export function PersonCell({ p }: { p: Person }) {
  return (
    <span className="flex min-w-0 items-center gap-3">
      <span className={cn("relative flex size-9 shrink-0 items-center justify-center rounded-full text-xs font-semibold text-white", avatarColor(String(p.id)))}>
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

export function Toggle({ checked, onChange, children }: { checked: boolean; onChange: (v: boolean) => void; children: React.ReactNode }) {
  return (
    <div className="flex items-center gap-3">
      <Switch checked={checked} onChange={onChange} />
      <span>{children}</span>
    </div>
  );
}

export function KindSelect({ value, onChange }: { value: WaitKind; onChange: (v: WaitKind) => void }) {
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
export function Minutes({ value, onChange }: { value: number; onChange: (minutes: number) => void }) {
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
