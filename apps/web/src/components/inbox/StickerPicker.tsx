import { useState } from "react";
import { stickerUrl } from "@/lib/api";
import packs from "@/lib/stickers.json";
import { cn } from "@/lib/utils";
import { ComposerPanel } from "./ComposerPanel";

/** One tab per pack. */
export function StickerPicker({ onPick, onClose }: { onPick: (id: string) => void; onClose: () => void }) {
  const [open, setOpen] = useState(0);
  const pack = packs[open];

  return (
    <ComposerPanel onClose={onClose}>
      <div className="px-3 pt-2.5 pb-1 text-sm font-medium">{pack.name}</div>
      {/* A new element per pack, so each one starts at the top. */}
      <div key={pack.id} className="grid h-72 grid-cols-4 content-start gap-1 overflow-y-auto px-2 pb-2">
        {pack.stickers.map((s, i) => (
          <button
            key={s.id}
            onClick={() => onPick(s.id)}
            title="Gửi sticker này"
            className="aspect-square rounded-lg p-1.5 hover:bg-slate-100"
          >
            <Picture id={s.id} alt={`${pack.name} ${i + 1}`} />
          </button>
        ))}
      </div>
      <div className="flex gap-1 overflow-x-auto border-t border-slate-200 bg-slate-50 p-1.5">
        {packs.map((p, i) => (
          <button
            key={p.id}
            onClick={() => setOpen(i)}
            title={p.name}
            className={cn("size-8 shrink-0 rounded-lg p-0.5", i === open ? "bg-[#d5e6ff]" : "hover:bg-slate-200")}
          >
            <Picture id={p.stickers[0].id} alt={p.name} />
          </button>
        ))}
      </div>
    </ComposerPanel>
  );
}

function Picture({ id, alt }: { id: string; alt: string }) {
  // eslint-disable-next-line @next/next/no-img-element -- small local pictures, nothing to optimise
  return <img src={stickerUrl(id)} alt={alt} loading="lazy" className="size-full object-contain" />;
}
