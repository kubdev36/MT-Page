import { Navigation, Search } from "lucide-react";
import { useState } from "react";
import { storeMap, stores, storeText, type Store } from "@/lib/stores";
import { ComposerPanel } from "./ComposerPanel";
import { Pin } from "./MessageLocation";

/** "Quận" and "quan" must match. */
const plain = (s: string) =>
  s
    .normalize("NFD")
    .replace(/\p{M}/gu, "")
    .replace(/[đĐ]/g, "d")
    .toLowerCase();

/** The district of the old address: the new one has none, but customers still say it. */
const oldDistrict = (s: Store) =>
  s.oldAddress.split(", ").find((part) => /^(Quận|Huyện|Thành phố|Tp\. (?!Hồ Chí Minh|Cần Thơ))/i.test(part));

const province = (s: Store) => s.address.split(", ").at(-1)!.replace(/^Tỉnh /, "").replace(/^Tp\./, "TP.");

export function StorePicker({ onPick, onClose }: { onPick: (text: string) => void; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const words = plain(query).split(/\s+/).filter(Boolean);
  const found = stores.filter((s) => {
    const text = plain(`${s.address} ${s.oldAddress}`);
    return words.every((w) => text.includes(w));
  });

  const provinces = [...new Set(found.map(province))];

  return (
    <ComposerPanel onClose={onClose}>
      <label className="m-3 flex items-center gap-2 rounded-lg bg-slate-100 px-3 ring-[#0068ff] focus-within:bg-white focus-within:ring-1">
        <Search className="size-4 shrink-0 text-slate-400" />
        <input
          autoFocus
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder="Tìm tên đường, phường, quận"
          className="h-9 min-w-0 flex-1 bg-transparent text-sm outline-none placeholder:text-slate-500"
        />
      </label>
      <div className="h-88 overflow-y-auto pb-2">
        {provinces.map((name) => {
          const here = found.filter((s) => province(s) === name);
          return (
            <section key={name}>
              <h3 className="sticky top-0 z-10 bg-white px-4 py-1.5 text-xs font-semibold text-slate-500">
                {name} <span className="font-normal">({here.length})</span>
              </h3>
              <ul className="px-2">
                {here.map((s) => (
                  <StoreRow key={s.map} store={s} onPick={onPick} />
                ))}
              </ul>
            </section>
          );
        })}
        {found.length === 0 && <p className="px-3 py-10 text-center text-sm text-slate-500">Không có cửa hàng nào khớp.</p>}
        {found.length > 0 && <p className="px-4 pt-2 text-[10px] text-slate-400">Bản đồ © OpenStreetMap</p>}
      </div>
    </ComposerPanel>
  );
}

function StoreRow({ store, onPick }: { store: Store; onPick: (text: string) => void }) {
  const [street, ...area] = store.address.split(", ").slice(0, -1);
  const old = oldDistrict(store);
  return (
    <li className="flex items-center rounded-lg hover:bg-[#e5efff]/60">
      <button
        onClick={() => onPick(storeText(store))}
        title={`Chèn vào ô nhập\nĐịa chỉ cũ: ${store.oldAddress}`}
        className="flex min-w-0 flex-1 items-center gap-3 p-2 text-left"
      >
        <span className="relative size-12 shrink-0 overflow-hidden rounded-lg ring-1 ring-slate-200">
          {/* Moved so that the store, at (144, 86) of 288 x 144, is where the pin points. */}
          {/* eslint-disable-next-line @next/next/no-img-element -- a small SVG of ours, nothing to optimise */}
          <img src={storeMap(store)} alt="" loading="lazy" className="absolute -top-[26px] -left-[77px] h-[101px] w-[202px] max-w-none" />
          <span className="absolute inset-x-0 bottom-3.5 flex justify-center">
            <Pin className="h-5.5" />
          </span>
        </span>
        <span className="min-w-0 flex-1">
          <span className="flex items-baseline gap-2">
            <span className="min-w-0 flex-1 truncate text-sm leading-5 font-semibold text-slate-800">{street}</span>
            <span className="shrink-0 text-xs text-slate-500 tabular-nums">{store.hours.replaceAll("h00", "h")}</span>
          </span>
          <span className="block truncate text-xs leading-[18px] text-slate-500">
            {area.join(", ")}
            {old && ` · ${old.replace(/^(Thành phố|Tp\.)/i, "TP.")} cũ`}
          </span>
        </span>
      </button>
      <a
        href={store.map}
        target="_blank"
        rel="noreferrer"
        title="Xem trên Google Maps"
        className="mr-1 shrink-0 rounded-full p-2 text-slate-400 hover:bg-white hover:text-[#0068ff]"
      >
        <Navigation className="size-4" />
      </a>
    </li>
  );
}
