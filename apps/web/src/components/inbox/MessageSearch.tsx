import { useQuery } from "@tanstack/react-query";
import { Loader2, Search, X } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "@/lib/api";
import { shortDateTime } from "@/lib/format";
import { excerpt, fold } from "@/lib/search";

/** Typing pauses this long before asking the server. */
const WAIT_MS = 300;
/** The server gives at most this many, newest first. */
const MAX = 50;

/**
 * "Tìm tin nhắn" in the open conversation: its messages that hold the text, without accents or case, newest first.
 * A click shows the message in the chat (`onGoTo`), loading older pages until it is there.
 */
export function MessageSearch({ conversationId, onGoTo, onClose }: { conversationId: number; onGoTo: (messageKey: string) => void; onClose: () => void }) {
  const [text, setText] = useState("");
  const [asked, setAsked] = useState("");
  useEffect(() => {
    const timer = setTimeout(() => setAsked(text.trim()), WAIT_MS);
    return () => clearTimeout(timer);
  }, [text]);
  const found = useQuery({
    queryKey: ["search-in", conversationId, asked],
    queryFn: () => api.searchIn(conversationId, asked),
    enabled: asked !== "" && conversationId > 0,
  });
  const items = found.data?.items ?? [];
  const needle = fold(asked);

  return (
    <div className="border-b border-slate-200 p-2.5">
      <div className="flex items-center gap-1.5">
        <label className="flex h-9 flex-1 items-center gap-2 rounded border border-slate-300 px-2.5 text-sm focus-within:border-[#1677ff]">
          <Search className="size-4 shrink-0 text-slate-400" />
          <input
            autoFocus
            aria-label="Tìm tin nhắn trong hội thoại"
            placeholder="Tìm tin nhắn trong hội thoại"
            maxLength={100}
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && onClose()}
            className="w-full outline-none"
          />
          {found.isFetching && <Loader2 className="size-4 shrink-0 animate-spin text-slate-400" />}
        </label>
        <button title="Đóng tìm kiếm" onClick={onClose} className="rounded p-1.5 text-slate-500 hover:bg-slate-100">
          <X className="size-4" />
        </button>
      </div>
      {asked !== "" && !found.isPending && (
        <div className="mt-2 text-xs text-slate-500">
          {found.isError ? "Chưa tìm được. Hãy thử lại." : items.length === 0 ? "Không tìm thấy tin nhắn nào" : `${items.length >= MAX ? `${MAX}+` : items.length} tin nhắn`}
        </div>
      )}
      {items.length > 0 && (
        <ul aria-label="Kết quả tìm tin nhắn" className="mt-1 max-h-72 overflow-y-auto">
          {items.map((m) => {
            const [before, hit, after] = excerpt(m.content, needle) ?? [m.content, "", ""];
            return (
              <li key={m.messageKey}>
                <button onClick={() => onGoTo(m.messageKey)} className="w-full rounded px-1.5 py-1.5 text-left text-sm hover:bg-slate-50">
                  <span className="line-clamp-2 break-words text-zinc-800">
                    {before}
                    <mark className="rounded-sm bg-yellow-200 text-inherit">{hit}</mark>
                    {after}
                  </span>
                  <span className="text-[11px] text-slate-400">{shortDateTime(m.sentAt)}</span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
