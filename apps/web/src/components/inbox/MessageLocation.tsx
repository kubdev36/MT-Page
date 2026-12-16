import { Clock, Navigation } from "lucide-react";
import type { ReactNode } from "react";
import { clockTime } from "@/lib/format";
import { storeMap, type Store } from "@/lib/stores";
import { cn } from "@/lib/utils";

/**
 * Coordinates are all the platform sends. The picture is a drawing, not the real place: a real map or an address would
 * give the customer's position to another company each time the chat is opened. Google gets it only on a click.
 */
export function MessageLocation({ at, sentAt }: { at: { latitude: number; longitude: number }; sentAt: string }) {
  const point = `${at.latitude},${at.longitude}`;
  return (
    <PlaceCard
      href={`https://www.google.com/maps/search/?api=1&query=${encodeURIComponent(point)}`}
      picture={<MapDrawing />}
      title="Vị trí của khách"
      action="Xem bản đồ"
      sentAt={sentAt}
    >
      <span className="block tabular-nums">
        {at.latitude.toFixed(6)}, {at.longitude.toFixed(6)}
      </span>
    </PlaceCard>
  );
}

/** Only how we show it: the customer gets the text of `storeText`. */
export function MessageStore({ store, sentAt }: { store: Store; sentAt: string }) {
  // The street is what tells one store from another, so it is the title.
  const [street, ...area] = store.address.split(", ");
  return (
    <PlaceCard
      href={store.map}
      picture={
        <>
          {/* eslint-disable-next-line @next/next/no-img-element -- a small SVG of ours, nothing to optimise */}
          <img src={storeMap(store)} alt="" className="size-full object-cover" />
          {/* Their licence asks for this line. */}
          <span className="absolute right-0 bottom-0 rounded-tl bg-white/75 px-1 text-[9px] leading-3.5 text-slate-500">
            © OpenStreetMap
          </span>
        </>
      }
      title={street}
      action="Chỉ đường"
      sentAt={sentAt}
    >
      <span className="block">{area.join(", ")}</span>
      <span className="mt-1.5 flex items-center gap-1.5">
        <Clock className="size-3.5 text-slate-400" />
        {store.hours}, tất cả các ngày
      </span>
    </PlaceCard>
  );
}

function PlaceCard({
  href,
  picture,
  title,
  action,
  sentAt,
  children,
}: {
  href: string;
  picture: ReactNode;
  title: string;
  action: string;
  sentAt: string;
  children: ReactNode;
}) {
  return (
    <a
      href={href}
      target="_blank"
      rel="noreferrer"
      title="Mở trong Google Maps"
      className="group/map block w-72 max-w-full overflow-hidden rounded-xl bg-white shadow-sm ring-1 ring-slate-200 transition hover:shadow-md"
    >
      {/* Same shape as the store maps, which have the store 86 px from the top of 144. */}
      <span className="relative block h-36 overflow-hidden">
        {picture}
        <span className="absolute inset-x-0 bottom-[58px] flex justify-center">
          <Pin className="h-11" />
        </span>
      </span>
      <span className="block px-3.5 pt-3 pb-3">
        <span className="block text-[15px] leading-5 font-semibold text-slate-900">{title}</span>
        <span className="mt-0.5 block text-[13px] leading-[1.4] text-slate-500">{children}</span>
      </span>
      <span className="mx-3.5 flex items-center justify-between border-t border-slate-100 py-2.5">
        <span className="flex items-center gap-1.5 text-[13px] font-semibold text-[#0068ff] group-hover/map:underline">
          <Navigation className="size-3.5" />
          {action}
        </span>
        <span className="text-xs text-slate-400">{clockTime(sentAt)}</span>
      </span>
    </a>
  );
}

function MapDrawing() {
  return (
    <svg
      viewBox="0 0 288 128"
      preserveAspectRatio="xMidYMid slice"
      aria-hidden
      className="size-full"
    >
      <rect width="288" height="128" fill="#eef0ea" />
      <path d="M-5 14 62 2 74 44 -5 60Z" fill="#cfe8c8" />
      <path d="M204 82 262 72 272 133 214 133Z" fill="#cfe8c8" />
      <path d="M300 4C262 14 250 34 216 30S176 8 160 -8H300Z" fill="#b5daf5" />
      <g fill="#e1e2dc">
        <path d="M86 12 128 5 133 32 91 39Z" />
        <path d="M18 78 60 70 66 98 24 106Z" />
        <path d="M88 64 116 59 122 88 94 93Z" />
        <path d="M166 50 190 46 196 70 170 74Z" />
        <path d="M158 92 190 86 196 118 164 124Z" />
      </g>
      <g fill="none" strokeLinecap="round">
        <g stroke="#d3d6ce" strokeWidth="9">
          <path d="M-5 68 293 40" />
          <path d="M74 -5 104 133" />
          <path d="M140 -5 154 133" />
          <path d="M-5 120 293 80" />
        </g>
        <g stroke="#fff" strokeWidth="7">
          <path d="M-5 68 293 40" />
          <path d="M74 -5 104 133" />
          <path d="M-5 120 293 80" />
        </g>
        <path d="M140 -5 154 133" stroke="#ffe08a" strokeWidth="8" />
        <g stroke="#fff" strokeWidth="4">
          <path d="M196 48 212 133" />
          <path d="M10 64 22 133" />
          <path d="M104 24 142 18" />
          <path d="M246 44 262 133" />
        </g>
      </g>
    </svg>
  );
}

/** Its tip is the bottom edge. */
export function Pin({ className }: { className: string }) {
  return (
    <svg viewBox="0 0 32 42" aria-hidden className={cn("drop-shadow-[0_3px_3px_rgba(0,0,0,0.3)]", className)}>
      <path d="M16 42C16 42 31 26 31 15.5A15 15 0 0 0 1 15.5C1 26 16 42 16 42Z" fill="#e5252a" stroke="#fff" strokeWidth="1.5" />
      <circle cx="16" cy="15.5" r="5.5" fill="#fff" />
    </svg>
  );
}
