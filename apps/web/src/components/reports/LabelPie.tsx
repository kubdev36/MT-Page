"use client";

import { useState } from "react";
import { cn } from "@/lib/utils";

/** One slice: a label in its own colour, or "Khác". */
export type Slice = { key: string; name: string; value: number; color: string };

/** The most used labels get a slice each; the rest share one grey "Khác": hundreds of slivers say nothing. */
export const MAX_SLICES = 10;
const OTHER_COLOR = "#cbd5e1";
/** A percentage is written beside a slice from this share up; the legend has every one. */
const LABELLED = 0.025;

/** The slices of `items`, most first: the first `max`, then "Khác" for the rest ("Khác (3 {unit})"). Empty ones are left out. */
export function slicesOf(items: Slice[], unit = "nhãn", max = MAX_SLICES): Slice[] {
  const used = items.filter((s) => s.value > 0).sort((a, b) => b.value - a.value);
  if (used.length <= max + 1) return used;
  const rest = used.slice(max).reduce((n, s) => n + s.value, 0);
  return [...used.slice(0, max), { key: "other", name: `Khác (${used.length - max} ${unit})`, value: rest, color: OTHER_COLOR }];
}

const percent = new Intl.NumberFormat("vi-VN", { style: "percent", minimumFractionDigits: 1, maximumFractionDigits: 1 });
const count = new Intl.NumberFormat("vi-VN");

const SIZE = 340;
const C = SIZE / 2;
const R = 96;

/** A point of the circle of radius `r`, `turn` of the way round from the top, clockwise. */
const at = (turn: number, r: number) => [C + r * Math.sin(turn * 2 * Math.PI), C - r * Math.cos(turn * 2 * Math.PI)] as const;

function arc(start: number, end: number) {
  // A single slice of the whole circle cannot be one arc.
  if (end - start >= 0.9999) return `M ${C} ${C - R} A ${R} ${R} 0 1 1 ${C - 0.01} ${C - R} Z`;
  const [x1, y1] = at(start, R);
  const [x2, y2] = at(end, R);
  return `M ${C} ${C} L ${x1} ${y1} A ${R} ${R} 0 ${end - start > 0.5 ? 1 : 0} 1 ${x2} ${y2} Z`;
}

/** Each slice with its share and where it starts and ends, in turns from the top. */
function laidOut(slices: Slice[], total: number) {
  const out: (Slice & { share: number; start: number; end: number })[] = [];
  for (const s of slices) {
    const share = total ? s.value / total : 0;
    const start = out.at(-1)?.end ?? 0;
    out.push({ ...s, share, start, end: start + share });
  }
  return out;
}

/**
 * "Biểu đồ sử dụng nhãn hội thoại", like Vpage's: a pie with the share of the larger slices written beside them,
 * the legend on the right with each share. Hovering a slice or its legend row tells its number.
 */
export function LabelPie({ slices, title, empty = "Không có nhãn nào trong khoảng thời gian này." }: { slices: Slice[]; title: string; empty?: string }) {
  const [hover, setHover] = useState<string | null>(null);
  const total = slices.reduce((n, s) => n + s.value, 0);
  const drawn = laidOut(slices, total);
  const shown = drawn.find((s) => s.key === hover);

  return (
    <div className="flex min-w-0 flex-1 flex-wrap items-start gap-4">
      <figure className="flex flex-1 flex-col items-center">
        <figcaption className="text-base font-semibold text-zinc-800">{title}</figcaption>
        {total === 0 ? (
          <p className="flex h-60 items-center text-slate-500">{empty}</p>
        ) : (
          <div className="relative">
            <svg viewBox={`0 0 ${SIZE} ${SIZE * 0.72}`} width={SIZE} height={SIZE * 0.72} role="img" aria-label={title}>
              <g transform={`translate(0 ${-SIZE * 0.14})`}>
                {drawn.map((s) => (
                  <path
                    key={s.key}
                    d={arc(s.start, s.end)}
                    fill={s.color}
                    // The surface between slices, so neighbours of one colour stay apart.
                    stroke="#fff"
                    strokeWidth={1.5}
                    opacity={hover && hover !== s.key ? 0.45 : 1}
                    onMouseEnter={() => setHover(s.key)}
                    onMouseLeave={() => setHover(null)}
                  />
                ))}
                {drawn
                  .filter((s) => s.share >= LABELLED)
                  .map((s) => {
                    const mid = (s.start + s.end) / 2;
                    const [x1, y1] = at(mid, R);
                    const [x2, y2] = at(mid, R + 16);
                    const right = x2 >= C;
                    const x3 = x2 + (right ? 18 : -18);
                    return (
                      <g key={s.key} className="pointer-events-none">
                        <polyline points={`${x1},${y1} ${x2},${y2} ${x3},${y2}`} fill="none" stroke={s.color} strokeWidth={1} />
                        <text x={x3 + (right ? 4 : -4)} y={y2} dy="0.35em" textAnchor={right ? "start" : "end"} className="fill-zinc-700 text-[10px] font-semibold">
                          {percent.format(s.share)}
                        </text>
                      </g>
                    );
                  })}
              </g>
            </svg>
            {shown && (
              <div className="pointer-events-none absolute top-0 left-1/2 -translate-x-1/2 rounded-md bg-zinc-800 px-3 py-1.5 text-xs whitespace-nowrap text-white shadow">
                {shown.name}: <b className="tabular-nums">{count.format(shown.value)}</b> ({percent.format(shown.share)})
              </div>
            )}
          </div>
        )}
      </figure>
      {total > 0 && (
        <ul className="w-64 shrink-0 space-y-1 pt-2 text-[13px]">
          {drawn.map((s) => (
            <li
              key={s.key}
              onMouseEnter={() => setHover(s.key)}
              onMouseLeave={() => setHover(null)}
              className={cn("flex items-center gap-2 rounded px-1", hover === s.key && "bg-slate-100")}
            >
              <span className="size-3 shrink-0 rounded-full border border-black/10" style={{ background: s.color }} />
              <span className="min-w-0 flex-1 truncate text-zinc-800" title={s.name}>
                {s.name}
              </span>
              <span className="text-slate-500 tabular-nums">{percent.format(s.share)}</span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
