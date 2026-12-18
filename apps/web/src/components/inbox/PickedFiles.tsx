import { X } from "lucide-react";
import { type PickedFile, release } from "@/lib/files";
import { fileSize } from "@/lib/format";
import { FileBadge } from "./MessageFiles";

/** Files waiting to be sent or saved. */
export function PickedFiles({ picked, onChange }: { picked: PickedFile[]; onChange: (picked: PickedFile[]) => void }) {
  const remove = (item: PickedFile) => {
    release(item);
    onChange(picked.filter((i) => i !== item));
  };
  return (
    <div className="flex flex-wrap gap-2">
      {picked.map((item, i) => (
        // The same picture of a quick message may be there twice.
        <div key={`${i}:${item.url}`} className="relative">
          {item.type === "image" ? (
            // eslint-disable-next-line @next/next/no-img-element -- local file or our own
            <img src={item.url} alt={item.name} className="size-16 rounded border border-slate-200 object-cover" />
          ) : (
            <div title={item.name} className="flex h-16 w-56 items-center gap-2.5 rounded-xl border border-slate-200 bg-white px-2">
              <FileBadge name={item.name} />
              <div className="min-w-0 text-xs">
                <div className="truncate font-medium">{item.name}</div>
                <div className="text-slate-500">{item.size !== null && fileSize(item.size)}</div>
              </div>
            </div>
          )}
          <button
            type="button"
            onClick={() => remove(item)}
            title={item.type === "image" ? "Bỏ ảnh" : "Bỏ file"}
            className="absolute -top-1.5 -right-1.5 rounded-full bg-slate-700 p-0.5 text-white hover:bg-slate-900"
          >
            <X className="size-3" />
          </button>
        </div>
      ))}
    </div>
  );
}
