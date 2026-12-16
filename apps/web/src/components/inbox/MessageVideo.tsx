import { Download, Loader2, Play, VideoOff } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { type AttachmentDto, fileStatus, mediaUrl } from "@/lib/api";
import { clockTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useRetriedImage } from "./MessageImages";

/** Poster first; the video itself is only loaded on a click. Never larger than this, whatever its shape. */
const SIZE = "block max-h-80 max-w-72";
const NAME = "video.mp4";

export function MessageVideo({ attachment, sentAt }: { attachment: AttachmentDto; sentAt: string }) {
  const [playing, setPlaying] = useState(false);
  const [unplayable, setUnplayable] = useState(false);
  const status = useVideoStatus(attachment.id);
  const posterId = attachment.video?.posterId;
  const description = attachment.video?.description;
  const src = mediaUrl(attachment.id);

  return (
    <div className="max-w-72 overflow-hidden rounded-xl bg-white shadow-sm ring-1 ring-slate-200">
      <div className="bg-slate-900">
        {playing && !unplayable ? (
          <video
            src={src}
            poster={posterId && mediaUrl(posterId)}
            controls
            autoPlay
            playsInline
            onError={() => setUnplayable(true)}
            onPlay={(e) => {
              // One at a time.
              for (const other of document.querySelectorAll("video")) if (other !== e.currentTarget) other.pause();
            }}
            // A picture the browser cannot decode (HEVC on some computers) plays as sound only, without an error.
            onLoadedMetadata={(e) => e.currentTarget.videoWidth === 0 && setUnplayable(true)}
            className={cn(SIZE, "mx-auto min-h-40 bg-black")}
          />
        ) : (
          <button
            onClick={() => setPlaying(true)}
            disabled={status !== "ready" || unplayable}
            title={status === "ready" ? "Xem video" : undefined}
            className="group/play relative mx-auto block min-h-40 min-w-44 bg-slate-800"
          >
            {posterId ? <Poster id={posterId} /> : <span className="block h-40 w-72" />}
            <span className="absolute inset-0 flex items-center justify-center">
              {status === "waiting" ? (
                <Badge>
                  <Loader2 className="size-6 animate-spin" />
                </Badge>
              ) : status === "gone" || unplayable ? (
                <Badge>
                  <VideoOff className="size-6" />
                </Badge>
              ) : (
                <Badge className="transition group-hover/play:scale-110 group-hover/play:bg-[#0068ff]">
                  <Play className="ml-1 size-6 fill-current" />
                </Badge>
              )}
            </span>
          </button>
        )}
      </div>
      <div className="px-3 py-2">
        {description && <p className="mb-1 text-[15px] leading-5 break-words whitespace-pre-wrap text-slate-900">{description}</p>}
        {status === "gone" ? (
          <p className="text-xs text-red-600">Không lấy được video này từ nền tảng.</p>
        ) : (
          unplayable && <p className="text-xs text-amber-700">Trình duyệt không phát được video này. Hãy tải về để xem.</p>
        )}
        <div className="flex items-center justify-between gap-3 text-xs text-slate-500">
          {status === "ready" ? (
            <a href={src} download={NAME} className="flex items-center gap-1 font-medium text-[#0068ff] hover:underline">
              <Download className="size-3.5" />
              Tải về
            </a>
          ) : (
            <span>{status === "waiting" && "Đang tải video…"}</span>
          )}
          <span>{clockTime(sentAt)}</span>
        </div>
      </div>
    </div>
  );
}

function Badge({ className, children }: { className?: string; children: ReactNode }) {
  return (
    <span className={cn("flex size-14 items-center justify-center rounded-full bg-black/55 text-white", className)}>{children}</span>
  );
}

function Poster({ id }: { id: string }) {
  const { state, image } = useRetriedImage({ id, type: "image" });
  if (state === "failed" || state === "waiting") return <span className="block h-40 w-72" />;
  // eslint-disable-next-line @next/next/no-img-element -- already served by our API, nothing to optimise
  return <img {...image} alt="" className={cn(SIZE, "mx-auto", state !== "loaded" && "opacity-0")} />;
}

/** The message arrives before the worker has copied the video: asks until it has, or never will. */
function useVideoStatus(id: string) {
  const [status, setStatus] = useState<"waiting" | "ready" | "gone">("waiting");
  useEffect(() => {
    let timer: ReturnType<typeof setTimeout>;
    let current = true;
    const ask = async (attempt: number) => {
      const answer = await fileStatus(id);
      if (!current) return;
      if (answer === "ready" || answer === "gone") setStatus(answer);
      else timer = setTimeout(() => ask(attempt + 1), Math.min(30_000, 1000 * 2 ** attempt));
    };
    ask(0);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [id]);
  return status;
}
