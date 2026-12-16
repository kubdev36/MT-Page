import { ImageOff } from "lucide-react";
import { useEffect, useState } from "react";
import { type AttachmentDto, mediaUrl } from "@/lib/api";
import { cn } from "@/lib/utils";

/** An inbound image shows up in the chat before the worker has copied it from the platform. */
const MAX_TRIES = 8;

/** One image keeps its proportions; several are tiles in two columns, an odd last one across both. */
export function MessageImages({ attachments }: { attachments: AttachmentDto[] }) {
  const count = attachments.length;
  const tiles = count > 1;
  return (
    <div className={cn(tiles && "grid w-72 grid-cols-2 gap-0.5")}>
      {attachments.map((a, i) => (
        // Keyed by position: when the server copy replaces the local file, the same <img> keeps showing the old
        // picture until the new one is ready, so a sent image does not flicker.
        <MessageImage key={i} attachment={a} tile={!tiles ? null : i === count - 1 && count % 2 === 1 ? "wide" : "square"} />
      ))}
    </div>
  );
}

function MessageImage({ attachment, tile }: { attachment: AttachmentDto; tile: "square" | "wide" | null }) {
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<"loading" | "waiting" | "loaded" | "failed">("loading");

  useEffect(() => {
    if (state !== "waiting") return;
    const timer = setTimeout(
      () => {
        setAttempt((n) => n + 1);
        setState("loading");
      },
      Math.min(10_000, 400 * 2 ** (attempt % MAX_TRIES)),
    );
    return () => clearTimeout(timer);
  }, [state, attempt]);

  const placeholder = tile === "wide" ? "col-span-2 aspect-[2/1] w-full" : tile ? "aspect-square w-full" : "h-44 w-60";
  if (state === "failed") {
    return (
      <button
        onClick={() => {
          setAttempt((n) => n + 1);
          setState("loading");
        }}
        className={cn("flex flex-col items-center justify-center gap-2 bg-slate-200 text-xs text-slate-600", placeholder)}
      >
        <ImageOff className="size-6" />
        Không tải được ảnh · Thử lại
      </button>
    );
  }
  const loaded = state === "loaded";
  return (
    <a
      href={attachment.localUrl ?? mediaUrl(attachment.id)}
      target="_blank"
      rel="noreferrer"
      title="Mở ảnh gốc"
      className={cn("relative block overflow-hidden", loaded ? "bg-white" : "bg-slate-200", (!loaded || tile) && placeholder)}
    >
      {!loaded && (
        <span className="absolute inset-0 flex animate-pulse items-center justify-center text-xs text-slate-500">Đang tải ảnh…</span>
      )}
      {state !== "waiting" && (
        // eslint-disable-next-line @next/next/no-img-element -- already served by our API, nothing to optimise
        <img
          // A new URL per attempt: browsers may remember a failed image.
          src={attachment.localUrl ?? mediaUrl(attachment.id, attempt)}
          alt="Ảnh trong hội thoại"
          onLoad={() => setState("loaded")}
          onError={() => setState((attempt + 1) % MAX_TRIES === 0 ? "failed" : "waiting")}
          className={cn(
            "transition hover:brightness-95",
            tile ? "size-full object-cover" : "mx-auto block max-h-80 max-w-72",
            !loaded && "opacity-0",
          )}
        />
      )}
    </a>
  );
}
