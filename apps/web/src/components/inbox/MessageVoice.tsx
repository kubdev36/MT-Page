import { useQuery } from "@tanstack/react-query";
import { Download, Loader2, MicOff, Pause, Play } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { type AttachmentDto, mediaUrl, FILE_TIMEOUT_MS } from "@/lib/api";
import { clockTime, playTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { pauseOthers, useMediaStatus } from "./playback";

const BARS = 36;
const FLAT: number[] = Array(BARS).fill(0);

export function MessageVoice({ attachment, sentAt }: { attachment: AttachmentDto; sentAt: string }) {
  const audio = useRef<HTMLAudioElement>(null);
  const [playing, setPlaying] = useState(false);
  const [at, setAt] = useState(0);
  const [failed, setFailed] = useState(false);
  const status = useMediaStatus(attachment.id);
  const src = mediaUrl(attachment.id);
  const box = useRef<HTMLDivElement>(null);
  const seen = useSeen(box);
  // The whole file is fetched and decoded to draw it: only once the bubble is on screen, not for every voice
  // message of the chat (and of each older page) as soon as it opens.
  const { data: sound, isPending } = useQuery({
    queryKey: ["voice", attachment.id],
    queryFn: () => readSound(src),
    enabled: status === "ready" && seen,
    staleTime: Infinity,
  });
  // null: the worker could not convert it, so it is still in the format of the platform.
  const unplayable = failed || sound === null;
  const waiting = status === "waiting" || (status === "ready" && isPending);
  const duration = sound?.duration ?? 0;

  // `timeupdate` comes four times a second, too few for a short message.
  useEffect(() => {
    if (!playing) return;
    let frame = 0;
    const follow = () => {
      setAt(audio.current?.currentTime ?? 0);
      frame = requestAnimationFrame(follow);
    };
    follow();
    return () => cancelAnimationFrame(frame);
  }, [playing]);

  const toggle = () => {
    const a = audio.current;
    if (!a) return;
    // Rejected when paused before it starts; a file that cannot play is reported by `onError`.
    if (a.paused) a.play().catch(() => {});
    else a.pause();
  };
  const seek = (to: number) => {
    if (audio.current) audio.current.currentTime = to;
    setAt(to);
  };

  return (
    <div ref={box} className="w-72 max-w-full rounded-xl bg-white px-3 py-2.5 shadow-sm ring-1 ring-slate-200">
      {status === "gone" || unplayable ? (
        <div className="flex items-center gap-3">
          <span className="flex size-10 shrink-0 items-center justify-center rounded-full bg-slate-100 text-slate-400">
            <MicOff className="size-5" />
          </span>
          {status === "gone" ? (
            <p className="text-xs text-red-600">Không lấy được tin thoại này từ nền tảng.</p>
          ) : (
            <p className="text-xs text-amber-700">Không phát được tin thoại này. Hãy tải về để nghe.</p>
          )}
        </div>
      ) : (
        <div className="flex items-center gap-3">
          <button
            onClick={toggle}
            disabled={waiting}
            aria-label={playing ? "Dừng" : "Nghe tin thoại"}
            className="flex size-10 shrink-0 items-center justify-center rounded-full bg-[#0068ff] text-white transition hover:bg-[#0057d6] disabled:bg-slate-200 disabled:text-slate-500"
          >
            {waiting ? (
              <Loader2 className="size-5 animate-spin" />
            ) : playing ? (
              <Pause className="size-5 fill-current" />
            ) : (
              <Play className="ml-0.5 size-5 fill-current" />
            )}
          </button>
          <div className="relative flex h-9 min-w-0 flex-1 items-center gap-[2px] rounded has-focus-visible:ring-2 has-focus-visible:ring-[#0068ff]/40">
            {(sound?.bars ?? FLAT).map((level, i) => (
              <span
                key={i}
                className={cn("min-w-0 flex-1 rounded-full", duration > 0 && i / BARS < at / duration ? "bg-[#0068ff]" : "bg-slate-300")}
                style={{ height: `${Math.round(12 + 88 * level)}%` }}
              />
            ))}
            <input
              type="range"
              aria-label="Tua tin thoại"
              aria-valuetext={`${playTime(at)} trên ${playTime(duration)}`}
              min={0}
              max={duration || 1}
              step={0.1}
              value={at}
              disabled={!duration}
              onChange={(e) => seek(Number(e.target.value))}
              className="absolute inset-0 w-full cursor-pointer opacity-0 disabled:cursor-default"
            />
          </div>
        </div>
      )}
      <div className="mt-1.5 flex items-center justify-between gap-3 text-xs text-slate-500">
        {waiting ? (
          <span>Đang tải tin thoại…</span>
        ) : unplayable ? (
          <a href={src} download="tin-thoai.amr" className="flex items-center gap-1 font-medium text-[#0068ff] hover:underline">
            <Download className="size-3.5" />
            Tải về
          </a>
        ) : (
          <span className="tabular-nums">
            {duration > 0 && (playing || at > 0 ? `${playTime(at)} / ${playTime(duration)}` : playTime(duration))}
          </span>
        )}
        <span>{clockTime(sentAt)}</span>
      </div>
      {status === "ready" && !unplayable && (
        <audio
          ref={audio}
          src={src}
          preload="none"
          onPlay={(e) => {
            pauseOthers(e.currentTarget);
            setPlaying(true);
          }}
          onPause={() => setPlaying(false)}
          onEnded={() => seek(0)}
          onError={() => {
            setPlaying(false);
            setFailed(true);
          }}
        />
      )}
    </div>
  );
}

/** Whether `el` has come near the screen once (it stays true). */
function useSeen(el: React.RefObject<HTMLElement | null>) {
  const [seen, setSeen] = useState(false);
  useEffect(() => {
    const node = el.current;
    if (seen || !node) return;
    const io = new IntersectionObserver((entries) => entries.some((e) => e.isIntersecting) && setSeen(true), { rootMargin: "200px" });
    io.observe(node);
    return () => io.disconnect();
  }, [el, seen]);
  return seen;
}

/** Duration, and how loud each part is (0 to 1). `null` = the browser cannot play it. */
async function readSound(src: string) {
  const response = await fetch(src, { signal: AbortSignal.timeout(FILE_TIMEOUT_MS) });
  if (!response.ok) throw new Error(`HTTP ${response.status}`);
  const bytes = await response.arrayBuffer();
  // Low rate: enough to draw, little memory.
  const decoded = await new OfflineAudioContext(1, 1, 8000).decodeAudioData(bytes).catch(() => null);
  if (!decoded || decoded.duration === 0) return null;
  const samples = decoded.getChannelData(0);
  const size = samples.length / BARS;
  const loudness = FLAT.map((_, i) => {
    const part = samples.subarray(Math.floor(i * size), Math.floor((i + 1) * size));
    return Math.sqrt(part.reduce((sum, v) => sum + v * v, 0) / Math.max(1, part.length));
  });
  const top = Math.max(...loudness);
  return { duration: decoded.duration, bars: loudness.map((v) => (top > 0 ? v / top : 0)) };
}
