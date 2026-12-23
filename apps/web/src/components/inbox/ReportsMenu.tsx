"use client";

import {
  Bot,
  ChartColumn,
  ChevronDown,
  ChevronRight,
  Contact,
  Flag,
  Gauge,
  type LucideIcon,
  MapPin,
  MousePointerClick,
  Newspaper,
  Radio,
  ShoppingCart,
  Tag,
  TrendingUp,
  Video,
  Workflow,
} from "lucide-react";
import Link from "next/link";
import { useEffect, useRef, useState } from "react";
import { cn } from "@/lib/utils";

/** Like Vpage's Báo cáo menu. Those with an address work; the others are out of the POC. */
const ITEMS: [LucideIcon, string][] = [
  [Gauge, "Tổng quan"],
  [Flag, "Trang"],
  [Workflow, "Tương tác"],
];
const LATER: [LucideIcon, string][] = [
  [Newspaper, "Bài viết"],
  [MousePointerClick, "Facebook Ads"],
  [ShoppingCart, "Tạo đơn hàng sang Meta"],
  [Video, "Chốt đơn tự động"],
  [Radio, "Live Streams"],
  [Bot, "Hoạt động Business Agent"],
  [MapPin, "Google Maps"],
];
const STAFF: [LucideIcon, string, string?][] = [
  [ChartColumn, "Báo cáo nhân viên", "/reports/staff"],
  [Contact, "Thời gian hoạt động"],
  [TrendingUp, "Lịch sử nhận / chuyển hội thoại", "/reports/assignment"],
];

const NOT_BUILT = "Ngoài phạm vi POC";
const row = "flex h-10 w-full items-center gap-3 px-4 whitespace-nowrap";

/** "Báo cáo" in the top bar: a menu, with "Nhân viên" opening to the side. */
export function ReportsMenu({ className }: { className: string }) {
  const [open, setOpen] = useState(false);
  const [staff, setStaff] = useState(false);
  const box = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onClick = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    const onKey = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", onClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onClick);
      document.removeEventListener("keydown", onKey);
    };
  }, [open]);

  const item = ([Icon, label]: [LucideIcon, string]) => (
    <div key={label} title={NOT_BUILT} className={cn(row, "cursor-not-allowed text-zinc-400")}>
      <Icon className="size-4" strokeWidth={1.75} />
      {label}
    </div>
  );

  return (
    <div ref={box} className="relative h-full">
      <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} className={className}>
        Báo cáo
        <ChevronDown className="size-3.5" />
      </button>
      {open && (
        <div className="absolute top-full left-0 z-50 mt-1 w-64 rounded-md border border-slate-200 bg-white py-1.5 text-sm font-normal text-zinc-800 shadow-lg">
          {ITEMS.map(item)}
          <div className="relative" onMouseEnter={() => setStaff(true)} onMouseLeave={() => setStaff(false)}>
            <button type="button" onClick={() => setStaff(!staff)} className={cn(row, "hover:bg-slate-100", staff && "bg-slate-100")}>
              <Contact className="size-4" strokeWidth={1.75} />
              Nhân viên
              <ChevronRight className="ml-auto size-4" />
            </button>
            {staff && (
              <div className="absolute top-0 left-full -ml-1 w-72 rounded-md border border-slate-200 bg-white py-1.5 shadow-lg">
                {STAFF.map(([Icon, label, href]) =>
                  href ? (
                    <Link key={label} href={href} onClick={() => setOpen(false)} className={cn(row, "hover:bg-slate-100")}>
                      <Icon className="size-4" strokeWidth={1.75} />
                      {label}
                    </Link>
                  ) : (
                    item([Icon, label])
                  ),
                )}
              </div>
            )}
          </div>
          <Link href="/reports/labels" onClick={() => setOpen(false)} className={cn(row, "hover:bg-slate-100")}>
            <Tag className="size-4" strokeWidth={1.75} />
            Nhãn hội thoại
          </Link>
          {LATER.map(item)}
        </div>
      )}
    </div>
  );
}
