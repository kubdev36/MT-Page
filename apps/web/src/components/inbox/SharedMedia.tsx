import { useInfiniteQuery } from "@tanstack/react-query";
import { Globe, ImageOff, Loader2, Play } from "lucide-react";
import { type ReactNode, useState } from "react";
import { Dialog } from "@/components/settings/Dialog";
import { api, type AttachmentDto, mediaUrl } from "@/lib/api";
import { shortDateTime } from "@/lib/format";
import { qk } from "@/lib/realtime";
import { type SharedItem, sharedItems } from "@/lib/shared";
import { cn } from "@/lib/utils";
import { FileBadge, useFile } from "./MessageFiles";
import { useRetriedImage } from "./MessageImages";
import { host } from "./MessageLink";
import { MessageVideo } from "./MessageVideo";

/** Tiles in the panel; the others are behind "Xem tất cả". */
const SHORT = 9;

/** Images, videos, files and links of the whole conversation, newest first. */
export function SharedMedia({ conversationId }: { conversationId: number }) {
  const [all, setAll] = useState(false);
  const [video, setVideo] = useState<SharedVideo | null>(null);
  const { data, error, hasNextPage, isFetchingNextPage, fetchNextPage } = useInfiniteQuery({
    queryKey: qk.shared(conversationId),
    queryFn: ({ pageParam }) => api.shared(conversationId, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
    // Negative: not stored yet.
    enabled: conversationId > 0,
  });
  const items = data?.pages.flatMap((p) => p.items).flatMap(sharedItems) ?? [];
  const tiles = (shown: SharedItem[]) => shown.map((i) => <Tile key={i.key} shared={i} onVideo={setVideo} />);
  const problem = error && <p className="px-2.5 pt-2.5 text-xs text-red-600">Chưa tải được, sẽ thử lại khi có tin mới.</p>;

  return (
    <>
      <div className="flex h-11 shrink-0 items-center justify-between border-b border-slate-200 bg-slate-100 px-2.5 text-sm">
        <span className="font-medium">Ảnh / video / file / link</span>
        <button onClick={() => setAll(true)} disabled={items.length === 0} className="text-xs text-[#1677ff] enabled:hover:underline">
          Xem tất cả
        </button>
      </div>
      {problem}
      <div className="grid grid-cols-[repeat(3,112px)] gap-2.5 p-2.5">{tiles(items.slice(0, SHORT))}</div>

      {all && (
        <Dialog title="Ảnh / video / file / link" wide onClose={() => setAll(false)}>
          {problem}
          <div className="grid grid-cols-[repeat(auto-fill,112px)] justify-center gap-2.5 p-5">{tiles(items)}</div>
          {hasNextPage && (
            <button
              onClick={() => fetchNextPage()}
              disabled={isFetchingNextPage}
              className="mx-auto mb-5 block rounded border border-slate-300 px-4 py-1.5 hover:bg-slate-50 disabled:opacity-60"
            >
              {isFetchingNextPage ? "Đang tải…" : "Xem thêm"}
            </button>
          )}
        </Dialog>
      )}
      {video && (
        <Dialog title="Video" onClose={() => setVideo(null)}>
          <div className="flex justify-center p-5">
            <MessageVideo attachment={video.attachment} sentAt={video.sentAt} />
          </div>
        </Dialog>
      )}
    </>
  );
}

type SharedVideo = { attachment: AttachmentDto; sentAt: string };

const TILE = "relative flex size-28 flex-col items-center justify-center gap-1.5 overflow-hidden rounded-lg bg-slate-100 hover:brightness-95";

/** `onVideo`: not needed where there are no videos. */
export function Tile({ shared: { item, sentAt }, onVideo }: { shared: SharedItem; onVideo?: (video: SharedVideo) => void }) {
  const time = shortDateTime(sentAt);
  if (item.type === "link") return <LinkTile url={item.url} time={time} />;
  const { attachment } = item;
  if (attachment.type === "file") return <FileTile file={attachment} time={time} />;
  if (attachment.link) return <LinkTile url={attachment.link.url} time={time} picture={attachment.link.hasThumbnail ? attachment : undefined} />;
  if (attachment.type === "video") {
    const posterId = attachment.video?.posterId;
    return (
      <button onClick={() => onVideo?.({ attachment, sentAt })} title={`Video · ${time}`} className={cn(TILE, "bg-slate-800")}>
        {posterId && <Picture attachment={{ id: posterId, type: "image" }} fallback={null} />}
        <span className="absolute flex size-9 items-center justify-center rounded-full bg-black/55 text-white">
          <Play className="ml-0.5 size-4 fill-current" />
        </span>
      </button>
    );
  }
  return (
    <a href={mediaUrl(attachment.id)} target="_blank" rel="noreferrer" title={`Mở ảnh gốc · ${time}`} className={TILE}>
      <Picture attachment={attachment} fallback={<ImageOff className="size-6 text-slate-400" />} />
    </a>
  );
}

function FileTile({ file, time }: { file: AttachmentDto; time: string }) {
  const { name, checking, problem, open } = useFile(file);
  return (
    <button onClick={open} title={`Tải về ${name} · ${time}`} className={cn(TILE, "px-2")}>
      {checking ? <Loader2 className="size-6 animate-spin text-slate-500" /> : <FileBadge name={name} />}
      <span className={cn("line-clamp-2 w-full text-center text-[11px] leading-[14px] break-words", problem ? "text-red-600" : "text-zinc-700")}>
        {problem ?? name}
      </span>
    </button>
  );
}

/** The host is always shown, see MessageLink. */
function LinkTile({ url, time, picture }: { url: string; time: string; picture?: AttachmentDto }) {
  const globe = <Globe className="size-7 text-[#1677ff]" />;
  return (
    <a href={url} target="_blank" rel="noreferrer" title={`${url} · ${time}`} className={TILE}>
      <span className="flex min-h-0 w-full flex-1 items-center justify-center">
        {picture ? <Picture attachment={picture} fallback={globe} /> : globe}
      </span>
      <span className="w-full truncate px-2 pb-2 text-center text-[11px] leading-[14px] text-[#1677ff]">{host(url)}</span>
    </a>
  );
}

function Picture({ attachment, fallback }: { attachment: AttachmentDto; fallback: ReactNode }) {
  const { state, image } = useRetriedImage(attachment);
  if (state === "failed") return fallback;
  if (state === "waiting") return <span className="size-full animate-pulse bg-slate-200" />;
  // eslint-disable-next-line @next/next/no-img-element -- already served by our API, nothing to optimise
  return <img {...image} alt="" loading="lazy" className={cn("size-full object-contain", state !== "loaded" && "opacity-0")} />;
}
