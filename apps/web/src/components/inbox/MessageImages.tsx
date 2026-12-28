import { ImageOff } from "lucide-react";
import { useEffect, useState } from "react";
import { type AttachmentDto, mediaUrl, REQUEST_TIMEOUT_MS } from "@/lib/api";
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

/** Shown as it is, without a bubble, in the size Zalo uses. */
export function MessageSticker({ attachment }: { attachment: AttachmentDto }) {
  const { state, retry, image } = useRetriedImage(attachment);
  if (state === "failed") {
    return (
      <button onClick={retry} className="flex items-center gap-1.5 rounded-lg bg-slate-200 px-3 py-2 text-xs text-slate-600">
        <ImageOff className="size-4" />
        Không tải được sticker · Thử lại
      </button>
    );
  }
  return (
    <div className={cn("size-[130px]", state !== "loaded" && "animate-pulse rounded-lg bg-slate-200")}>
      {state !== "waiting" && (
        // eslint-disable-next-line @next/next/no-img-element -- already served by our API, nothing to optimise
        <img {...image} alt="Sticker" className={cn("size-full object-contain", state !== "loaded" && "opacity-0")} />
      )}
    </div>
  );
}

/** Tries again with growing delays, then gives up until `retry`. No <img> while `waiting`. */
export function useRetriedImage(attachment: AttachmentDto) {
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

  const retry = () => {
    setAttempt((n) => n + 1);
    setState("loading");
  };
  // A new URL per attempt: browsers may remember a failed image.
  const src = attachment.localUrl ?? mediaUrl(attachment.id, attempt);
  const image = {
    src,
    // Older pages of a long chat bring many pictures far above the view: each only when the agent scrolls near it.
    // Its box has its size while it loads (the placeholder), so the browser knows where it is.
    loading: "lazy" as const,
    onLoad: () => setState("loaded"),
    onError: () => {
      const next = (attempt + 1) % MAX_TRIES === 0 ? "failed" : "waiting";
      // <img> does not say why. 410 = the worker gave up on it (404 link, not an image, host not allowed): no use
      // waiting. 404 = not copied yet: try again later.
      if (attachment.localUrl) return setState(next);
      fetch(src, { method: "HEAD", cache: "no-store", signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS) })
        .then((r) => setState(r.status === 410 ? "failed" : next))
        .catch(() => setState(next));
    },
  };
  return { state, retry, image };
}

function MessageImage({ attachment, tile }: { attachment: AttachmentDto; tile: "square" | "wide" | null }) {
  const { state, retry, image } = useRetriedImage(attachment);

  const placeholder = tile === "wide" ? "col-span-2 aspect-[2/1] w-full" : tile ? "aspect-square w-full" : "h-44 w-60";
  if (state === "failed") {
    return (
      <button
        onClick={retry}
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
          {...image}
          alt="Ảnh trong hội thoại"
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
