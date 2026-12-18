import { Globe } from "lucide-react";
import { useEffect, useState } from "react";
import { type AttachmentDto, fileStatus, type LinkDto } from "@/lib/api";
import { clockTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useRetriedImage } from "./MessageImages";

/** A page a customer shared. The host is always shown: the description is the sender's and may lie. */
export function MessageLink({ attachment, link, sentAt }: { attachment: AttachmentDto; link: LinkDto; sentAt: string }) {
  return (
    <a
      href={link.url}
      target="_blank"
      rel="noreferrer"
      title={link.url}
      className="block w-72 max-w-full overflow-hidden rounded-xl bg-white shadow-sm ring-1 ring-slate-200 transition hover:shadow-md"
    >
      {link.hasThumbnail && <Thumbnail attachment={attachment} />}
      <span className="block px-3.5 py-3">
        <span className="line-clamp-2 text-[15px] leading-5 font-semibold break-words text-slate-900">
          {link.description ?? link.url}
        </span>
        <span className="mt-1.5 flex items-center gap-1.5 text-[13px] text-[#0068ff]">
          <Globe className="size-3.5 shrink-0" />
          <span className="min-w-0 flex-1 truncate">{host(link.url)}</span>
          <span className="text-xs text-slate-400">{clockTime(sentAt)}</span>
        </span>
      </span>
    </a>
  );
}

/** Where a click really goes: "https://shopee.vn@evil.com" gives "evil.com". */
export function host(url: string) {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch {
    return url;
  }
}

/** Nothing to click when it fails: the card works without it. */
function Thumbnail({ attachment }: { attachment: AttachmentDto }) {
  const { state, image } = useRetriedImage(attachment);
  const [gone, setGone] = useState(false);
  const { id } = attachment;
  // Not there: either not copied yet, or it never will be. Only the second hides it at once.
  useEffect(() => {
    if (state !== "waiting") return;
    let current = true;
    fileStatus(id).then((status) => current && status === "gone" && setGone(true));
    return () => {
      current = false;
    };
  }, [id, state]);
  if (gone || state === "failed") return null;
  return (
    <span className={cn("block h-36 bg-slate-200", state !== "loaded" && "animate-pulse")}>
      {state !== "waiting" && (
        // eslint-disable-next-line @next/next/no-img-element -- already served by our API, nothing to optimise
        <img {...image} alt="" className={cn("size-full object-cover", state !== "loaded" && "opacity-0")} />
      )}
    </span>
  );
}
